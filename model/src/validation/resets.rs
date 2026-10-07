//! The third [layer](super#layers), validating that fields can [statically](crate::field#dynamic) inhabit their
//! [resets](crate::field#resets) as they come into existence.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use ::diagnostic::{Diagnostic, Diagnostics, Error, Warning};
use derive_more::Deref;
use indexmap::IndexMap;
use itertools::Itertools;

use super::consistency;
use crate::{
    Model, diagnostic,
    entitlement::algebra::{NormalPattern, NormalSpace},
    field::FieldId,
};

/// The initial states of the fields of a model.
#[derive(Deref)]
pub struct Validated {
    /// The model and artifacts produced by consistency validation. (*See [layers](super#layers)*)
    #[deref]
    consistency: consistency::Validated,
    /// The [innate](crate::field#innate) fields, grouped by those that come into existence simultaneously.
    simultaneous_fields: Vec<SimultaneousFields>,
}

/// [Innate](crate::field#innate) fields that come into existence simultaneously, which may be enclosed by different
/// peripherals.
struct SimultaneousFields {
    /// The fields.
    fields: BTreeSet<FieldId>,
    /// The requirements for the fields to come into existence, namely those of the enclosing peripheral that any other
    /// enclosing peripherals depend on.
    requirements: NormalSpace,
    /// The map corresponding the fields to the [relevant](Validated::is_reset_relevant) resets they define,
    /// irrespective of whether the fields are [initially dynamic](crate::field#initially-dynamic), each represented by
    /// the space entitling the reset state.
    ///
    /// *Note: Representing a reset as a space allows the reset to be intersected with other spaces.*
    resets: BTreeMap<FieldId, NormalSpace>,
    /// The space entitling the [initial states](Validated::find_initial_states) known when the fields come into
    /// existence, namely those the requirements entitle, and the resets of the fields that are initially static.
    initial_states: NormalSpace,
}

/// Validate the resets of the fields of a model, given what its entitlements permit, adding the diagnostics to be
/// emitted to the provided diagnostics, producing the initial states of the fields.
pub fn validate(consistency: consistency::Validated, diagnostics: &mut Diagnostics) -> Validated {
    let mut resets = Validated::new(consistency);

    diagnostics.extend(resets.ignored_resets());
    diagnostics.extend(resets.missing_resets());
    diagnostics.extend(resets.volatile_resets());
    diagnostics.extend(resets.uninhabitable_resets());

    // the reformed model defines resets only for initially static fields
    let without_resets = resets
        .iter_field_ids()
        .filter(|&field| resets[field].reset.is_some() && !resets.is_initially_static(field))
        .collect::<Vec<_>>();

    for field in without_resets {
        resets.consistency.model[field].reset = None;
    }

    resets
}

impl Validated {
    /// The [reformed](super#layers) model.
    pub fn into_model(self) -> Model {
        self.consistency.into_model()
    }

    /// Find the [innate](crate::field#innate) fields, and the initial states known as a result.
    fn new(consistency: consistency::Validated) -> Self {
        let mut resets = Self {
            consistency,
            simultaneous_fields: Vec::new(),
        };
        let mut enclosed_fields = IndexMap::<_, Vec<_>>::new();

        for &field in &resets.realizable_fields {
            let requirements = &resets.peripheral_requirements[&resets.enclosing_peripheral(field)];

            enclosed_fields
                .entry(requirements.clone())
                .or_default()
                .push(field);
        }

        // peripherals that come into existence simultaneously are found starting from the one the others depend on, so
        // start from a peripheral that depends on none of those remaining. when P depends on Q, the requirements of P
        // entail those of Q
        while let Some(requirements) = enclosed_fields
            .keys()
            .reduce(|first, other| {
                if first.entails(other, &resets) {
                    other
                } else {
                    first
                }
            })
            .cloned()
        {
            let simultaneous = resets.find_simultaneous_fields(requirements, &mut enclosed_fields);

            resets.simultaneous_fields.push(simultaneous);
        }

        resets
    }

    /// Determine whether the provided field is initially static or not. (*See [initially
    /// dynamic](crate::field#initially-dynamic)*)
    fn is_initially_static(&self, field: FieldId) -> bool {
        self[field].access_modality.is_store()
            && self.simultaneous_fields(field).is_some()
            && !self.may_be_volatile_upon_existence(field)
    }

    /// Validate that resets are defined only by [store fields](crate::field#resets) that are
    /// [innate](crate::field#innate), and only when there is a state in which the field cannot be [volatile upon
    /// existence](crate::field#initially-dynamic). A reset defined by any other field is ignored.
    fn ignored_resets(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        let is_innate = |field| self.simultaneous_fields(field).is_some();

        self.iter_field_ids()
            .filter(|&field| self[field].reset.is_some())
            .filter(move |&field| {
                // the diagnostic for a field that cannot exist covers its reset
                let comes_into_existence_later =
                    self.realizable_fields.contains(&field) && !is_innate(field);

                !self[field].access_modality.is_store()
                    || comes_into_existence_later
                    || self.may_be_volatile_in_all_resets(field)
            })
            .map(move |field| diagnostic::ignored_reset(&self[field], is_innate(field)))
    }

    /// Validate that initially [static](crate::field#dynamic) fields define a reset.
    fn missing_resets(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        let fields = self
            .iter_field_ids()
            .filter(|&field| self[field].reset.is_none() && self.is_initially_static(field))
            .map(|field| (field, &self[field]));

        self.coalesce(fields, |field| *field.access_modality)
            .map(|(.., fields)| diagnostic::missing_reset(&fields))
    }

    /// Validate that [resets](crate::field#resets) are statically knowable, so a field cannot be [volatile upon
    /// existence](crate::field#initially-dynamic) in its reset state. When the field may be volatile upon existence in
    /// all of its states, the reset is [ignored](Self::ignored_resets) instead.
    fn volatile_resets(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_field_ids()
            .filter(|&field| {
                self.resets.contains_key(&field)
                    && self.may_be_volatile_upon_existence(field)
                    && !self.may_be_volatile_in_all_resets(field)
            })
            .map(|field| diagnostic::volatile_reset(self, field))
    }

    /// Validate that the [reset](crate::field#resets) states of the fields that are initially static, and come into
    /// existence simultaneously, can be inhabited simultaneously.
    fn uninhabitable_resets(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.simultaneous_fields
            .iter()
            .flat_map(|simultaneous| {
                let requirements = &simultaneous.requirements;
                let resets = simultaneous
                    .resets
                    .iter()
                    .map(|(&field, reset)| (field, reset))
                    .filter(|&(field, ..)| self.is_initially_static(field))
                    .collect::<Vec<_>>();

                self.reset_contradictions(requirements, resets)
                    .into_iter()
                    .map(move |contradiction| (requirements, contradiction))
            })
            .map(
                |(requirements, contradiction)| match contradiction.keys().exactly_one() {
                    Ok(&field) => diagnostic::uninhabitable_reset(self, &self[field]),
                    Err(fields) => diagnostic::contradicting_resets(
                        self,
                        fields.copied(),
                        &self.contradicted_statewise_spaces(requirements, &contradiction),
                    ),
                },
            )
    }

    /// Find the [innate](crate::field#innate) fields that come into existence simultaneously, beginning with those of
    /// the peripherals with the provided requirements. The peripherals found to come into existence simultaneously are
    /// removed from the provided map, which corresponds the requirements for peripherals to exist to the fields the
    /// peripherals enclose.
    fn find_simultaneous_fields(
        &self,
        requirements: NormalSpace,
        enclosed_fields: &mut IndexMap<NormalSpace, Vec<FieldId>>,
    ) -> SimultaneousFields {
        let mut fields = enclosed_fields
            .shift_remove(&requirements)
            .unwrap_or_default();
        let mut simultaneous = SimultaneousFields {
            fields: BTreeSet::new(),
            resets: BTreeMap::new(),
            initial_states: requirements.clone(),
            requirements,
        };

        loop {
            // 1. find the peripherals whose existence follows from the initial states known so far. a peripheral that
            //    can exist without those found so far may come into existence earlier, so it is left out
            let found = enclosed_fields
                .extract_if(.., |space, _| {
                    simultaneous.initial_states.entails(space, self)
                        && space.entails(&simultaneous.requirements, self)
                })
                .flat_map(|(.., enclosed)| enclosed);

            fields.extend(found);

            // 2. find the fields whose existence follows from the initial states known so far
            let innate = fields
                .extract_if(.., |&mut field| {
                    self.field_ontological
                        .imposed(field)
                        .is_none_or(|space| simultaneous.initial_states.entails(space, self))
                })
                .collect::<Vec<_>>();

            if innate.is_empty() {
                return simultaneous;
            }

            // 3. the resets of those fields may be initial states as well
            simultaneous.resets.extend(
                innate
                    .iter()
                    .filter(|&&field| self.is_reset_relevant(field))
                    .filter_map(|&field| Some((field, self.reset_space(field)?))),
            );
            simultaneous.initial_states =
                self.find_initial_states(&simultaneous.requirements, &simultaneous.resets);
            simultaneous.fields.extend(innate);
        }
    }

    /// Find the space entitling the states known to be inhabited as fields with the provided requirements come into
    /// existence, namely those the requirements entitle, and the provided resets of the fields that are [initially
    /// static](crate::field#initially-dynamic).
    fn find_initial_states(
        &self,
        requirements: &NormalSpace,
        resets: &BTreeMap<FieldId, NormalSpace>,
    ) -> NormalSpace {
        let mut resets = resets.iter().collect::<Vec<_>>();

        loop {
            let initial_states =
                Self::intersect_resets(requirements, resets.iter().map(|&(.., reset)| reset));
            let known = resets.len();

            // the value of an initially dynamic field is not known, so other fields may be volatile as well
            resets.retain(|&(&field, reset)| !self.may_be_volatile(field, reset, &initial_states));

            if resets.len() == known {
                return initial_states;
            }
        }
    }

    /// While the provided space is satisfied, determine whether the provided resets contradict or not.
    fn resets_contradict<'r>(
        &self,
        space: &NormalSpace,
        resets: impl IntoIterator<Item = &'r NormalSpace>,
    ) -> bool {
        !Self::intersect_resets(space, resets).satisfiable(self)
    }

    /// The intersection of the provided space and each of the provided resets.
    fn intersect_resets<'r>(
        space: &NormalSpace,
        resets: impl IntoIterator<Item = &'r NormalSpace>,
    ) -> NormalSpace {
        resets
            .into_iter()
            .fold(space.clone(), |space, reset| space.intersection(reset))
    }

    /// The space entitling the reset state of the provided field, if applicable.
    fn reset_space(&self, field: FieldId) -> Option<NormalSpace> {
        let reset = *self.resets.get(&field)?;

        Some(NormalSpace::new(NormalPattern::entitling(
            field,
            BTreeSet::from([reset]),
        )))
    }

    /// Determine whether the reset of the provided field is relevant or not. A reset is *relevant* when the reset state
    /// imposes [statewise](crate::entitlement#statewise) entitlements, or any entitlement implicates the field, as the
    /// reset may then affect whether other fields exist, are volatile, or can inhabit their resets.
    fn is_reset_relevant(&self, field: FieldId) -> bool {
        self.imposing_fields(field).next().is_some()
            || self
                .resets
                .get(&field)
                .is_some_and(|&reset| self.ses(field, reset).is_some())
    }

    /// While the provided satisfiable requirements are satisfied, find the contradictions between the provided resets.
    /// A contradiction is a *minimal* group of resets that cannot be inhabited simultaneously, where the resets of the
    /// group could be inhabited simultaneously if any one of them were removed. No reset belongs to more than one
    /// contradiction.
    fn reset_contradictions<'s>(
        &'s self,
        requirements: &'s NormalSpace,
        mut resets: Vec<(FieldId, &'s NormalSpace)>,
    ) -> Vec<BTreeMap<FieldId, &'s NormalSpace>> {
        let mut contradictions = Vec::new();

        while self.resets_contradict(requirements, resets.iter().map(|&(.., reset)| reset)) {
            let mut contradiction = BTreeMap::new();
            let mut candidates = resets.clone();

            while !self.resets_contradict(requirements, contradiction.values().copied()) {
                // 1. find the shortest prefix of the candidates that cannot be inhabited alongside the resets found so
                //    far. a binary search suffices, as each longer prefix cannot be either
                let lengths = (0..candidates.len()).collect::<Vec<_>>();
                let length = lengths.partition_point(|&length| {
                    let prefix = candidates[..length].iter().map(|&(.., reset)| reset);

                    !self.resets_contradict(
                        requirements,
                        prefix.chain(contradiction.values().copied()),
                    )
                });

                // 2. the last reset of the prefix belongs to the contradiction, as the resets can be inhabited without
                //    it
                candidates.truncate(length);
                contradiction.extend(candidates.pop());
            }

            resets.retain(|(field, ..)| !contradiction.contains_key(field));
            contradictions.push(contradiction);
        }

        contradictions
    }

    /// While the provided requirements are satisfied, find the [statewise](crate::entitlement#statewise) entitlement
    /// spaces that explain the provided [contradiction](Self::reset_contradictions). Each is imposed by one of the
    /// contradicting reset states and contradicted by the others, and is identified by the field imposing it.
    fn contradicted_statewise_spaces(
        &self,
        requirements: &NormalSpace,
        contradiction: &BTreeMap<FieldId, &NormalSpace>,
    ) -> Vec<FieldId> {
        contradiction
            .keys()
            .copied()
            .filter(|&field| {
                let Some(statewise) = self
                    .resets
                    .get(&field)
                    .and_then(|&reset| self.ses(field, reset))
                else {
                    return false;
                };

                let others = contradiction
                    .iter()
                    .filter(|&(&other, ..)| other != field)
                    .map(|(.., &reset)| reset);

                self.resets_contradict(&requirements.intersection(statewise), others)
            })
            .collect()
    }

    /// Determine whether or not the provided field may be [volatile upon existence](crate::field#initially-dynamic),
    /// irrespective of which of its states the field resets to.
    fn may_be_volatile_in_all_resets(&self, field: FieldId) -> bool {
        let Some(simultaneous) = self.simultaneous_fields(field) else {
            return false;
        };

        self.may_be_volatile_upon_existence(field)
            && self
                .searched_states(field, self.entitled_states(field))
                .into_iter()
                .map(|state| {
                    let reset =
                        NormalSpace::new(NormalPattern::entitling(field, BTreeSet::from([state])));

                    // the state the field resets to may determine whether other fields are volatile
                    let mut resets = simultaneous.resets.clone();
                    resets.insert(field, reset.clone());

                    (
                        reset,
                        self.find_initial_states(&simultaneous.requirements, &resets),
                    )
                })
                .filter(|(reset, initial_states)| !reset.trivially_contradicts(initial_states))
                .all(|(reset, initial_states)| self.may_be_volatile(field, &reset, &initial_states))
    }

    /// Determine whether the provided field may be [volatile upon existence](crate::field#initially-dynamic) or not. If
    /// the field is not [innate](crate::field#innate), returns `false`.
    fn may_be_volatile_upon_existence(&self, field: FieldId) -> bool {
        // a field without a reset may initially inhabit any of its values
        let reset = self
            .reset_space(field)
            .unwrap_or_else(NormalSpace::tautology);

        self.simultaneous_fields(field).is_some_and(|simultaneous| {
            self.may_be_volatile(field, &reset, &simultaneous.initial_states)
        })
    }

    /// The [innate](crate::field#innate) fields that come into existence simultaneously with the provided field. If the
    /// provided field is not innate, returns `None`.
    fn simultaneous_fields(&self, field: FieldId) -> Option<&SimultaneousFields> {
        self.simultaneous_fields
            .iter()
            .find(|simultaneous| simultaneous.fields.contains(&field))
    }

    /// Given a space satisfied by the initial state of the provided field, and the initial states known of other
    /// fields, determine whether the field may be [volatile](crate::entitlement#hardware-affordance) as it comes into
    /// existence or not.
    fn may_be_volatile(
        &self,
        field: FieldId,
        reset: &NormalSpace,
        initial_states: &NormalSpace,
    ) -> bool {
        let Some(volatility) = self.volatility.get(&field) else {
            return false;
        };

        let volatile_states = volatility.intersection(reset).intersection(initial_states);

        self.include_existence_conditions(&volatile_states, |_| true)
            .next()
            .is_some()
    }
}
