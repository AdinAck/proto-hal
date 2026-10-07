//! The algebra of [entitlement spaces](super#patterns-and-spaces) in [normal form](self#normal-form).
//!
//! # Normal form
//!
//! Patterns in *normal form* represent the purely mathematical qualities of entitlements, losing insertion order and
//! span. Normal patterns and their entitlements support semantic comparison. A space is in normal form when the
//! patterns of the space are as well, and no pattern of the space is [extraneous](super#covering). *Normalizing* a
//! space produces the space in normal form, which is an infallible transformation.
//!
//! The algebra compares states by identity, which is exact, as entitlements denote [states](crate::field#states) by
//! value.
//!
//! # Minterms
//!
//! A *minterm* of a pattern is a [valuation](super#valuations) assigning each field the pattern implicates one of its
//! entitled states, and assigning no other fields. A valuation satisfies a pattern exactly when some minterm of the
//! pattern is a *subset* of the valuation.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use itertools::Itertools;

use crate::{
    Model, Word,
    entitlement::{Pattern, Space},
    field::FieldId,
};

/// A [valuation](super#valuations), assigning states to static fields and deeming fields dynamic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Valuation {
    /// The map corresponding static fields to the state each inhabits.
    assigned_states: BTreeMap<FieldId, Word>,
    /// The fields deemed dynamic, each of which may inhabit any of its values.
    dynamic_fields: BTreeSet<FieldId>,
}

/// A [space](super::Space) in [normal form](self#normal-form).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct NormalSpace {
    patterns: BTreeSet<NormalPattern>,
}

/// A [pattern](super::Pattern) in [normal form](self#normal-form).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NormalPattern {
    entitlements: BTreeMap<FieldId, BTreeSet<Word>>,
}

impl NormalSpace {
    /// Create a space in normal form from the provided patterns, omitting patterns [covered](super#covering) by
    /// another.
    pub(crate) fn new(patterns: impl IntoIterator<Item = NormalPattern>) -> Self {
        let mut space = Self::default();

        for pattern in patterns {
            if !space
                .patterns
                .iter()
                .any(|existing| existing.covers(&pattern))
            {
                // no existing pattern covers the candidate pattern, so it will be inserted

                // cull patterns covered by the candidate pattern
                space.patterns.retain(|existing| !pattern.covers(existing));

                space.patterns.insert(pattern);
            }
        }

        space
    }

    /// Create the [trivial tautology](super#patterns-and-spaces), satisfied by any valuation.
    pub(crate) fn tautology() -> Self {
        Self::new([NormalPattern::default()])
    }

    /// An iterator visiting all patterns of the space, in lexicographic order of their
    /// [entitlements](NormalPattern::entitlements).
    pub(crate) fn patterns(&self) -> impl Iterator<Item = &NormalPattern> {
        self.patterns.iter()
    }

    /// An iterator visiting the fields each pattern of the space implicates, pattern by pattern.
    pub(crate) fn fields(&self) -> impl Iterator<Item = FieldId> {
        self.patterns().flat_map(NormalPattern::fields)
    }

    /// In the provided model, determine whether the space contains an [erroneous](crate::validation#tainting)
    /// entitlement or not.
    pub(crate) fn is_erroneous(&self, model: &Model) -> bool {
        self.patterns()
            .flat_map(NormalPattern::entitlements)
            .any(|(field, states)| {
                states
                    .iter()
                    .any(|&state| !model[field].is_state(state, model))
            })
    }

    /// An iterator visiting the states of the provided field entitled by the patterns of the space.
    pub(crate) fn entitled_states(&self, field: FieldId) -> impl Iterator<Item = Word> {
        self.patterns()
            .flat_map(NormalPattern::entitlements)
            .filter(move |&(implicated, ..)| implicated == field)
            .flat_map(|(.., states)| states.iter().copied())
    }

    /// Intersect the space with the provided space, producing the space satisfied when both spaces are satisfied.
    pub(crate) fn intersection(&self, other: &Self) -> Self {
        Self::new(
            self.patterns
                .iter()
                .cartesian_product(&other.patterns)
                .filter_map(|(lhs, rhs)| lhs.intersection(rhs)),
        )
    }

    /// Determine whether each pattern of the space [trivially contradicts](super#contradiction) each pattern of the
    /// provided space, in which case the spaces have an empty intersection, or not.
    pub(crate) fn trivially_contradicts(&self, other: &Self) -> bool {
        self.patterns()
            .cartesian_product(&other.patterns)
            .all(|(lhs, rhs)| lhs.trivially_contradicts(rhs))
    }

    /// Determine whether or not a pattern of the space [covers](super#covering) the provided pattern, in which case the
    /// space is satisfied whenever the provided pattern is.
    pub(crate) fn covers(&self, pattern: &NormalPattern) -> bool {
        self.patterns().any(|covering| covering.covers(pattern))
    }

    /// Determine whether the provided [valuation](super#valuations) satisfies the space or not.
    pub(crate) fn satisfied_by(&self, valuation: &Valuation) -> bool {
        self.satisfied_where(|field, state| valuation.assigns(field, state))
    }

    /// Determine whether the provided [valuation](super#valuations) [weakly satisfies](super#valuations) the space or
    /// not.
    ///
    /// *Note: A dynamic field is considered able to inhabit each value the space entitles, which relies on the space
    /// containing no [erroneous](crate::validation#tainting) entitlements.*
    pub(crate) fn weakly_satisfied_by(&self, valuation: &Valuation) -> bool {
        self.satisfied_where(|field, state| {
            valuation.assigns(field, state) || valuation.deems_dynamic(field)
        })
    }

    /// Determine whether the space is satisfied or not, where a field is considered to inhabit each state the provided
    /// predicate accepts.
    fn satisfied_where(&self, inhabits: impl Fn(FieldId, Word) -> bool) -> bool {
        self.patterns()
            .any(|pattern| pattern.satisfied_where(&inhabits))
    }
}

impl Valuation {
    /// Assign the provided state to the provided field, which is considered static.
    ///
    /// # Panics
    ///
    /// If the valuation already implicates the field.
    pub(crate) fn assign(&mut self, field: FieldId, state: Word) {
        assert!(
            !self.implicates(field),
            "violated invariant: expected the field not to be implicated by the valuation"
        );

        self.assigned_states.insert(field, state);
    }

    /// Deem the provided field dynamic.
    ///
    /// # Panics
    ///
    /// If the valuation already implicates the field.
    pub(crate) fn deem_dynamic(&mut self, field: FieldId) {
        assert!(
            !self.implicates(field),
            "violated invariant: expected the field not to be implicated by the valuation"
        );

        self.dynamic_fields.insert(field);
    }

    /// The state the valuation assigns to the provided field, if any.
    pub(crate) fn assigned_state(&self, field: FieldId) -> Option<Word> {
        self.assigned_states.get(&field).copied()
    }

    /// Determine whether the valuation deems the provided field dynamic or not.
    pub(crate) fn deems_dynamic(&self, field: FieldId) -> bool {
        self.dynamic_fields.contains(&field)
    }

    /// Determine whether the valuation implicates the provided field or not.
    pub(crate) fn implicates(&self, field: FieldId) -> bool {
        self.assigned_states.contains_key(&field) || self.deems_dynamic(field)
    }

    /// Determine whether the valuation assigns the provided state to the provided field or not.
    pub(crate) fn assigns(&self, field: FieldId, state: Word) -> bool {
        self.assigned_state(field) == Some(state)
    }

    /// An iterator visiting all states the valuation assigns to static fields, in the order the fields were added to
    /// the model.
    pub(crate) fn assigned_states(&self) -> impl Iterator<Item = (FieldId, Word)> {
        self.assigned_states
            .iter()
            .map(|(&field, &state)| (field, state))
    }

    /// An iterator visiting all fields the valuation deems dynamic, in the order the fields were added to the model.
    pub(crate) fn dynamic_fields(&self) -> impl Iterator<Item = FieldId> {
        self.dynamic_fields.iter().copied()
    }

    /// An iterator visiting all fields the valuation implicates.
    pub(crate) fn fields(&self) -> impl Iterator<Item = FieldId> {
        self.assigned_states
            .keys()
            .copied()
            .chain(self.dynamic_fields())
    }
}

impl FromIterator<(FieldId, Word)> for Valuation {
    /// Collect the provided states into the valuation assigning them.
    fn from_iter<I: IntoIterator<Item = (FieldId, Word)>>(states: I) -> Self {
        Self {
            assigned_states: states.into_iter().collect(),
            dynamic_fields: BTreeSet::new(),
        }
    }
}

impl<const N: usize> From<[(FieldId, Word); N]> for Valuation {
    /// Create the valuation assigning the provided states.
    fn from(states: [(FieldId, Word); N]) -> Self {
        states.into_iter().collect()
    }
}

impl From<&Space> for NormalSpace {
    /// Normalize the provided [space](super#patterns-and-spaces).
    fn from(space: &Space) -> Self {
        Self::new(
            space
                .patterns
                .iter()
                .map(|pattern| NormalPattern::from(&**pattern)),
        )
    }
}

impl From<&Pattern> for NormalPattern {
    /// Normalize the provided [pattern](super#patterns-and-spaces).
    fn from(pattern: &Pattern) -> Self {
        Self {
            entitlements: pattern
                .entitlements
                .iter()
                .map(|(&field, entitlement)| {
                    (field, entitlement.states().map(|state| *state).collect())
                })
                .collect(),
        }
    }
}

impl From<&Valuation> for NormalPattern {
    /// Create the pattern in normal form entitling each state the provided [valuation](super#valuations) assigns.
    fn from(valuation: &Valuation) -> Self {
        Self {
            entitlements: valuation
                .assigned_states()
                .map(|(field, state)| (field, BTreeSet::from([state])))
                .collect(),
        }
    }
}

impl NormalPattern {
    /// Create a pattern in normal form containing a single entitlement, implicating the provided field and entitling
    /// the provided states. If no states are provided, returns `None`.
    pub(crate) fn entitling(field: FieldId, states: BTreeSet<Word>) -> Option<Self> {
        (!states.is_empty()).then(|| Self {
            entitlements: BTreeMap::from([(field, states)]),
        })
    }

    /// Intersect the pattern with the provided pattern, producing the pattern satisfied when both patterns are
    /// satisfied. If the patterns [trivially contradict](super#contradiction), returns `None`.
    pub(crate) fn intersection(&self, other: &Self) -> Option<Self> {
        let mut entitlements = self.entitlements.clone();

        for (&field, other_states) in &other.entitlements {
            match entitlements.entry(field) {
                Entry::Vacant(entry) => {
                    entry.insert(other_states.clone());
                }
                Entry::Occupied(mut entry) => {
                    entry.get_mut().retain(|state| other_states.contains(state));

                    // there exists no state for this field where both patterns are satisfied
                    if entry.get().is_empty() {
                        None?
                    }
                }
            }
        }

        Some(Self { entitlements })
    }

    /// Determine whether the pattern [trivially contradicts](super#contradiction) the provided pattern or not.
    pub(crate) fn trivially_contradicts(&self, other: &Self) -> bool {
        self.entitlements().any(|(field, states)| {
            other
                .entitlements
                .get(&field)
                .is_some_and(|other_states| states.is_disjoint(other_states))
        })
    }

    /// Determine whether the pattern [covers](super#covering) the provided pattern or not.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        self.entitlements.iter().all(|(field, states)| {
            other
                .entitlements
                .get(field)
                .is_some_and(|covered| states.is_superset(covered))
        })
    }

    /// Determine whether the pattern entitles the provided state of the provided field or not.
    pub(crate) fn entitles(&self, field: FieldId, state: Word) -> bool {
        self.entitlements
            .get(&field)
            .is_some_and(|states| states.contains(&state))
    }

    /// Determine whether the pattern is satisfied or not, where a field is considered to inhabit each state the
    /// provided predicate accepts.
    fn satisfied_where(&self, inhabits: impl Fn(FieldId, Word) -> bool) -> bool {
        self.entitlements()
            .all(|(field, states)| states.iter().any(|&state| inhabits(field, state)))
    }

    /// An iterator visiting all fields the pattern implicates, in the order the fields were added to the model.
    pub(crate) fn fields(&self) -> impl Iterator<Item = FieldId> {
        self.entitlements.keys().copied()
    }

    /// An iterator visiting all entitlements of the pattern, each as the implicated field and the entitled states, in
    /// the order the implicated fields were added to the model.
    pub(crate) fn entitlements(&self) -> impl Iterator<Item = (FieldId, &BTreeSet<Word>)> {
        self.entitlements
            .iter()
            .map(|(&field, states)| (field, states))
    }

    /// Filter the pattern by field with the provided predicate, producing the pattern containing only the entitlements
    /// implicating those fields.
    pub(crate) fn filter_fields(&self, mut fields: impl FnMut(FieldId) -> bool) -> Self {
        Self {
            entitlements: self
                .entitlements
                .iter()
                .filter(|(field, ..)| fields(**field))
                .map(|(&field, states)| (field, states.clone()))
                .collect(),
        }
    }

    /// An iterator visiting all [minterms](self#minterms) of the pattern.
    pub(crate) fn minterms(&self) -> impl Iterator<Item = Valuation> {
        self.entitlements
            .iter()
            .map(|(&field, states)| states.iter().map(move |&state| (field, state)))
            .multi_cartesian_product()
            .map(Valuation::from_iter)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{NormalPattern, NormalSpace, Valuation};
    use crate::{Word, field::FieldId};

    /// Pattern `foo.0 & bar.{1, 2}` intersected with patterns implicating common and other fields, demonstrating that
    /// an intersection retains the entitlements implicating a field only one pattern implicates, entitles the states
    /// both patterns entitle for a common field, and does not exist when the patterns trivially contradict.
    #[test]
    fn intersection() {
        let [foo, bar, baz, qux] = [0, 1, 2, 3].map(FieldId::from);
        let [a, b, c] = [0, 1, 2];

        let pattern_0 = pattern([(foo, &[a]), (bar, &[b, c])]);

        similar_asserts::assert_eq!(
            expected: None,
            found: pattern_0.intersection(&pattern([(bar, &[a]), (foo, &[a])])),
            "expected `foo.0 & bar.{{1, 2}}` and `bar.0 & foo.0` to have no intersection, as they entitle no common \
             state of `bar`",
        );

        similar_asserts::assert_eq!(
            expected: None,
            found: pattern_0.intersection(&pattern([(bar, &[a]), (foo, &[b])])),
            "expected `foo.0 & bar.{{1, 2}}` and `bar.0 & foo.1` to have no intersection, as they entitle no common \
             state of `foo` or `bar`",
        );

        similar_asserts::assert_eq!(
            expected: Some(pattern([(foo, &[a]), (bar, &[b])])),
            found: pattern_0.intersection(&pattern([(bar, &[b]), (foo, &[a])])),
            "expected the intersection of `foo.0 & bar.{{1, 2}}` and `bar.1 & foo.0` to be `foo.0 & bar.1`, the states \
             both patterns entitle",
        );

        similar_asserts::assert_eq!(
            expected: Some(pattern_0.clone()),
            found: pattern_0.intersection(&pattern([(bar, &[b, c]), (foo, &[a, b])])),
            "expected the intersection of `foo.0 & bar.{{1, 2}}` and `bar.{{1, 2}} & foo.{{0, 1}}` to be the first \
             pattern, as the second entitles each state the first entitles",
        );

        similar_asserts::assert_eq!(
            expected: Some(pattern([(foo, &[a]), (bar, &[b])])),
            found: pattern_0.intersection(&pattern([(bar, &[a, b]), (foo, &[a, b])])),
            "expected the intersection of `foo.0 & bar.{{1, 2}}` and `bar.{{0, 1}} & foo.{{0, 1}}` to be \
             `foo.0 & bar.1`, the states both patterns entitle",
        );

        similar_asserts::assert_eq!(
            expected: Some(pattern([(foo, &[a]), (bar, &[b])])),
            found: pattern_0.intersection(&pattern([(bar, &[b])])),
            "expected the intersection of `foo.0 & bar.{{1, 2}}` and `bar.1` to retain `foo.0`, as only the first \
             pattern implicates `foo`",
        );

        similar_asserts::assert_eq!(
            expected: Some(pattern([(foo, &[a]), (bar, &[b]), (baz, &[b])])),
            found: pattern_0.intersection(&pattern([(bar, &[b]), (baz, &[b])])),
            "expected the intersection of `foo.0 & bar.{{1, 2}}` and `bar.1 & baz.1` to retain `foo.0` and `baz.1`, as \
             only one pattern implicates each of `foo` and `baz`",
        );

        similar_asserts::assert_eq!(
            expected: None,
            found: pattern([(qux, &[0])]).intersection(&pattern([(qux, &[1])])),
            "expected `qux.0` and `qux.1` to have no intersection, as they entitle no common state of `qux`",
        );
    }

    /// Space `foo.0 | bar.0` intersected with other spaces, demonstrating that the intersection of two spaces contains
    /// the intersection of each pattern of one with each pattern of the other.
    #[test]
    fn space_intersection() {
        let [foo, bar] = [0, 1].map(FieldId::from);

        let space_0 = space([pattern([(foo, &[0])]), pattern([(bar, &[0])])]);

        similar_asserts::assert_eq!(
            expected: space([
                pattern([(foo, &[0])]),
                pattern([(foo, &[0, 1]), (bar, &[0])]),
                pattern([(foo, &[2]), (bar, &[0])]),
            ]),
            found: space_0.intersection(&space([pattern([(foo, &[0, 1])]), pattern([(foo, &[2])])])),
            "expected the intersection of `foo.0 | bar.0` and `foo.{{0, 1}} | foo.2` to be \
             `foo.0 | foo.{{0, 1}} & bar.0 | foo.2 & bar.0`, omitting the pair `foo.0` and `foo.2`, which has no \
             intersection",
        );

        similar_asserts::assert_eq!(
            expected: space_0.clone(),
            found: space_0.intersection(&space([pattern([])])),
            "expected the intersection of `foo.0 | bar.0` and the trivial tautology to be `foo.0 | bar.0`",
        );

        similar_asserts::assert_eq!(
            expected: space([]),
            found: space_0.intersection(&space([])),
            "expected the intersection of `foo.0 | bar.0` and the trivial contradiction to be the trivial \
             contradiction",
        );
    }

    /// Spaces created from two patterns, where one pattern may cover the other, demonstrating that a space omits a
    /// pattern covered by another, whichever of the two is added first.
    #[test]
    fn covering() {
        let [foo, bar] = [0, 1].map(FieldId::from);
        let [a, b] = [0, 1];

        similar_asserts::assert_eq!(
            expected: space([pattern([(foo, &[a])])]),
            found: NormalSpace::new([pattern([(foo, &[a])]), pattern([(foo, &[a]), (bar, &[b])])]),
            "expected the space created from `foo.0` and `foo.0 & bar.1` to be `foo.0`, as `foo.0` covers \
             `foo.0 & bar.1`, which is added second",
        );

        similar_asserts::assert_eq!(
            expected: space([pattern([(foo, &[a])])]),
            found: NormalSpace::new([pattern([(foo, &[a]), (bar, &[b])]), pattern([(foo, &[a])])]),
            "expected the space created from `foo.0 & bar.1` and `foo.0` to be `foo.0`, as `foo.0` covers \
             `foo.0 & bar.1`, which is added first",
        );

        similar_asserts::assert_eq!(
            expected: space([pattern([(foo, &[a, b])])]),
            found: NormalSpace::new([pattern([(foo, &[a])]), pattern([(foo, &[a, b])])]),
            "expected the space created from `foo.0` and `foo.{{0, 1}}` to be `foo.{{0, 1}}`, as `foo.{{0, 1}}` covers \
             `foo.0`",
        );

        similar_asserts::assert_eq!(
            expected: space([pattern([(foo, &[a])]), pattern([(bar, &[b])])]),
            found: NormalSpace::new([pattern([(foo, &[a])]), pattern([(bar, &[b])])]),
            "expected the space created from `foo.0` and `bar.1` to be `foo.0 | bar.1`, as neither pattern covers the \
             other",
        );

        similar_asserts::assert_eq!(
            expected: space([pattern([(foo, &[a])])]),
            found: NormalSpace::new([pattern([(foo, &[a])]), pattern([(foo, &[a])])]),
            "expected the space created from `foo.0` and `foo.0` to be `foo.0`, as each pattern covers the other",
        );
    }

    /// The space `foo.0 & bar.0 | bar.1` and three others, demonstrating that a space trivially contradicts another
    /// only when each of its patterns trivially contradicts each pattern of the other.
    #[test]
    fn space_contradiction() {
        let [foo, bar, baz] = [0, 1, 2].map(FieldId::from);
        let [a, b, c] = [0, 1, 2];

        let contradicting = space([pattern([(foo, &[a]), (bar, &[a])]), pattern([(bar, &[b])])]);

        similar_asserts::assert_eq!(
            expected: true,
            found: contradicting.trivially_contradicts(&space([pattern([(foo, &[a]), (bar, &[c])])])),
            "expected `foo.0 & bar.0 | bar.1` to trivially contradict `foo.0 & bar.2`, as neither pattern entitles \
             `bar.2`",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: contradicting.trivially_contradicts(&space([pattern([(foo, &[b])])])),
            "expected `foo.0 & bar.0 | bar.1` not to trivially contradict `foo.1`, as `bar.1` does not implicate `foo`",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: contradicting.trivially_contradicts(&space([pattern([(baz, &[a])])])),
            "expected `foo.0 & bar.0 | bar.1` not to trivially contradict `baz.0`, as they implicate no common field",
        );
    }

    /// The space `foo.0 | bar.{0, 1}` and two patterns, demonstrating that a space covers a pattern when any one of its
    /// patterns does.
    #[test]
    fn space_covering() {
        let [foo, bar] = [0, 1].map(FieldId::from);
        let [a, b, c] = [0, 1, 2];

        let covering = space([pattern([(foo, &[a])]), pattern([(bar, &[a, b])])]);

        similar_asserts::assert_eq!(
            expected: true,
            found: covering.covers(&pattern([(foo, &[a]), (bar, &[c])])),
            "expected `foo.0 | bar.{{0, 1}}` to cover `foo.0 & bar.2`, as `foo.0` does",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: covering.covers(&pattern([(bar, &[c])])),
            "expected `foo.0 | bar.{{0, 1}}` not to cover `bar.2`, as neither pattern does",
        );
    }

    /// The minterms of patterns entitling one or more states of each implicated field, demonstrating that a pattern
    /// has one minterm for each combination of its entitled states.
    #[test]
    fn minterms() {
        let [foo, bar] = [0, 1].map(FieldId::from);

        similar_asserts::assert_eq!(
            expected: vec![
                Valuation::from([(foo, 0), (bar, 2)]),
                Valuation::from([(foo, 1), (bar, 2)]),
            ],
            found: pattern([(foo, &[0, 1]), (bar, &[2])]).minterms().collect::<Vec<_>>(),
            "expected `foo.{{0, 1}} & bar.2` to have minterms `{{foo.0, bar.2}}` and `{{foo.1, bar.2}}`, one for each \
             entitled state of `foo`",
        );

        similar_asserts::assert_eq!(
            expected: vec![Valuation::from([(foo, 0)])],
            found: pattern([(foo, &[0])]).minterms().collect::<Vec<_>>(),
            "expected `foo.0` to have the single minterm `{{foo.0}}`",
        );

        similar_asserts::assert_eq!(
            expected: vec![Valuation::default()],
            found: pattern([]).minterms().collect::<Vec<_>>(),
            "expected the pattern implicating no fields to have the single minterm `{{}}`, the empty valuation",
        );
    }

    /// Patterns created from sets of states of `foo`, demonstrating that no pattern is created from no states, as an
    /// entitlement entitles at least one state.
    #[test]
    fn entitling() {
        let foo = FieldId::from(0);

        similar_asserts::assert_eq!(
            expected: Some(pattern([(foo, &[0, 1])])),
            found: NormalPattern::entitling(foo, BTreeSet::from([0, 1])),
            "expected the pattern created from `foo.0` and `foo.1` to be `foo.{{0, 1}}`",
        );

        similar_asserts::assert_eq!(
            expected: None,
            found: NormalPattern::entitling(foo, BTreeSet::new()),
            "expected no pattern to be created from no states of `foo`, as an entitlement entitles at least one state",
        );
    }

    /// Pattern `foo.{0, 1} & bar.2` queried for states of the fields it implicates and of another, demonstrating that
    /// a pattern entitles exactly the states its entitlements entitle.
    #[test]
    fn entitled_states() {
        let [foo, bar, baz] = [0, 1, 2].map(FieldId::from);

        let pattern = pattern([(foo, &[0, 1]), (bar, &[2])]);

        similar_asserts::assert_eq!(
            expected: [true, true],
            found: [pattern.entitles(foo, 0), pattern.entitles(foo, 1)],
            "expected `foo.{{0, 1}} & bar.2` to entitle `foo.0` and `foo.1`",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: pattern.entitles(foo, 2),
            "expected `foo.{{0, 1}} & bar.2` not to entitle `foo.2`, as it entitles other states of `foo`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: pattern.entitles(bar, 2),
            "expected `foo.{{0, 1}} & bar.2` to entitle `bar.2`",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: pattern.entitles(baz, 0),
            "expected `foo.{{0, 1}} & bar.2` not to entitle `baz.0`, as it does not implicate `baz`",
        );
    }

    /// Pattern `foo.0 & bar.{1, 2} & baz.0` filtered by sets of kept fields, demonstrating that filtering retains
    /// exactly the entitlements implicating the kept fields.
    #[test]
    fn filtering() {
        let [foo, bar, baz] = [0, 1, 2].map(FieldId::from);

        let pattern_0 = pattern([(foo, &[0]), (bar, &[1, 2]), (baz, &[0])]);

        similar_asserts::assert_eq!(
            expected: pattern([(bar, &[1, 2])]),
            found: pattern_0.filter_fields(|field| field == bar),
            "expected keeping `bar` to produce `bar.{{1, 2}}`",
        );

        similar_asserts::assert_eq!(
            expected: pattern([(foo, &[0]), (baz, &[0])]),
            found: pattern_0.filter_fields(|field| field == foo || field == baz),
            "expected keeping `foo` and `baz` to produce `foo.0 & baz.0`",
        );

        similar_asserts::assert_eq!(
            expected: pattern_0.clone(),
            found: pattern_0.filter_fields(|_| true),
            "expected keeping all fields to produce the pattern unchanged",
        );

        similar_asserts::assert_eq!(
            expected: pattern([]),
            found: pattern_0.filter_fields(|_| false),
            "expected keeping no fields to produce the pattern implicating no fields",
        );
    }

    /// Spaces of single, set, and multiple entitlements, and the trivial tautology and contradiction, tested against
    /// valuation `{foo.0, bar.1}`, demonstrating that a valuation satisfies a space exactly when it satisfies any one
    /// pattern of the space.
    #[test]
    fn satisfaction() {
        let [foo, bar, baz] = [0, 1, 2].map(FieldId::from);

        let valuation = Valuation::from([(foo, 0), (bar, 1)]);

        similar_asserts::assert_eq!(
            expected: true,
            found: space([pattern([(foo, &[0])])]).satisfied_by(&valuation),
            "expected the valuation to satisfy `foo.0`, as it assigns `foo.0`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: space([pattern([(foo, &[0, 1]), (bar, &[1])])]).satisfied_by(&valuation),
            "expected the valuation to satisfy `foo.{{0, 1}} & bar.1`, as it assigns each implicated field one of its \
             entitled states",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: space([pattern([(foo, &[1])])]).satisfied_by(&valuation),
            "expected the valuation not to satisfy `foo.1`, as it assigns `foo.0`",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: space([pattern([(foo, &[0]), (bar, &[0])])]).satisfied_by(&valuation),
            "expected the valuation not to satisfy `foo.0 & bar.0`, as it assigns `bar.1`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: space([pattern([(foo, &[1])]), pattern([(bar, &[1])])]).satisfied_by(&valuation),
            "expected the valuation to satisfy `foo.1 | bar.1`, as it satisfies `bar.1`, one pattern of the space",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: space([pattern([(baz, &[0])])]).satisfied_by(&valuation),
            "expected the valuation not to satisfy `baz.0`, as it does not assign `baz`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: space([pattern([])]).satisfied_by(&valuation),
            "expected the valuation to satisfy the trivial tautology, containing the pattern implicating no fields",
        );

        similar_asserts::assert_eq!(
            expected: false,
            found: space([]).satisfied_by(&valuation),
            "expected the valuation not to satisfy the trivial contradiction, containing no patterns",
        );
    }

    /// Create a pattern in normal form, implicating each provided field and entitling the states paired with the field.
    fn pattern<const N: usize>(entitlements: [(FieldId, &[Word]); N]) -> NormalPattern {
        NormalPattern {
            entitlements: entitlements
                .into_iter()
                .map(|(field, states)| (field, states.iter().copied().collect()))
                .collect(),
        }
    }

    /// Create a space containing exactly the provided patterns.
    fn space<const N: usize>(patterns: [NormalPattern; N]) -> NormalSpace {
        NormalSpace {
            patterns: patterns.into(),
        }
    }
}
