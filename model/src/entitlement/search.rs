//! Structures and algorithms used to determine whether [entitlement patterns](crate::entitlement#patterns-and-spaces)
//! can be satisfied.
//!
//! A pattern can be satisfied exactly when a [consistent](crate::entitlement#consistency) valuation satisfies the
//! pattern, and the search looks for such a valuation. The valuations under construction, and the obligations they must
//! satisfy, are stored by [branches](branch#branches).
//!
//! # Steps
//!
//! The search advances one [branch](branch#branches) at a time, the *active* branch, one [step](Step) at a time, while
//! the other branches wait inactive on a last-in, first-out *stack*. A step is decided by the first of the following
//! *gates* that applies to the active branch:
//!
//! 1. When the valuation satisfies an obligation, the branch *dismisses* the obligation, removing it with no impact on
//!    the valuation, as nothing more is needed to satisfy it.
//! 1. When the valuation assigns a state to a [dynamic](branch#inferences) field, the search *abandons* the branch,
//!    discarding the branch and its valuation, as the value of the field is not statically knowable.
//! 1. When obligations remain, the branch *discharges* its *most constrained* obligation, the first obligation with the
//!    fewest satisfying candidates, removing the obligation from the branch, and proceeds based on the number of
//!    candidates the obligation has:
//!    - With none, the branch is abandoned.
//!    - With one, the valuation is extended by the candidate.
//!    - With more than one, the branch *forks* into one copy per candidate, each extended by the corresponding
//!      candidate, and the search continues with the last fork.
//! 1. When no obligations remain, and the valuation [entails](crate::entitlement#requirements) the existence of any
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
//! A field that *exists* necessarily inhabits one of its states, but the valuation of a branch only gains states from
//! discharging obligations, so a field whose existence is [entailed](crate::entitlement#requirements) by the valuation
//! could be left unassigned. The *exhaustive space* of a [store field](crate::field#resets) is satisfied
//! when the valuation assigns the field any one of its states, or deems the field dynamic. The exhaustive space of a
//! field *becomes* an obligation once the valuation entails the existence of the field, and the field is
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
//! 1. the valuation assigns a state to `foo`, or deems `foo` dynamic,
//! 1. field `foo`, one of its states, or the enclosing peripheral of `foo` imposes an ontological, statewise, or
//!    hardware affordance entitlement implicating a relevant field, or
//! 1. an ontological or hardware affordance entitlement imposed by a relevant field, or by the enclosing peripheral
//!    of a relevant field, implicates `foo`
//!
//! The search adopts the exhaustive spaces only of *relevant* fields, so the fields the search visits are dictated by
//! the queried pattern rather than a sweep of the entire model. Fields deemed *irrelevant* impose no entitlements
//! implicating a relevant field, and determine neither the existence nor the volatility of one, and as such do not
//! impact the valuation. All irrelevant fields are assumed to be able to form a consistent valuation of their own,
//! since the search is conducted on every entitlement space defined by the model.
//!
//! *Note: The search relies on each value an entitlement denotes being a [state](crate::field#states) of the
//! implicated field, so it is conducted only within a graph without [erroneous](crate::validation#tainting)
//! entitlements.*

mod branch;

#[cfg(test)]
mod tests;

use std::iter;

use branch::{Branch, Obligation};

use crate::{
    Word,
    entitlement::{
        algebra::{NormalPattern, NormalSpace, Valuation},
        graph::EntitlementGraph,
    },
    field::FieldId,
};

impl NormalSpace {
    /// Within the provided entitlement graph, determine whether the space can be satisfied or not.
    pub(crate) fn satisfiable(&self, graph: &EntitlementGraph) -> bool {
        Search::from_query(graph, self)
            .collect::<Option<Valuation>>()
            .is_some()
    }

    /// Within the provided entitlement graph, determine whether or not a [consistent](crate::entitlement#consistency)
    /// valuation can satisfy the space while also [weakly satisfying](crate::entitlement#valuations) each of the
    /// provided spaces.
    pub(crate) fn satisfiable_while<'a>(
        &'a self,
        weakly_satisfied: impl IntoIterator<Item = &'a NormalSpace>,
        graph: &'a EntitlementGraph,
    ) -> bool {
        let obligations = iter::once(Obligation::Static(self))
            .chain(weakly_satisfied.into_iter().map(Obligation::Dynamic));

        Search::new(graph, obligations)
            .collect::<Option<Valuation>>()
            .is_some()
    }

    /// Within the provided entitlement graph, determine whether the space
    /// [contradicts](crate::entitlement#contradiction) the provided space or not.
    pub(crate) fn contradicts(&self, other: &Self, graph: &EntitlementGraph) -> bool {
        !self.intersection(other).satisfiable(graph)
    }
}

impl NormalPattern {
    /// Within the provided entitlement graph, determine whether the pattern can be satisfied or not.
    pub(crate) fn satisfiable(&self, graph: &EntitlementGraph) -> bool {
        NormalSpace::new([self.clone()]).satisfiable(graph)
    }
}

impl EntitlementGraph {
    /// Determine whether or not the provided field could inhabit the provided state if the state didn't impose
    /// statewise entitlements.
    pub(crate) fn inhabitable_waiving_statewise(&self, field: FieldId, state: Word) -> bool {
        let branch = Branch::waiving_statewise(field, state, self);

        Search::from_branch(self, branch)
            .collect::<Option<Valuation>>()
            .is_some()
    }

    /// The [exhaustive space](self#exhaustive-spaces) of the provided field. If the field is not a [store
    /// field](crate::field#resets), or has a [vacuous](self#vacuous-states) state, returns `None`.
    pub(super) fn exhaustive_space(&self, field: FieldId) -> Option<NormalSpace> {
        if !self[field].access_modality.is_store() {
            return None;
        }

        let entitled = self.entitled_states(field);

        // note: a numeric field may have too many states to collect, so the states are visited only until the first
        //       vacuous one
        let has_vacuous_state = self[field]
            .states(self)
            .any(|state| !entitled.contains(&state) && self.ses(field, state).is_none());

        (!has_vacuous_state).then(|| {
            NormalSpace::new(NormalPattern::entitling(
                field,
                self[field].states(self).collect(),
            ))
        })
    }
}

/// A search for a [consistent](crate::entitlement#consistency) valuation satisfying a pattern within an entitlement
/// graph, advancing one [step](Step) at a time. (*See [the search](self)*)
struct Search<'a> {
    /// The entitlement graph.
    graph: &'a EntitlementGraph,
    /// The active branch, if any.
    active: Option<Branch<'a>>,
    /// The inactive branches, the last of which the search resumes next.
    stack: Vec<Branch<'a>>,
}

/// An action of the [search](Search), which [resumes](Self::Resume) an inactive branch when no branch is
/// [active](self#steps), and is otherwise decided by the [gates](self#steps).
#[derive(Debug, PartialEq)]
enum Step<'a> {
    /// Resume the branch most recently added to the stack, making it the active branch.
    Resume,
    /// Dismiss the associated obligation of the active branch, as the valuation of the branch satisfies the
    /// obligation.
    Dismiss(Obligation<'a>),
    /// Abandon the active branch, as the valuation of the branch assigns a state to the associated
    /// [dynamic](branch#inferences) field.
    AbandonDynamic(FieldId),
    /// Abandon the active branch, as the valuation of the branch [contradicts](crate::entitlement#contradiction) the
    /// associated obligation, the most constrained obligation of the branch, which has no satisfying candidates.
    AbandonContradicted(Obligation<'a>),
    /// Discharge the associated obligation, the most constrained obligation of the active branch, and extend the
    /// valuation of the branch by the associated candidate, the single satisfying [candidate](branch#branches) of the
    /// obligation.
    Extend {
        obligation: Obligation<'a>,
        candidate: Valuation,
    },
    /// Discharge the associated obligation, the most constrained obligation of the active branch, and fork the branch
    /// into one fork per associated candidate, each [extended](branch#branches) by the corresponding candidate, as the
    /// obligation has more than one satisfying candidate. The last fork becomes the active branch, and the others are
    /// added to the stack.
    Fork {
        obligation: Obligation<'a>,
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
    /// Create a search for a consistent valuation satisfying the provided obligations within the provided entitlement
    /// graph, starting with one active branch, storing the empty valuation.
    fn new(
        graph: &'a EntitlementGraph,
        obligations: impl IntoIterator<Item = Obligation<'a>>,
    ) -> Self {
        Self::from_branch(graph, Branch::new(obligations))
    }

    /// Create a search for a consistent valuation satisfying the provided query within the provided entitlement graph,
    /// starting with one active branch, storing the empty valuation, with the query as its only obligation.
    fn from_query(graph: &'a EntitlementGraph, query: &'a NormalSpace) -> Self {
        Self::new(graph, [Obligation::Static(query)])
    }

    /// Create a search within the provided entitlement graph, starting with the provided branch active.
    fn from_branch(graph: &'a EntitlementGraph, branch: Branch<'a>) -> Self {
        Self {
            graph,
            active: Some(branch),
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
            .or_else(|| self.incongruent_field(branch).map(Step::AbandonDynamic))
            .or_else(|| {
                branch
                    .most_constrained_obligation(self.graph)
                    .map(|(obligation, candidates)| Step::from_candidates(obligation, candidates))
            })
            .unwrap_or_else(|| match self.entailed_field(branch) {
                Some(field) => Step::AdoptExhaustive(field),
                None => Step::Finish(branch.valuation().clone()),
            });

        Some(step)
    }

    /// Perform the provided step, as the step describes.
    fn perform(&mut self, step: &Step<'a>) {
        let graph = self.graph;

        match step {
            Step::Resume => self.active = self.stack.pop(),
            Step::Dismiss(obligation) => self.active_mut().discharge(*obligation),
            Step::AbandonDynamic(..) | Step::AbandonContradicted(..) => self.active = None,
            Step::Extend {
                obligation,
                candidate,
            } => {
                let branch = self.active_mut();
                branch.discharge(*obligation);
                branch.extend(candidate, graph);
            }
            Step::Fork {
                obligation,
                candidates,
            } => {
                let mut branch = self.take_active();
                branch.discharge(*obligation);
                self.stack.extend(
                    candidates
                        .iter()
                        .map(|candidate| branch.extended(candidate, graph)),
                );
                self.active = self.stack.pop();
            }
            // a field that exists may be static or dynamic, and its exhaustive space is satisfied either way
            Step::AdoptExhaustive(field) => {
                let space = graph
                    .exhaustive_spaces
                    .get(field)
                    .expect("expected the adopted field to have an exhaustive space");
                self.active_mut()
                    .obligations
                    .push(Obligation::Dynamic(space));
            }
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

    /// The first [dynamic](branch#inferences) field the valuation of the provided branch assigns a state to, in the
    /// order the fields were added to the model, if any.
    fn incongruent_field(&self, branch: &Branch) -> Option<FieldId> {
        branch
            .valuation()
            .assigned_states()
            .map(|(field, ..)| field)
            .find(|&field| branch.is_dynamic(field, self.graph))
    }

    /// The first [relevant](self#relevance) store field, in the order the fields were added to the model, whose
    /// existence the valuation of the provided branch [entails](crate::entitlement#requirements), and whose
    /// [exhaustive space](self#exhaustive-spaces) the valuation does not satisfy, if any.
    fn entailed_field(&self, branch: &Branch) -> Option<FieldId> {
        let valuation = branch.valuation();

        branch.relevant_fields().find(|&field| {
            self.graph
                .exhaustive_spaces
                .get(&field)
                .is_some_and(|space| !space.weakly_satisfied_by(valuation))
                && self
                    .graph
                    .ontological_spaces(field)
                    .all(|ontological| ontological.satisfied_by(valuation))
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
    fn from_candidates(obligation: Obligation<'a>, mut candidates: Vec<Valuation>) -> Self {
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
