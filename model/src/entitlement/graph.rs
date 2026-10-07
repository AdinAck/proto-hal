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
    iter,
};

use derive_more::Deref;
use source::Spanned;

use crate::{
    Model, Word,
    entitlement::{
        ImposedSpace, Space,
        algebra::{NormalPattern, NormalSpace},
    },
    field::{FieldId, access_modality},
    peripheral::PeripheralId,
    variant::VariantId,
};

/// The [entitlement graph](self) of a model.
#[derive(Deref)]
pub struct EntitlementGraph {
    /// The model containing the items imposing the entitlements.
    #[deref]
    pub model: Model,
    /// The fields of the graph.
    pub fields: BTreeSet<FieldId>,
    /// The [ontological](super#ontological) entitlement spaces imposed by peripherals.
    pub peripheral_ontological: Edges<PeripheralId>,
    /// The [ontological](super#ontological) entitlement spaces imposed by fields.
    pub field_ontological: Edges<FieldId>,
    /// The [affordance](super#affordance) entitlement spaces imposed by fields with a modality other than
    /// [`Read`](access_modality::Read).
    pub affordance: Edges<FieldId>,
    /// The [hardware affordance](super#hardware-affordance) entitlement spaces imposed by fields with modality
    /// [`VolatileStore`](access_modality::VolatileStore), where an omitted space is a tautology.
    pub hardware_affordance: Edges<FieldId>,
    /// The [statewise](super#statewise) entitlement spaces imposed by variants within the fields exposing them.
    pub statewise: Edges<(FieldId, VariantId)>,
    /// The map corresponding each store field to its [exhaustive space](super::search#exhaustive-spaces), if
    /// applicable.
    pub exhaustive_spaces: BTreeMap<FieldId, NormalSpace>,
}

/// The entitlement spaces of a single kind, imposed by items of type `K`, facilitating both forward and reverse lookup.
pub struct Edges<K> {
    /// The map corresponding each item to the space it imposes, in [normal form](super::algebra#normal-form).
    imposed: BTreeMap<K, NormalSpace>,
    /// The map corresponding fields implicated by the spaces to the items imposing them.
    imposing: HashMap<FieldId, BTreeSet<K>>,
}

impl EntitlementGraph {
    /// Build an entitlement graph from the provided model.
    pub fn new(model: Model) -> Self {
        let fields = || model.fields.iter_enumerated();

        let mut graph = Self {
            fields: model.fields.keys().collect(),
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
                    .filter(|&(&variant, ..)| !node.field.is_foreign(variant, &model))
                    .map(move |(&variant, space)| ((field, variant), &**space))
            })),
            exhaustive_spaces: BTreeMap::new(),
            model,
        };

        graph.derive_exhaustive_spaces(graph.fields.clone());
        graph
    }

    /// The provided entitlement space, in [normal form](super::algebra#normal-form). If the graph does not contain the
    /// space, returns `None`.
    pub fn space(&self, imposed: ImposedSpace) -> Option<&NormalSpace> {
        match imposed {
            ImposedSpace::PeripheralOntological(peripheral) => {
                self.peripheral_ontological.imposed(peripheral)
            }
            ImposedSpace::FieldOntological(field) => self.field_ontological.imposed(field),
            ImposedSpace::Affordance(field) => self.affordance.imposed(field),
            ImposedSpace::HardwareAffordance(field) => self.hardware_affordance.imposed(field),
            ImposedSpace::Statewise(field, variant) => self.statewise.imposed((field, variant)),
        }
    }

    /// Remove the statewise entitlement space imposed by the provided variant within the provided field from both the
    /// graph and the model, producing the space. If the variant doesn't impose such a space, returns `None`.
    pub fn remove_statewise(
        &mut self,
        field: FieldId,
        variant: VariantId,
    ) -> Option<Spanned<Space>> {
        if let Some(space) = self.statewise.remove((field, variant)) {
            // the variant, and the states the space entitles, may now be vacuous
            self.derive_exhaustive_spaces(iter::once(field).chain(space.fields()));
        }

        self.model[field].statewise_entitlements.remove(&variant)
    }

    /// Derive the [exhaustive space](super::search#exhaustive-spaces) of each provided field from the entitlement
    /// spaces of the graph, replacing those derived before.
    pub fn derive_exhaustive_spaces(&mut self, fields: impl IntoIterator<Item = FieldId>) {
        for field in fields {
            match self.exhaustive_space(field) {
                Some(space) => self.exhaustive_spaces.insert(field, space),
                None => self.exhaustive_spaces.remove(&field),
            };
        }
    }

    /// An iterator visiting all [ontological](super#ontological) entitlement spaces imposed by both the provided field
    /// *and* the enclosing peripheral.
    pub fn ontological_spaces(&self, field: FieldId) -> impl Iterator<Item = &NormalSpace> {
        let peripheral = self.model.enclosing_peripheral(field);

        self.peripheral_ontological
            .imposed(peripheral)
            .into_iter()
            .chain(self.field_ontological.imposed(field))
    }

    /// An iterator visiting all requirements for inhabitation of the provided state in the provided field, namely:
    /// 1. the ontological entitlement spaces of the enclosing field and peripheral, and
    /// 1. the statewise entitlement space of the variant the state identifies, if the field is enumerated.
    pub fn requirements(&self, field: FieldId, state: Word) -> impl Iterator<Item = &NormalSpace> {
        self.ontological_spaces(field).chain(self.ses(field, state))
    }

    /// The [statewise](super#statewise) entitlement space imposed by the variant the provided state identifies within
    /// the provided field. If the field is numeric, or the variant doesn't impose such a space, returns `None`.
    pub fn ses(&self, field: FieldId, state: Word) -> Option<&NormalSpace> {
        let variant = self.model[field].identified_variant(state, &self.model)?;

        self.statewise.imposed((field, variant))
    }

    /// The [ontological](super#ontological) entitlement space imposed by the provided peripheral, where an omitted
    /// space is a tautology.
    pub fn peripheral_oes(&self, peripheral: PeripheralId) -> NormalSpace {
        self.peripheral_ontological
            .imposed(peripheral)
            .cloned()
            .unwrap_or_else(NormalSpace::tautology)
    }

    /// The [existence condition](super#ontological) of the provided field.
    pub fn existence_condition(&self, field: FieldId) -> NormalSpace {
        self.ontological_spaces(field)
            .fold(NormalSpace::tautology(), |condition, space| {
                condition.intersection(space)
            })
    }

    /// Include the [existence conditions](super#ontological) of the fields the provided space implicates, directly or
    /// indirectly.
    ///
    /// Satisfying a pattern requires the fields the pattern implicates to exist. Their existence conditions may
    /// implicate further fields, so this function traverses the entitlement graph until the pattern includes the
    /// existence condition of each implicated field. The produced patterns thus implicate each field that must exist
    /// for the provided space to be satisfied, showing whether a pattern is [circular](super#circular-patterns) or not.
    ///
    /// When an existence condition contains more than one pattern, a pattern is produced for each. The number of
    /// patterns thus multiplies with each such condition, so they are produced only as the iterator is advanced, and
    /// those the provided predicate rejects are not traversed further. The predicate must also reject the patterns
    /// [covered](super#covering) by one it rejects, as including a condition produces only such patterns.
    ///
    /// *Note: Whether the produced patterns can be satisfied is for a [search](super::search) to determine.*
    pub fn include_existence_conditions(
        &self,
        space: &NormalSpace,
        mut accepts: impl FnMut(&NormalPattern) -> bool,
    ) -> impl Iterator<Item = NormalPattern> {
        let mut incomplete = space.patterns().cloned().collect::<Vec<_>>();

        iter::from_fn(move || {
            while let Some(pattern) = incomplete.pop() {
                if !accepts(&pattern) {
                    continue;
                }

                let Some(yet_to_include) = pattern
                    .fields()
                    .flat_map(|field| self.ontological_spaces(field))
                    .find(|space| !space.covers(&pattern))
                else {
                    return Some(pattern);
                };

                incomplete.extend(
                    yet_to_include
                        .patterns()
                        .filter_map(|existence| pattern.intersection(existence)),
                );
            }

            None
        })
    }

    /// The states of the provided field entitled by any ontological, statewise, or hardware affordance entitlement.
    pub fn entitled_states(&self, field: FieldId) -> BTreeSet<Word> {
        self.peripheral_ontological
            .implicating(field)
            .chain(self.field_ontological.implicating(field))
            .chain(self.statewise.implicating(field))
            .chain(self.hardware_affordance.implicating(field))
            .flat_map(|space| space.entitled_states(field))
            .collect()
    }

    /// An iterator visiting all fields imposing an entitlement implicating the provided field, where a field imposes:
    /// 1. its own ontological and hardware affordance entitlements,
    /// 1. the statewise entitlements imposed by its states, and
    /// 1. the ontological entitlements imposed by the enclosing peripheral.
    pub fn imposing_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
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
    pub fn determinant_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
        self.ontological_spaces(field)
            .chain(self.hardware_affordance.imposed(field))
            .flat_map(NormalSpace::fields)
    }
}

impl NormalSpace {
    /// Within the provided entitlement graph, determine whether or not the space *entails* the provided space, which is
    /// then satisfied whenever the space is, as the fields the space implicates must
    /// [exist](EntitlementGraph::include_existence_conditions).
    pub fn entails(&self, other: &Self, graph: &EntitlementGraph) -> bool {
        graph
            .include_existence_conditions(self, |pattern| !other.covers(pattern))
            .next()
            .is_none()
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
            for field in space.fields() {
                imposing.entry(field).or_default().insert(item);
            }
        }

        Self { imposed, imposing }
    }

    /// Remove the space imposed by the provided item, producing the space, if any.
    fn remove(&mut self, item: K) -> Option<NormalSpace> {
        let space = self.imposed.remove(&item)?;

        for field in space.fields() {
            if let Some(items) = self.imposing.get_mut(&field) {
                items.remove(&item);
            }
        }

        Some(space)
    }

    /// Remove the spaces the provided predicate rejects, given the imposing item and the space.
    pub fn retain(&mut self, mut keep: impl FnMut(K, &NormalSpace) -> bool) {
        let rejected = self
            .imposed
            .iter()
            .filter(|&(&item, space)| !keep(item, space))
            .map(|(&item, ..)| item)
            .collect::<Vec<_>>();

        for item in rejected {
            self.remove(item);
        }
    }

    /// An iterator visiting all items imposing a space, in the order the items were added to the model.
    pub fn items(&self) -> impl Iterator<Item = K> {
        self.imposed.keys().copied()
    }

    /// The space imposed by the provided item, if any.
    pub fn imposed(&self, item: K) -> Option<&NormalSpace> {
        self.imposed.get(&item)
    }

    /// An iterator visiting all spaces implicating the provided field, in the order of their imposing items.
    fn implicating(&self, field: FieldId) -> impl Iterator<Item = &NormalSpace> {
        self.imposing(field).map(|item| &self.imposed[&item])
    }

    /// An iterator visiting all items imposing a space implicating the provided field, in the order the items were
    /// added to the model.
    pub fn imposing(&self, field: FieldId) -> impl Iterator<Item = K> {
        self.imposing.get(&field).into_iter().flatten().copied()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use itertools::Itertools;

    use super::EntitlementGraph;
    use crate::{
        Model,
        entitlement::algebra::NormalSpace,
        field::{FieldId, access_modality},
        tests::{enumerated_field, peripheral, register, requires, spanned},
        variant::VariantId,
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

        let graph = EntitlementGraph::new(model);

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
    /// space within `foo`, and shares its discriminant with `foo.A`, demonstrating that the graph does not contain the
    /// space, so the space does not become a requirement of `foo.A`.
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

        let graph = EntitlementGraph::new(model);

        similar_asserts::assert_eq!(
            expected: Vec::<(FieldId, VariantId)>::new(),
            found: graph.statewise.imposing(bar).collect::<Vec<_>>(),
            "expected no statewise entitlement space to implicate `bar`, as `X`, imposing the only one, is foreign to \
             `foo`",
        );

        similar_asserts::assert_eq!(
            expected: Vec::<&NormalSpace>::new(),
            found: graph.requirements(foo, a).collect::<Vec<_>>(),
            "expected `foo.A` to have no requirements, as the space imposed within `foo` by the foreign variant `X`, \
             which shares its discriminant, is not a requirement of `foo.A`",
        );
    }

    /// In this model, with two entitlements, `foo` requires a state of either `bar` or `baz`, and `bar` requires a
    /// state of `qux`, demonstrating that including existence conditions produces a pattern for each way the
    /// implicated fields can exist, and that a rejected pattern is not traversed further.
    ///
    /// ```text
    /// field foo --(1)--> bar.A | baz.A
    /// field bar --(2)--> qux.A
    /// ```
    #[test]
    fn existence_conditions() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])], [(baz, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(qux, &[a])]]));

        let graph = EntitlementGraph::new(model);
        let space = NormalSpace::from(&*requires([[(foo, &[a])]]));

        let through_bar = NormalSpace::from(&*requires([[(foo, &[a]), (bar, &[a]), (qux, &[a])]]));
        let through_baz = NormalSpace::from(&*requires([[(foo, &[a]), (baz, &[a])]]));

        similar_asserts::assert_eq!(
            expected: through_bar.patterns().chain(through_baz.patterns()).collect::<BTreeSet<_>>(),
            found: graph
                .include_existence_conditions(&space, |_| true)
                .collect::<Vec<_>>()
                .iter()
                .collect::<BTreeSet<_>>(),
            "expected a pattern to be produced for each pattern of (1), where the one implicating `bar` includes (2)",
        );

        similar_asserts::assert_eq!(
            expected: through_baz.patterns().cloned().collect::<Vec<_>>(),
            found: graph
                .include_existence_conditions(&space, |pattern| !pattern.fields().contains(&bar))
                .collect::<Vec<_>>(),
            "expected only the pattern implicating `baz` to be produced when patterns implicating `bar` are rejected",
        );
    }

    /// In this model, with two entitlements, `foo` requires a state of `bar`, and `bar` requires a state of either
    /// `baz` or `qux`, demonstrating that a space entails the existence conditions of the fields the space implicates,
    /// directly or indirectly, but not the individual patterns of those conditions.
    ///
    /// ```text
    /// field foo --(1)--> bar.A
    /// field bar --(2)--> baz.A | qux.A
    /// ```
    #[test]
    fn entailed_spaces() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[a])], [(qux, &[a])]]));

        let graph = EntitlementGraph::new(model);
        let space = NormalSpace::from(&*requires([[(foo, &[a])]]));

        similar_asserts::assert_eq!(
            expected: true,
            found: space.entails(&NormalSpace::from(&*requires([[(bar, &[a])]])), &graph),
            "expected `foo.A` to entail `bar.A`, as (1) requires `bar.A`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: space.entails(
                &NormalSpace::from(&*requires([[(baz, &[a])], [(qux, &[a])]])),
                &graph,
            ),
            "expected `foo.A` to entail `baz.A | qux.A`, as (1) requires `bar.A`, whose field requires either by (2)",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: space.entails(&NormalSpace::from(&*requires([[(baz, &[a])]])), &graph),
            "expected `foo.A` not to entail `baz.A`, as `qux.A` satisfies (2) as well",
        );
    }
}
