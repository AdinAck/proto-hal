//! Structures and algorithms used to construct a [valuation](crate::entitlement#valuations) satisfying the query of a
//! [search](super).
//!
//! # Branches
//!
//! A *branch* stores a valuation and a list of *obligations*, the spaces the valuation must satisfy but is not yet
//! known to satisfy. Obligations arise from the query, from the [requirements](crate::entitlement#requirements) of each
//! state assigned within the valuation, and from the [exhaustive spaces](super#exhaustive-spaces) of the fields whose
//! existence the valuation entails. The search starts with one branch, storing the empty valuation, with the query as
//! its obligations.
//!
//! A satisfying *candidate* of an obligation is a set of states to assign within the valuation, and fields to deem
//! dynamic, that satisfies one pattern of the obligation, omitting the fields whose entitlements are already satisfied.
//! Patterns that [trivially contradict](crate::entitlement#contradiction) the valuation have no candidates. The
//! valuation of a branch is *extended* by a candidate when the valuation assigns the states and deems dynamic the
//! fields of the candidate, and the branch adopts the requirements of *those* states as obligations.
//!
//! A branch also draws [inferences](#inferences) from its valuation, namely which fields are
//! [relevant](super#relevance), and which are [dynamic](crate::field#dynamic).
//!
//! ## Static and dynamic obligations
//!
//! An obligation is *static* when only [states](crate::field#states) can satisfy the obligation, and *dynamic* when the
//! values of [dynamic](crate::field#dynamic) fields can as well. [Hardware
//! affordance](crate::entitlement#hardware-affordance) entitlement spaces are dynamic obligations, as are [exhaustive
//! spaces](super#exhaustive-spaces), as a field may be static or dynamic when it exists. All other obligations are
//! static.
//!
//! The candidates of a static obligation only assign states, and are the
//! [minterms](crate::entitlement::algebra#minterms) of its patterns, restricted to the fields whose entitlements are
//! yet to be satisfied. The candidates of a dynamic obligation may also deem fields with modality
//! [`VolatileStore`](crate::field::access_modality::VolatileStore) dynamic, covering both the field being static and
//! the field being dynamic. When a candidate deems a field dynamic, the branch adopts the hardware affordance
//! entitlement space of the field as an obligation, as the field is dynamic only while it may be volatile, along with
//! the ontological entitlement spaces of the field and the enclosing peripheral, as the field must exist. No statewise
//! entitlement space is adopted, as only states can [impose](crate::entitlement#statewise) statewise entitlements.
//!
//! # Inferences
//!
//! The search *chooses* the states and fields of the candidates a valuation is [extended](#branches) by. An *inference*
//! is instead a conclusion the search draws about a field from what the valuation contains. The search infers:
//!
//! 1. which fields are [relevant](super#relevance) to the valuation, and
//! 1. which fields are [dynamic](crate::field#dynamic), as a field may be
//!    [volatile](crate::entitlement#hardware-affordance) when the valuation [entails the
//!    existence](crate::entitlement#requirements) of the field and [weakly satisfies](crate::entitlement#valuations)
//!    its hardware affordance entitlement space
//!
//! The valuation deems the fields inferred to be dynamic as such, apart from those it assigns a state, in which case
//! the branch is [abandoned](super#steps). For example, in a model with the following entitlements:
//!
//! ```text
//! volatile foo --(1)--> bar.B
//! volatile bar --(2)--> baz.B
//! ```
//!
//! When the valuation assigns `baz.B`, `bar` may be volatile by (2), so the valuation deems `bar` dynamic. A dynamic
//! field may inhabit any of its values, so `bar` may inhabit the value `B`. As such, `foo` may be volatile by (1), so
//! the valuation deems `foo` dynamic as well.
//!
//! Inferences accumulate as the valuation is [extended](#branches). The newly relevant fields, and the fields that
//! depend on the fields of the candidate, are reconsidered, and when something new is inferred about a field, the
//! fields that depend on *that* field are reconsidered as well, until nothing new is inferred.

use std::{collections::BTreeSet, ptr};

use itertools::Itertools;

use crate::{
    Word,
    entitlement::{
        algebra::{NormalPattern, NormalSpace, Valuation},
        graph::EntitlementGraph,
    },
    field::FieldId,
};

/// A [valuation](crate::entitlement#valuations) under construction, the [inferences](self#inferences) drawn from it,
/// and the obligations it must satisfy. (*See [branches](self#branches)*)
#[derive(Clone)]
pub struct Branch<'a> {
    /// The valuation under construction.
    valuation: Valuation,
    /// The fields [relevant](super#relevance) to the valuation.
    relevant_fields: BTreeSet<FieldId>,
    /// The spaces the valuation must satisfy but is not yet known to satisfy, in the order they were adopted.
    pub obligations: Vec<Obligation<'a>>,
}

/// A space the valuation of a [branch](Branch) must satisfy but is not yet known to satisfy. (*See [static and dynamic
/// obligations](self#static-and-dynamic-obligations)*)
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Obligation<'a> {
    /// A space satisfied only by states.
    Static(&'a NormalSpace),
    /// A space satisfied by both states and the values of dynamic fields.
    Dynamic(&'a NormalSpace),
}

impl<'a> Branch<'a> {
    /// Create a branch storing the empty valuation, with the provided obligations.
    pub fn new(obligations: impl IntoIterator<Item = Obligation<'a>>) -> Self {
        Self {
            valuation: Valuation::default(),
            relevant_fields: BTreeSet::new(),
            obligations: obligations.into_iter().collect(),
        }
    }

    /// Within the provided entitlement graph, create a branch storing the valuation assigning only the provided state
    /// to the provided field, adopting the ontological entitlement spaces of the field and the enclosing peripheral as
    /// obligations, but *not* the statewise entitlement space of the state.
    pub fn waiving_statewise(field: FieldId, state: Word, graph: &'a EntitlementGraph) -> Self {
        let mut branch = Self::new(graph.ontological_spaces(field).map(Obligation::Static));

        branch.valuation.assign(field, state);
        branch.infer(&branch.valuation.clone(), graph);
        branch
    }

    /// The valuation.
    pub fn valuation(&self) -> &Valuation {
        &self.valuation
    }

    /// An iterator visiting all fields [relevant](super#relevance) to the valuation, in the order the fields were added
    /// to the model.
    pub fn relevant_fields(&self) -> impl Iterator<Item = FieldId> {
        self.relevant_fields.iter().copied()
    }

    /// Within the provided entitlement graph, determine whether the provided field is [dynamic](self#inferences) under
    /// the valuation or not. The field is dynamic when the valuation [entails](crate::entitlement#requirements) the
    /// existence of the field and [weakly satisfies](crate::entitlement#valuations) the hardware affordance entitlement
    /// space of the field. (*See [`Valuation::deems_dynamic`] for whether the valuation deems the field dynamic.*)
    pub fn is_dynamic(&self, field: FieldId, graph: &EntitlementGraph) -> bool {
        graph
            .hardware_affordance
            .imposed(field)
            .is_some_and(|space| space.weakly_satisfied_by(&self.valuation))
            && graph
                .ontological_spaces(field)
                .all(|space| space.satisfied_by(&self.valuation))
    }

    /// The first obligation the valuation satisfies, if any.
    pub fn satisfied_obligation(&self) -> Option<Obligation<'a>> {
        self.obligations
            .iter()
            .copied()
            .find(|obligation| match obligation {
                Obligation::Static(space) => space.satisfied_by(&self.valuation),
                Obligation::Dynamic(space) => space.weakly_satisfied_by(&self.valuation),
            })
    }

    /// The most constrained obligation, the first obligation with the fewest satisfying candidates, and its
    /// satisfying candidates within the provided entitlement graph. If the branch doesn't have any obligations, returns
    /// `None`.
    pub fn most_constrained_obligation(
        &self,
        graph: &EntitlementGraph,
    ) -> Option<(Obligation<'a>, Vec<Valuation>)> {
        self.obligations
            .iter()
            .map(|&obligation| (obligation, self.candidates(obligation, graph)))
            .min_by_key(|(.., candidates)| candidates.len())
    }

    /// Discharge the provided obligation, removing it from the obligations of the branch.
    ///
    /// # Panics
    ///
    /// If the provided obligation is not an obligation of the branch.
    pub fn discharge(&mut self, obligation: Obligation) {
        let index = self
            .obligations
            .iter()
            .position(|other| ptr::eq(other.space(), obligation.space()))
            .expect("expected the obligation to belong to the branch");

        self.obligations.remove(index);
    }

    /// Extend the valuation by the provided candidate within the provided entitlement graph, adopting what the states
    /// of the candidate require as obligations, and accumulating the [inferences](self#inferences) that follow.
    pub fn extend(&mut self, candidate: &Valuation, graph: &'a EntitlementGraph) {
        let requirements = |field, state| graph.requirements(field, state).map(Obligation::Static);

        for (field, state) in candidate.assigned_states() {
            self.obligations.extend(requirements(field, state));
            self.valuation.assign(field, state);
        }

        for field in candidate.dynamic_fields() {
            // a field is dynamic only while it may be volatile
            self.obligations.extend(
                graph
                    .hardware_affordance
                    .imposed(field)
                    .map(Obligation::Dynamic),
            );
            // note: only states can impose statewise entitlements, as hardware is not assumed to abide by those of the
            //       states corresponding to the values it writes. if a device is found to need the assumption, the
            //       values a dynamic field may inhabit would need to be restricted to those with satisfied statewise
            //       entitlements and this note would be promoted to a TODO
            self.obligations
                .extend(graph.ontological_spaces(field).map(Obligation::Static));
            self.valuation.deem_dynamic(field);
        }

        self.infer(candidate, graph);
    }

    /// Create a copy of the branch, [extended](Self::extend) by the provided candidate within the provided entitlement
    /// graph.
    pub fn extended(&self, candidate: &Valuation, graph: &'a EntitlementGraph) -> Self {
        let mut extended = self.clone();
        extended.extend(candidate, graph);
        extended
    }

    /// The satisfying [candidates](self#branches) of the provided obligation within the provided entitlement graph.
    fn candidates(&self, obligation: Obligation, graph: &EntitlementGraph) -> Vec<Valuation> {
        obligation
            .space()
            .patterns()
            .flat_map(|pattern| match obligation {
                Obligation::Static(..) => self.static_candidates(pattern),
                Obligation::Dynamic(..) => self.dynamic_candidates(pattern, graph),
            })
            .collect()
    }

    /// The candidates satisfying the provided pattern only with states, namely the
    /// [minterms](crate::entitlement::algebra#minterms) of the pattern restricted to the fields the valuation does not
    /// implicate, if the pattern entitles the state of each other field.
    fn static_candidates(&self, pattern: &NormalPattern) -> Vec<Valuation> {
        let contradicts = pattern.entitlements().any(|(field, states)| {
            self.valuation.implicates(field)
                && self
                    .valuation
                    .assigned_state(field)
                    .is_none_or(|state| !states.contains(&state))
        });

        if contradicts {
            return Vec::new();
        }

        pattern
            .filter_fields(|field| !self.valuation.implicates(field))
            .minterms()
            .collect()
    }

    /// The candidates satisfying the provided pattern with both states and the values of dynamic fields, which address
    /// each field whose entitlement the valuation does not already satisfy by assigning the field one of the entitled
    /// states, or, if the field imposes a hardware affordance entitlement space within the provided entitlement graph,
    /// by deeming the field dynamic. If the valuation assigns a field a state the pattern does not entitle, there are
    /// no candidates.
    fn dynamic_candidates(
        &self,
        pattern: &NormalPattern,
        graph: &EntitlementGraph,
    ) -> Vec<Valuation> {
        let hardware_affordance = &graph.hardware_affordance;
        let contradicts = pattern.entitlements().any(|(field, states)| {
            self.valuation
                .assigned_state(field)
                .is_some_and(|state| !states.contains(&state))
        });

        if contradicts {
            return Vec::new();
        }

        pattern
            .entitlements()
            .filter(|&(field, ..)| !self.valuation.implicates(field))
            .map(|(field, states)| {
                // the field is either dynamic, inhabiting a value, or static, inhabiting a state
                let dynamic = hardware_affordance.imposed(field).map(|_| None);
                let assigned = states.iter().copied().map(Some);

                dynamic
                    .into_iter()
                    .chain(assigned)
                    .map(move |state| (field, state))
            })
            .multi_cartesian_product()
            .map(|fields| {
                let mut candidate = Valuation::default();

                for (field, state) in fields {
                    match state {
                        Some(state) => candidate.assign(field, state),
                        None => candidate.deem_dynamic(field),
                    }
                }

                candidate
            })
            .collect()
    }

    /// Accumulate the [inferences](self#inferences) that follow from extending the valuation by the provided candidate
    /// within the provided entitlement graph.
    fn infer(&mut self, candidate: &Valuation, graph: &EntitlementGraph) {
        let newly_relevant = self.infer_relevant_fields(candidate, graph);
        let dependent = candidate
            .fields()
            .flat_map(|field| graph.imposing_fields(field));

        self.infer_dynamic_fields(newly_relevant.into_iter().chain(dependent), graph);
    }

    /// Infer which fields the provided candidate makes [relevant](super#relevance) within the provided entitlement
    /// graph, producing those fields.
    fn infer_relevant_fields(
        &mut self,
        candidate: &Valuation,
        graph: &EntitlementGraph,
    ) -> Vec<FieldId> {
        let mut newly_relevant = Vec::new();
        let mut unvisited = candidate.fields().collect::<Vec<_>>();

        while let Some(field) = unvisited.pop() {
            if self.relevant_fields.insert(field) {
                newly_relevant.push(field);
                unvisited.extend(graph.imposing_fields(field));
                unvisited.extend(graph.determinant_fields(field));
            }
        }

        newly_relevant
    }

    /// Infer which of the provided fields, and the fields whose volatility depends on them, are
    /// [dynamic](self#inferences) within the provided entitlement graph, deeming them as such within the valuation.
    fn infer_dynamic_fields(
        &mut self,
        fields: impl IntoIterator<Item = FieldId>,
        graph: &EntitlementGraph,
    ) {
        let mut unvisited = fields.into_iter().collect::<Vec<_>>();

        while let Some(field) = unvisited.pop() {
            if !self.valuation.implicates(field) && self.is_dynamic(field, graph) {
                self.valuation.deem_dynamic(field);
                unvisited.extend(graph.hardware_affordance.imposing(field));
            }
        }
    }
}

impl<'a> Obligation<'a> {
    /// The space the valuation must satisfy.
    fn space(self) -> &'a NormalSpace {
        match self {
            Self::Static(space) | Self::Dynamic(space) => space,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Branch;
    use crate::{
        Model,
        entitlement::{algebra::Valuation, graph::EntitlementGraph},
        field::access_modality,
        tests::{enumerated_field, peripheral, register, requires, spanned},
    };

    /// In this model, with three entitlements, `foo` is dynamic whenever `bar` is, demonstrating that a dynamic field
    /// may inhabit any of its values, irrespective of the statewise entitlements the corresponding states impose, and
    /// that what is inferred does not depend on the order in which the valuation is extended.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.B
    /// volatile bar --(2)--> baz.B
    /// bar.B        --(3)--> qux.A
    /// ```
    #[test]
    fn dynamic_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));
        model[bar].access_modality = spanned(access_modality::VolatileStore);
        model[bar].hardware_affordance_entitlements = Some(requires([[(baz, &[b])]]));
        model[bar]
            .statewise_entitlements
            .insert(bar_b, requires([[(qux, &[a])]]));

        let graph = EntitlementGraph::new(model);
        let infer = |states: &[_]| {
            let mut branch = Branch::new([]);

            for &state in states {
                branch.extend(&Valuation::from([state]), &graph);
            }

            branch
        };
        let inferences =
            |branch: &Branch| (branch.relevant_fields.clone(), branch.valuation.clone());

        let branch = infer(&[(baz, a)]);

        similar_asserts::assert_eq!(
            expected: [false, false],
            found: [foo, bar].map(|field| branch.valuation.deems_dynamic(field)),
            "expected neither `foo` nor `bar` to be dynamic under `{{baz.A}}`, as `baz.A` does not satisfy (2)",
        );

        let branch = infer(&[(baz, b)]);

        similar_asserts::assert_eq!(
            expected: [true, true],
            found: [foo, bar].map(|field| branch.valuation.deems_dynamic(field)),
            "expected `bar` to be dynamic under `{{baz.B}}`, by (2), and `foo` as well, as `bar` may inhabit \
             the value `B`, satisfying (1)",
        );

        let branch = infer(&[(baz, b), (qux, b)]);

        similar_asserts::assert_eq!(
            expected: [true, true],
            found: [foo, bar].map(|field| branch.valuation.deems_dynamic(field)),
            "expected `foo` and `bar` to be dynamic under `{{baz.B, qux.B}}`, as `bar` cannot impose \
             statewise entitlements while dynamic, so `qux.B` not satisfying (3) has no bearing on `bar.B`",
        );

        similar_asserts::assert_eq!(
            expected: inferences(&branch),
            found: inferences(&infer(&[(qux, b), (baz, b)])),
            "expected the inferences drawn from `baz.B` and `qux.B` not to depend on which of them the valuation is \
             extended by first",
        );

        let mut at_once = Branch::new([]);
        at_once.extend(&Valuation::from([(baz, b), (qux, b)]), &graph);

        similar_asserts::assert_eq!(
            expected: inferences(&branch),
            found: inferences(&at_once),
            "expected the inferences drawn from `baz.B` and `qux.B` not to depend on whether the valuation is extended \
             by them separately or simultaneously",
        );
    }
}
