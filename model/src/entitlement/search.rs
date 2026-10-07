//! Structures and algorithms used to determine whether [entitlement patterns](crate::entitlement#patterns-and-spaces)
//! can be satisfied.
//!
//! A pattern can be satisfied exactly when a [consistent](crate::entitlement#consistency) valuation satisfies the
//! pattern, and the search looks for such a valuation.
//!
//! # Branches
//!
//! A *branch* stores a valuation and a list of *obligations*, the spaces the valuation must satisfy but is not yet
//! known to satisfy. Obligations arise from the queried pattern, from the
//! [requirements](crate::entitlement#consistency) of each state assigned within the valuation, and from the [exhaustive
//! spaces](#exhaustive-spaces) of the fields whose existence the valuation entails. The search starts with one branch,
//! storing the empty valuation, with the queried pattern as its only obligation.
//!
//! A satisfying *candidate* of an obligation is a set of states that, assigned within the valuation, satisfies the
//! obligation, namely a [minterm](crate::entitlement::algebra#minterms) of a pattern of the obligation, restricted to
//! the fields yet to be assigned, where the pattern does not [trivially contradict](crate::entitlement#contradiction)
//! the valuation. The valuation of a branch is *extended* by a candidate when the states of the candidate are assigned
//! within the valuation, and the branch adopts the requirements of *those* states as obligations.
//!
//! # Steps
//!
//! The search advances one branch at a time, the *active* branch, one [step](Step) at a time, while the other branches
//! wait inactive on a last-in, first-out *stack*. A step is decided by the first of the following *gates* that applies
//! to the active branch:
//!
//! 1. When the valuation satisfies an obligation, the branch *dismisses* the obligation, removing it with no impact on
//!    the valuation, as nothing more is needed to satisfy it.
//! 2. When the valuation assigns a state to a [volatile](crate::entitlement#hardware-affordance) field, the search
//!    *abandons* the branch, discarding the branch and its valuation, as the state of the field is not
//!    [statically](crate::entitlement#consistency) knowable. Only fields with modality
//!    [`VolatileStore`](crate::field::access_modality::VolatileStore) are subject to this evaluation.
//! 3. When obligations remain, the branch *discharges* its *most constrained* obligation, the first obligation with the
//!    fewest satisfying candidates, removing the obligation from the branch, and proceeds based on the number of
//!    candidates the obligation has:
//!    - With none, the branch is abandoned.
//!    - With one, the valuation is extended by the candidate.
//!    - With more than one, the branch *forks* into one copy per candidate, each extended by the corresponding
//!      candidate, and the search continues with the last fork.
//! 4. When no obligations remain, and the valuation [entails](crate::entitlement#consistency) the existence of any
//!    [relevant](#relevance) fields with unsatisfied exhaustive spaces, the branch adopts the exhaustive space of the
//!    first of those fields as an obligation. Otherwise, the branch is *satisfied*, and the search finishes, as the
//!    valuation is consistent.
//!
//! Any forks produced are added to the stack, and an abandoned branch is replaced by the branch most recently added to
//! the stack, which the search *resumes*. So the forks of a branch, and the forks of those forks, are exhausted before
//! any branch created earlier. The search finishes once a branch is satisfied, in which case the pattern can be
//! satisfied, or ends once no branch remains, in which case the pattern cannot be satisfied.
//!
//! # Exhaustive spaces
//!
//! A field that *exists* necessarily inhabits one of its states, but the valuation of a branch only gains states
//! from discharging obligations, so a field whose existence is [entailed](crate::entitlement#consistency) by the
//! valuation could be left unassigned. The *exhaustive space* of a [resolvable](crate::field#resolvability) field is
//! satisfied when the valuation assigns the field any one of its states, or when the field is
//! [volatile](crate::entitlement#hardware-affordance), exhaustively providing what the field may be. The exhaustive
//! space of a field *becomes* an obligation once the valuation entails the existence of the field, and the field is
//! [relevant](#relevance) (gate 4), so just like any obligation, the search selects states from the field's exhaustive
//! space as the valuation grows.
//!
//! ## Vacuous states
//!
//! A state is *vacuous* when:
//!
//! 1. the state imposes no [statewise](crate::entitlement#statewise) entitlements, and
//! 1. no [ontological](crate::entitlement#ontological), statewise, or
//!    [hardware affordance](crate::entitlement#hardware-affordance) entitlement entitles the state
//!
//! A field inhabiting a vacuous state has no bearing on the [consistency](crate::entitlement#consistency) of the
//! valuation, as the state *incurs* no additional requirements and *satisfies* no entitlements. So when the valuation
//! entails the existence of a field with vacuous states, that field naturally assumes one of them unless otherwise
//! specified by the valuation, satisfying the [exhaustive space](#exhaustive-spaces) of the field either way.
//! Exhaustive spaces are thus only adopted as obligations when the valuation entails the existence of a field with no
//! vacuous states, as each state of the field *may* affect the consistency of the valuation, so the exhaustive space
//! must be considered like any other obligation.
//!
//! # Relevance
//!
//! A field `foo` is *relevant* to a valuation when:
//!
//! 1. the valuation assigns a state to `foo`,
//! 1. field `foo`, one of its states, or the enclosing peripheral of `foo` imposes an ontological, statewise, or
//!    hardware affordance entitlement implicating a relevant field, or
//! 1. an ontological or hardware affordance entitlement imposed by a relevant field, or by the enclosing peripheral
//!    of a relevant field, implicates `foo`
//!
//! The search adopts the exhaustive spaces only of *relevant* fields, so the fields the search visits are dictated by
//! the queried pattern rather than a sweep of the entire model. Fields deemed *irrelevant* impose no entitlements
//! implicating a relevant field, and decide neither the existence nor the volatility of one, and as such do not impact
//! the valuation. All irrelevant fields are assumed to be able to form a consistent valuation of their own, since the
//! search is conducted on every entitlement space defined by the model.
//!
//! *Note: The search relies on each value an entitlement denotes being a [state](crate::field#states) of the
//! implicated field, which the [uninhabitable](Validation::uninhabitable_entitlements) and
//! [out-of-range](Validation::out_of_range_entitlements) entitlement checks validate.*

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ptr,
};

use crate::validation::{Validation, is_resolvable};
use crate::{
    Model, Word,
    entitlement::{
        algebra::{NormalPattern, NormalSpace, Valuation},
        graph::EntitlementGraph,
    },
    field::FieldId,
};

impl NormalPattern {
    /// Determine whether the pattern can be satisfied or not within the provided validation context.
    pub(crate) fn satisfiable(&self, validation: &Validation) -> bool {
        let query = NormalSpace::new([self.clone()]);

        Search::new(validation, &query)
            .collect::<Option<Valuation>>()
            .is_some()
    }

    /// Determine whether the pattern [contradicts](crate::entitlement#contradiction) the provided pattern or not within
    /// the provided validation context.
    pub(crate) fn contradicts(&self, other: &Self, validation: &Validation) -> bool {
        self.intersection(other)
            .is_none_or(|intersection| !intersection.satisfiable(validation))
    }
}

/// A search for a [consistent](crate::entitlement#consistency) valuation satisfying a pattern within the model under
/// validation, advancing one [step](Step) at a time. (*See [the search](self)*)
struct Search<'a> {
    /// The validation context.
    validation: &'a Validation<'a>,
    /// The active branch, if any.
    active: Option<Branch<'a>>,
    /// The inactive branches, the last of which the search resumes next.
    stack: Vec<Branch<'a>>,
}

/// A [valuation](crate::entitlement#valuations) under construction, and the obligations of the branch. (*See
/// [branches](self#branches)*)
#[derive(Debug, Clone, PartialEq)]
struct Branch<'a> {
    /// The valuation under construction.
    valuation: Valuation,
    /// The spaces the valuation must satisfy but is not yet known to satisfy, in the order they were adopted.
    obligations: Vec<&'a NormalSpace>,
}

/// An action of the [search](Search), which [resumes](Self::Resume) an inactive branch when no branch is
/// [active](self#steps), and is otherwise decided by the [gates](self#steps).
#[derive(Debug, PartialEq)]
enum Step<'a> {
    /// Resume the branch most recently added to the stack, making it the active branch.
    Resume,
    /// Dismiss the associated obligation of the active branch, as the valuation of the branch satisfies the
    /// obligation.
    Dismiss(&'a NormalSpace),
    /// Abandon the active branch, as the valuation of the branch assigns a state to the associated field, which is
    /// [volatile](crate::entitlement#hardware-affordance).
    AbandonVolatile(FieldId),
    /// Abandon the active branch, as the valuation of the branch [contradicts](crate::entitlement#contradiction) the
    /// associated obligation, the most constrained obligation of the branch, which has no satisfying candidates.
    AbandonContradicted(&'a NormalSpace),
    /// Discharge the associated obligation, the most constrained obligation of the active branch, and extend the
    /// valuation of the branch by the associated candidate, the single satisfying [candidate](self#branches) of the
    /// obligation.
    Extend {
        obligation: &'a NormalSpace,
        candidate: Valuation,
    },
    /// Discharge the associated obligation, the most constrained obligation of the active branch, and fork the branch
    /// into one fork per associated candidate, each [extended](self#branches) by the corresponding candidate, as the
    /// obligation has more than one satisfying candidate. The last fork becomes the active branch, and the others are
    /// added to the stack.
    Fork {
        obligation: &'a NormalSpace,
        candidates: Vec<Valuation>,
    },
    /// Adopt the [exhaustive space](self#exhaustive-spaces) of the associated field as an obligation of the active
    /// branch, as the valuation of the branch entails the existence of the field, which is [relevant](self#relevance),
    /// and does not satisfy the space.
    AdoptExhaustive(FieldId),
    /// Finish the search, as the active branch is satisfied, having no obligations, and the valuation of the branch
    /// satisfies the exhaustive space of each relevant field whose existence the valuation entails. The associated
    /// valuation satisfies the queried pattern, and is consistent, leaving [vacuous](self#vacuous-states) states,
    /// and the states of the fields that are [irrelevant](self#relevance), implicit.
    Finish(Valuation),
}

impl<'a> Search<'a> {
    /// Create a search for a consistent valuation satisfying the provided query within the provided validation context,
    /// starting with one active branch, storing the empty valuation, with the query as its only obligation.
    fn new(validation: &'a Validation<'a>, query: &'a NormalSpace) -> Self {
        Self {
            validation,
            active: Some(Branch {
                valuation: Valuation::new(),
                obligations: vec![query],
            }),
            stack: Vec::new(),
        }
    }

    /// The step the search takes next, which [resumes](Step::Resume) an inactive branch when no branch is active, and
    /// is otherwise decided by the first [gate](self#steps) that applies to the active branch. If no branch is active
    /// or remains on the stack, returns `None`.
    fn next_step(&self) -> Option<Step<'a>> {
        let Some(branch) = &self.active else {
            return (!self.stack.is_empty()).then_some(Step::Resume);
        };

        let step = branch
            .satisfied_obligation()
            .map(Step::Dismiss)
            .or_else(|| self.volatile_field(branch).map(Step::AbandonVolatile))
            .or_else(|| {
                branch
                    .most_constrained_obligation()
                    .map(|(obligation, candidates)| Step::from_candidates(obligation, candidates))
            })
            .unwrap_or_else(|| match self.entailed_field(branch) {
                Some(field) => Step::AdoptExhaustive(field),
                None => Step::Finish(branch.valuation.clone()),
            });

        Some(step)
    }

    /// Perform the provided step, as the step describes.
    fn perform(&mut self, step: &Step<'a>) {
        let validation = self.validation;

        match step {
            Step::Resume => self.active = self.stack.pop(),
            Step::Dismiss(obligation) => self.active_mut().discharge(obligation),
            Step::AbandonVolatile(..) | Step::AbandonContradicted(..) => self.active = None,
            Step::Extend {
                obligation,
                candidate,
            } => {
                let branch = self.active_mut();
                branch.discharge(obligation);
                branch.extend(candidate, validation);
            }
            Step::Fork {
                obligation,
                candidates,
            } => {
                let mut branch = self.take_active();
                branch.discharge(obligation);
                self.stack.extend(
                    candidates
                        .iter()
                        .map(|candidate| branch.extended(candidate, validation)),
                );
                self.active = self.stack.pop();
            }
            Step::AdoptExhaustive(field) => self
                .active_mut()
                .obligations
                .push(&validation.exhaustive_spaces[field]),
            Step::Finish(..) => {
                self.active = None;
                self.stack.clear();
            }
        }
    }

    /// The active branch.
    ///
    /// # Panics
    ///
    /// If no branch is active.
    fn active_mut(&mut self) -> &mut Branch<'a> {
        self.active
            .as_mut()
            .expect("expected the search to have an active branch")
    }

    /// Take the active branch, leaving no branch active.
    ///
    /// # Panics
    ///
    /// If no branch is active.
    fn take_active(&mut self) -> Branch<'a> {
        self.active
            .take()
            .expect("expected the search to have an active branch")
    }

    /// The first field, in the order the fields were added to the model, that the valuation of the provided branch
    /// assigns a state to, where the valuation satisfies the hardware affordance entitlement space of the field, making
    /// the field [volatile](crate::entitlement#hardware-affordance), if any.
    fn volatile_field(&self, branch: &Branch) -> Option<FieldId> {
        branch.valuation.keys().copied().find(|field| {
            self.validation
                .entitlement_graph
                .hardware_affordance
                .imposed(*field)
                .is_some_and(|space| space.satisfied_by(&branch.valuation))
        })
    }

    /// The first [relevant](self#relevance) resolvable field, in the order the fields were added to the model, whose
    /// existence the valuation of the provided branch [entails](crate::entitlement#consistency), and whose
    /// [exhaustive space](self#exhaustive-spaces) the valuation does not satisfy, if any.
    fn entailed_field(&self, branch: &Branch) -> Option<FieldId> {
        self.validation
            .relevant_fields(&branch.valuation)
            .into_iter()
            .find(|field| {
                self.validation
                    .exhaustive_spaces
                    .get(field)
                    .is_some_and(|space| !space.satisfied_by(&branch.valuation))
                    && self
                        .validation
                        .entitlement_graph
                        .ontological_spaces(*field)
                        .all(|ontological| ontological.satisfied_by(&branch.valuation))
            })
    }
}

impl<'a> Iterator for Search<'a> {
    type Item = Step<'a>;

    /// Advance the search by one step, if a branch is active or remains on the stack.
    fn next(&mut self) -> Option<Self::Item> {
        let step = self.next_step()?;
        self.perform(&step);

        Some(step)
    }
}

impl<'a> FromIterator<Step<'a>> for Option<Valuation> {
    /// Collect the steps of a search into the valuation the search finishes with, if any.
    fn from_iter<I: IntoIterator<Item = Step<'a>>>(steps: I) -> Self {
        steps.into_iter().find_map(|step| match step {
            Step::Finish(valuation) => Some(valuation),
            _ => None,
        })
    }
}

impl<'a> Step<'a> {
    /// Create the step for the provided obligation from the provided satisfying candidates of the obligation, which
    /// [abandons](Self::AbandonContradicted) the branch with no candidates, [extends](Self::Extend) the valuation by a
    /// single candidate, and [forks](Self::Fork) the branch with more than one.
    fn from_candidates(obligation: &'a NormalSpace, mut candidates: Vec<Valuation>) -> Self {
        match candidates.len() {
            0 => Self::AbandonContradicted(obligation),
            1 => Self::Extend {
                obligation,
                candidate: candidates.remove(0),
            },
            _ => Self::Fork {
                obligation,
                candidates,
            },
        }
    }
}

impl<'a> Branch<'a> {
    /// The first obligation the valuation satisfies, if any.
    fn satisfied_obligation(&self) -> Option<&'a NormalSpace> {
        self.obligations
            .iter()
            .copied()
            .find(|obligation| obligation.satisfied_by(&self.valuation))
    }

    /// The most constrained obligation, the first obligation with the fewest satisfying candidates, and its
    /// satisfying candidates. If the branch has no obligations, returns `None`.
    fn most_constrained_obligation(&self) -> Option<(&'a NormalSpace, Vec<Valuation>)> {
        self.obligations
            .iter()
            .map(|&obligation| (obligation, self.candidates(obligation)))
            .min_by_key(|(.., candidates)| candidates.len())
    }

    /// Discharge the provided obligation, removing it from the obligations of the branch.
    ///
    /// # Panics
    ///
    /// If the provided obligation is not an obligation of the branch.
    fn discharge(&mut self, obligation: &NormalSpace) {
        let index = self
            .obligations
            .iter()
            .position(|&other| ptr::eq(other, obligation))
            .expect("expected the obligation to belong to the branch");

        self.obligations.remove(index);
    }

    /// Extend the valuation by the provided candidate, assigning the states of the candidate within the valuation, and
    /// adopting the requirements of those states, drawn from the provided validation context, as obligations.
    fn extend(&mut self, candidate: &Valuation, validation: &'a Validation) {
        for (&field, &state) in candidate {
            let replaced = self.valuation.insert(field, state);
            assert!(
                replaced.is_none(),
                "violated invariant: candidate replaced a field assignment in the current valuation"
            );

            self.obligations
                .extend(validation.entitlement_graph.requirements(field, state));
        }
    }

    /// Create a copy of the branch, [extended](Self::extend) by the provided candidate within the provided validation
    /// context.
    fn extended(&self, candidate: &Valuation, validation: &'a Validation) -> Self {
        let mut extended = self.clone();
        extended.extend(candidate, validation);
        extended
    }

    /// The satisfying candidates of the provided obligation, namely the minterms of each pattern of the obligation that
    /// does not [trivially contradict](crate::entitlement#contradiction) the valuation, restricted to the fields yet
    /// to be assigned.
    fn candidates(&self, obligation: &NormalSpace) -> Vec<Valuation> {
        let mut candidates = Vec::new();

        for unassigned in obligation
            .patterns()
            .filter_map(|pattern| self.unassigned(pattern))
        {
            candidates.extend(unassigned.minterms());
        }

        candidates
    }

    /// The provided pattern, implicating only the fields yet to be assigned, if the pattern does not
    /// [trivially contradict](crate::entitlement#contradiction) the valuation.
    fn unassigned(&self, pattern: &NormalPattern) -> Option<NormalPattern> {
        let contradicts = pattern.fields().any(|field| {
            self.valuation
                .get(&field)
                .is_some_and(|&state| !pattern.entitles(field, state))
        });

        (!contradicts).then(|| pattern.filter_fields(|field| !self.valuation.contains_key(&field)))
    }
}

impl Validation<'_> {
    /// The fields [relevant](self#relevance) to the provided valuation, in the order the fields were added to the
    /// model.
    fn relevant_fields(&self, valuation: &Valuation) -> BTreeSet<FieldId> {
        let mut relevant = valuation.keys().copied().collect::<BTreeSet<_>>();
        let mut unvisited = relevant.iter().copied().collect::<Vec<_>>();

        while let Some(field) = unvisited.pop() {
            for other in self
                .imposing_fields(field)
                .chain(self.determinant_fields(field))
            {
                if relevant.insert(other) {
                    unvisited.push(other);
                }
            }
        }

        relevant
    }

    /// An iterator visiting all fields imposing an entitlement implicating the provided field, where a field imposes:
    /// 1. its own ontological and hardware affordance entitlements,
    /// 1. the statewise entitlements imposed by its states, and
    /// 1. the ontological entitlements imposed by the enclosing peripheral.
    fn imposing_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
        let graph = &self.entitlement_graph;

        let peripheral_fields = graph
            .peripheral_ontological
            .imposing(field)
            .flat_map(|peripheral| self.registers(peripheral))
            .flat_map(|register| self.fields(register));

        graph
            .field_ontological
            .imposing(field)
            .chain(
                graph
                    .statewise
                    .imposing(field)
                    .map(|(imposing, ..)| imposing),
            )
            .chain(graph.hardware_affordance.imposing(field))
            .chain(peripheral_fields)
    }

    /// An iterator visiting all fields determining whether the provided field exists or is volatile, namely those
    /// implicated by an ontological or hardware affordance entitlement imposed by the field, or by the enclosing
    /// peripheral.
    fn determinant_fields(&self, field: FieldId) -> impl Iterator<Item = FieldId> {
        self.entitlement_graph
            .ontological_spaces(field)
            .chain(self.entitlement_graph.hardware_affordance.imposed(field))
            .flat_map(NormalSpace::patterns)
            .flat_map(NormalPattern::fields)
    }
}

/// Derive the [exhaustive spaces](self#exhaustive-spaces) from the provided entitlement graph of the provided model,
/// producing the map corresponding each resolvable field to its exhaustive space, if applicable.
pub(crate) fn exhaustive_spaces(
    model: &Model,
    graph: &EntitlementGraph,
) -> BTreeMap<FieldId, NormalSpace> {
    let mut entitled_values = HashMap::<FieldId, BTreeSet<Word>>::new();

    for pattern in graph
        .peripheral_ontological
        .spaces()
        .chain(graph.field_ontological.spaces())
        .chain(graph.statewise.spaces())
        .chain(graph.hardware_affordance.spaces())
        .flat_map(NormalSpace::patterns)
    {
        for (field, states) in pattern.entitlements() {
            entitled_values.entry(field).or_default().extend(states);
        }
    }

    model
        .fields
        .iter_enumerated()
        .filter(|(.., node)| is_resolvable(&node.field))
        .filter_map(|(field, node)| {
            let entitled = entitled_values.get(&field);
            let vacuous = |state: Word| {
                !entitled.is_some_and(|entitled| entitled.contains(&state))
                    && graph.statewise.imposed((field, state)).is_none()
            };

            let (states, has_vacuous_state) = match node.field.schema {
                Some(schema) => {
                    let states = model
                        .agnostic_variants(*schema)
                        .map(|variant| *model[variant].discriminant)
                        .collect::<BTreeSet<_>>();
                    let has_vacuous_state = states.iter().any(|&state| vacuous(state));

                    (states, has_vacuous_state)
                }
                // note: numeric states impose no entitlements, so a numeric field with no vacuous states is one
                //       whose values are each entitled by an entitlement, and the values are visited only until
                //       the first vacuous one
                None => (
                    entitled.cloned().unwrap_or_default(),
                    (0..=node.field.domain.max_value()).any(vacuous),
                ),
            };

            // the patterns under which the field is volatile, as the alternative to the field inhabiting a state
            let hardware_affordance = graph
                .hardware_affordance
                .imposed(field)
                .into_iter()
                .flat_map(NormalSpace::patterns)
                .cloned();

            (!has_vacuous_state).then(|| {
                (
                    field,
                    NormalSpace::new(
                        NormalPattern::entitling(field, states)
                            .into_iter()
                            .chain(hardware_affordance),
                    ),
                )
            })
        })
        .collect()
}
