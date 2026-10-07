//! The graph of the [entitlements](super#entitlements) imposed by the items of a [model](crate).
//!
//! Each [entitlement space](super#imposing-entitlements) imposed by an item connects the item to the fields the space
//! implicates. The graph contains the spaces of each kind by imposing item, and, in reverse, the items imposing a space
//! implicating each field.
//!
//! # Entanglement
//!
//! Peripherals, fields, and [states](crate::field#states) are *entangled* when the entitlement graph leads one to be
//! affected by the other in some way. Some examples:
//!
//! 1. a state entitled by a peripheral's [ontological](super#ontological) entitlement space is entangled with that
//!    peripheral, and vice versa.
//! 1. two fields are entangled when a state of one imposes a [statewise](super#statewise) entitlement implicating the
//!    other.
//! 1. two states, of the same or different fields, are entangled when one imposes a statewise entitlement entitling
//!    the other.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    hash::Hash,
};

use crate::{
    Model, Word,
    entitlement::algebra::{NormalPattern, NormalSpace},
    field::{FieldId, access_modality},
    peripheral::PeripheralId,
    variant::VariantId,
};

/// The [entitlement graph](self) of a model.
pub(crate) struct EntitlementGraph<'a> {
    /// The model containing the items imposing the entitlements.
    model: &'a Model,
    /// The [ontological](super#ontological) entitlement spaces imposed by peripherals.
    pub(crate) peripheral_ontological: Edges<PeripheralId>,
    /// The [ontological](super#ontological) entitlement spaces imposed by fields.
    pub(crate) field_ontological: Edges<FieldId>,
    /// The [affordance](super#affordance) entitlement spaces imposed by fields with a modality other than
    /// [`Read`](access_modality::Read).
    pub(crate) affordance: Edges<FieldId>,
    /// The [hardware affordance](super#hardware-affordance) entitlement spaces imposed by fields with modality
    /// [`VolatileStore`](access_modality::VolatileStore), where an omitted space is a tautology.
    pub(crate) hardware_affordance: Edges<FieldId>,
    /// The [statewise](super#statewise) entitlement spaces imposed by variants within fields.
    pub(crate) statewise: Edges<(FieldId, VariantId)>,
}

/// The entitlement spaces of a single kind, imposed by items of type `K`, facilitating both forward and reverse lookup.
pub(crate) struct Edges<K> {
    /// The map corresponding each item to the space it imposes, in [normal form](super::algebra#normal-form).
    imposed: BTreeMap<K, NormalSpace>,
    /// The map corresponding fields implicated by the spaces to the items imposing them.
    imposing: HashMap<FieldId, BTreeSet<K>>,
}

impl<'a> EntitlementGraph<'a> {
    /// Build an entitlement graph from the provided model.
    pub(crate) fn new(model: &'a Model) -> Self {
        let fields = || model.fields.iter_enumerated();

        Self {
            model,
            peripheral_ontological: Edges::new(model.peripherals.iter_enumerated().filter_map(
                |(peripheral, node)| {
                    Some((
                        peripheral,
                        &**node.peripheral.ontological_entitlements.as_ref()?,
                    ))
                },
            )),
            field_ontological: Edges::new(fields().filter_map(|(field, node)| {
                Some((field, &**node.field.ontological_entitlements.as_ref()?))
            })),
            affordance: Edges::new(
                fields()
                    .filter(|(.., node)| *node.field.access_modality != access_modality::Read)
                    .filter_map(|(field, node)| {
                        Some((field, &**node.field.affordance_entitlements.as_ref()?))
                    }),
            ),
            hardware_affordance: Edges::new(
                fields()
                    .filter(|(.., node)| {
                        *node.field.access_modality == access_modality::VolatileStore
                    })
                    .map(|(field, node)| {
                        let space = node.field.hardware_affordance_entitlements.as_ref();

                        (
                            field,
                            space.map_or_else(NormalSpace::tautology, |space| (&**space).into()),
                        )
                    }),
            ),
            statewise: Edges::new(fields().flat_map(|(field, node)| {
                node.field
                    .statewise_entitlements
                    .iter()
                    .map(move |(&variant, space)| ((field, variant), &**space))
            })),
        }
    }

    /// An iterator visiting all [ontological](super#ontological) entitlement spaces imposed by both the provided field
    /// *and* the enclosing peripheral.
    pub(crate) fn ontological_spaces(&self, field: FieldId) -> impl Iterator<Item = &NormalSpace> {
        let peripheral = self.model.parent(self.model.parent(field));

        self.peripheral_ontological
            .imposed(peripheral)
            .into_iter()
            .chain(self.field_ontological.imposed(field))
    }

    /// An iterator visiting all requirements for inhabitation of the provided state in the provided field, namely:
    /// 1. the ontological entitlement spaces of the enclosing field and peripheral, and
    /// 1. the statewise entitlement space of the variant the state identifies, if the field is enumerated.
    pub(crate) fn requirements(
        &self,
        field: FieldId,
        state: Word,
    ) -> impl Iterator<Item = &NormalSpace> {
        let statewise = self.model[field]
            .identified_variant(state, self.model)
            .and_then(|variant| self.statewise.imposed((field, variant)));

        self.ontological_spaces(field).chain(statewise)
    }

    /// The [existence condition](super#ontological) of the provided field.
    pub(crate) fn existence_condition(&self, field: FieldId) -> NormalSpace {
        self.ontological_spaces(field)
            .fold(NormalSpace::tautology(), |condition, space| {
                condition.intersection(space)
            })
    }

    /// The states of the provided field entitled by any ontological, statewise, or hardware affordance entitlement.
    pub(crate) fn entitled_states(&self, field: FieldId) -> BTreeSet<Word> {
        self.peripheral_ontological
            .spaces()
            .chain(self.field_ontological.spaces())
            .chain(self.statewise.spaces())
            .chain(self.hardware_affordance.spaces())
            .flat_map(|space| space.entitled_states(field))
            .collect()
    }

    /// An iterator visiting all fields imposing an entitlement implicating the provided field, where a field imposes:
    /// 1. its own ontological and hardware affordance entitlements,
    /// 1. the statewise entitlements imposed by its states, and
    /// 1. the ontological entitlements imposed by the enclosing peripheral.
    pub(crate) fn imposing_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
        let peripheral_fields = self
            .peripheral_ontological
            .imposing(field)
            .flat_map(|peripheral| self.model.registers(peripheral))
            .flat_map(|register| self.model.fields(register));

        self.field_ontological
            .imposing(field)
            .chain(
                self.statewise
                    .imposing(field)
                    .map(|(imposing, ..)| imposing),
            )
            .chain(self.hardware_affordance.imposing(field))
            .chain(peripheral_fields)
    }

    /// An iterator visiting all fields determining whether the provided field exists or is volatile, namely those
    /// implicated by an ontological or hardware affordance entitlement imposed by the field, or by the enclosing
    /// peripheral.
    pub(crate) fn determinant_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
        self.ontological_spaces(field)
            .chain(self.hardware_affordance.imposed(field))
            .flat_map(NormalSpace::patterns)
            .flat_map(NormalPattern::fields)
    }
}

impl<K: Copy + Ord + Hash> Edges<K> {
    /// Normalize the provided entitlement spaces, each paired with the item imposing it, deriving their reverse edges.
    fn new(spaces: impl IntoIterator<Item = (K, impl Into<NormalSpace>)>) -> Self {
        let imposed = spaces
            .into_iter()
            .map(|(item, space)| (item, space.into()))
            .collect::<BTreeMap<_, _>>();
        let mut imposing = HashMap::<FieldId, BTreeSet<K>>::new();

        for (&item, space) in &imposed {
            for field in space.patterns().flat_map(NormalPattern::fields) {
                imposing.entry(field).or_default().insert(item);
            }
        }

        Self { imposed, imposing }
    }

    /// The space imposed by the provided item, if any.
    pub(crate) fn imposed(&self, item: K) -> Option<&NormalSpace> {
        self.imposed.get(&item)
    }

    /// An iterator visiting all spaces, in the order of their imposing items.
    pub(crate) fn spaces(&self) -> impl Iterator<Item = &NormalSpace> {
        self.imposed.values()
    }

    /// An iterator visiting all items imposing a space implicating the provided field, in the order the items were
    /// added to the model.
    pub(crate) fn imposing(&self, field: FieldId) -> impl Iterator<Item = K> {
        self.imposing.get(&field).into_iter().flatten().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::EntitlementGraph;
    use crate::{
        Model,
        entitlement::algebra::NormalSpace,
        field::access_modality,
        tests::{enumerated_field, peripheral, register, requires, spanned},
    };

    /// In this model, a space of each kind implicates `bar` or `baz`, demonstrating that the reverse edges of the graph
    /// name exactly the item imposing each space implicating a field.
    ///
    /// ```text
    /// peripheral p --(1)--> baz.B
    /// field foo    --(2)--> bar.A
    /// foo.A        --(3)--> bar.B
    /// volatile qux --(4)--> bar.A
    /// ```
    ///
    /// The affordance entitlement space (5) of `foo` implicates `baz.A`.
    #[test]
    fn reverse_edges() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[p].ontological_entitlements = Some(requires([[(baz, &[b])]]));
        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[b])]]));
        model[qux].access_modality = spanned(access_modality::VolatileStore);
        model[qux].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));
        model[foo].affordance_entitlements = Some(requires([[(baz, &[a])]]));

        let graph = EntitlementGraph::new(&model);

        similar_asserts::assert_eq!(
            expected: vec![p],
            found: graph.peripheral_ontological.imposing(baz).collect::<Vec<_>>(),
            "expected `p`, imposing (1), to be the only peripheral imposing an ontological entitlement space \
             implicating `baz`",
        );

        similar_asserts::assert_eq!(
            expected: vec![foo],
            found: graph.field_ontological.imposing(bar).collect::<Vec<_>>(),
            "expected `foo`, imposing (2), to be the only field imposing an ontological entitlement space implicating \
             `bar`",
        );

        similar_asserts::assert_eq!(
            expected: vec![(foo, foo_a)],
            found: graph.statewise.imposing(bar).collect::<Vec<_>>(),
            "expected `foo.A`, imposing (3), to be the only state imposing a statewise entitlement space implicating \
             `bar`",
        );

        similar_asserts::assert_eq!(
            expected: vec![qux],
            found: graph.hardware_affordance.imposing(bar).collect::<Vec<_>>(),
            "expected `qux`, imposing (4), to be the only field imposing a hardware affordance entitlement space \
             implicating `bar`",
        );

        similar_asserts::assert_eq!(
            expected: vec![foo],
            found: graph.affordance.imposing(baz).collect::<Vec<_>>(),
            "expected `foo`, imposing (5), to be the only field imposing an affordance entitlement space implicating \
             `baz`",
        );
    }

    /// In this model, with one entitlement, the variant `X` of `qux`, foreign to `foo`, imposes a statewise entitlement
    /// space within `foo`, and shares its discriminant with `foo.A`, demonstrating that the graph records the space
    /// against the foreign variant, so the space does not become a requirement of `foo.A`.
    #[test]
    fn foreign_statewise_variants() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (.., [qux_x]) = enumerated_field(&mut model, r, "qux", ["X"]);

        model[foo]
            .statewise_entitlements
            .insert(qux_x, requires([[(bar, &[a])]]));

        let graph = EntitlementGraph::new(&model);

        similar_asserts::assert_eq!(
            expected: vec![(foo, qux_x)],
            found: graph.statewise.imposing(bar).collect::<Vec<_>>(),
            "expected the statewise entitlement space imposed within `foo` by `X` to be recorded against `X`",
        );

        similar_asserts::assert_eq!(
            expected: Vec::<&NormalSpace>::new(),
            found: graph.requirements(foo, a).collect::<Vec<_>>(),
            "expected `foo.A` to have no requirements, as the space imposed within `foo` by the foreign variant `X`, \
             which shares its discriminant, is not a requirement of `foo.A`",
        );
    }
}
