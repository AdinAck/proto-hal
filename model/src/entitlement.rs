//! The model components related to [entitlements](Entitlement).
//!
//! # Entitlements
//!
//! An *entitlement* is a requirement for a particular field to inhabit any one of a particular set of
//! [states](crate::field#states). Entitlements *implicate* the field that hosts the states entitled to. An entitlement
//! denotes each entitled state by value, which corresponds with a [variant](crate::variant) if the implicated field is
//! [enumerated](crate::field#numericity).
//!
//! ## Patterns and spaces
//!
//! A *pattern* is a set of entitlements, each implicating a different field. A pattern is *satisfied* when *each*
//! implicated field inhabits *any* one of its entitled states (in other words, when each entitlement is satisfied).
//!
//! A *space* is a set of patterns. A space is *satisfied* when any one pattern of the space is satisfied.
//!
//! A *tautology* is a space that is invariably satisfied, and a *contradiction* is a space that cannot be satisfied. A
//! space containing an empty pattern is the *trivial tautology*, and an empty space is the *trivial contradiction*.
//!
//! ## Contradiction
//!
//! A pattern *trivially contradicts* another when the patterns implicate a common field with disjoint entitled states.
//!
//! Patterns *contradict* when the patterns cannot be satisfied simultaneously. A field inhabits a state only when the
//! field and the enclosing peripheral [exist](#ontological), and the [statewise](#statewise) entitlement space of
//! the state is satisfied, so patterns may contradict *without* trivially contradicting.
//!
//! ## Covering
//!
//! A pattern *covers* another when the set of fields the pattern implicates is a *subset* of the other's, and for each
//! field, the set of entitled states is a *superset* of the set for the corresponding field in the other pattern. A
//! pattern covered by another pattern of a space is *extraneous*, as removing the covered pattern does not affect the
//! satisfying conditions of the space.
//!
//! ## Intersection
//!
//! The *intersection* of entitlements X and Y implicating the same field is the entitlement to the states both X and
//! Y entitle. Entitlements entitling no common states have no intersection.
//!
//! The *intersection* of patterns P and Q is the pattern satisfied exactly when *both* P and Q are satisfied. The
//! intersection contains the entitlements of P and Q, where entitlements implicating the same field are replaced by
//! their intersection. Patterns that [trivially contradict](#contradiction) have no intersection, as the entitlements
//! implicating the common field have no intersection.
//!
//! For example, the intersection of `foo.{A, B} & bar.C` and `foo.{B, C} & baz.D` is `foo.B & bar.C & baz.D`.
//!
//! ## Valuations
//!
//! A *valuation* is a pattern whose entitlements each entitle exactly one state, which the valuation *assigns* to the
//! implicated field. A valuation *satisfies* a pattern when the valuation assigns each field the pattern implicates
//! one of its entitled states, and satisfies a space when the valuation satisfies any one pattern of the space.
//!
//! ### Consistency
//!
//! A valuation *entails the existence* of a field when the valuation satisfies the [ontological](#ontological)
//! entitlement spaces of the field and of the enclosing peripheral. The *requirements* of a state assigned
//! to a field are those ontological entitlement spaces, and the [statewise](#statewise) entitlement space of the state.
//!
//! A valuation is *consistent* when it describes a statically knowable device state that is possible to inhabit,
//! namely when:
//!
//! - the valuation satisfies the requirements of each state it assigns;
//! - the valuation assigns no state to a [volatile](#hardware-affordance) field, as the state of a volatile field is
//!   not statically knowable;
//! - for each [resolvable](crate::field#resolvability) field the valuation entails the existence of, the valuation
//!   assigns a state to the field, or the field is volatile, as an existing resolvable field that is not volatile
//!   inhabits a statically knowable state.
//!
//! A pattern can be satisfied exactly when a consistent valuation satisfies the pattern. Patterns contradict exactly
//! when no consistent valuation satisfies both patterns, which is when the patterns trivially contradict or the
//! [intersection](#intersection) of the patterns cannot be satisfied.
//!
//! # Imposing entitlements
//!
//! Peripherals, fields, and variants *impose* entitlements in the form of [spaces](#patterns-and-spaces), each kind of
//! space defining the requirements for a particular quality of the imposing item. An omitted space is considered a
//! tautology.
//!
//! ## Ontological
//!
//! An *ontological* entitlement space defines the requirements for the imposing peripheral or field to exist. The
//! item exists exactly when the space is satisfied.
//!
//! ## Affordance
//!
//! An *affordance* entitlement space defines the requirements for software to write to the imposing field.
//!
//! ## Hardware affordance
//!
//! A *hardware affordance* entitlement space defines the requirements for *hardware* to write to the imposing field.
//! Only fields with modality [`VolatileStore`](crate::field::access_modality::VolatileStore) may impose hardware
//! affordance entitlements, and such a field is considered *volatile* while its hardware affordance entitlement space
//! is satisfied, as hardware may then write the field, so the state of the field is not statically knowable.
//!
//! ## Statewise
//!
//! A *statewise* entitlement space defines the requirements for a field to inhabit the imposing variant. Statewise
//! entitlements are imposed per field, so variants shared by fields that assume the same [schema](crate::schema)
//! may impose independent statewise entitlements.

pub(crate) mod algebra;
pub(crate) mod graph;
pub(crate) mod search;

use indexmap::IndexMap;
use source::{Span, Spanned};

use crate::{Word, field::FieldId};

/// A requirement for a particular field to inhabit any one of a particular set of states. (*See
/// [entitlements](self#entitlements)*)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entitlement {
    states: IndexMap<Word, Span>,
}

impl Entitlement {
    /// Create an entitlement to the provided states. If no states are provided, returns `None`.
    ///
    /// *Note: Where a state is provided more than once, the entitled state spans the first occurrence.*
    pub fn new(states: impl IntoIterator<Item = Spanned<Word>>) -> Option<Self> {
        let mut entitled = IndexMap::new();

        for state in states {
            entitled.entry(*state).or_insert(state.span);
        }

        (!entitled.is_empty()).then_some(Self { states: entitled })
    }

    /// An iterator visiting all entitled [states](crate::field#states) in the order they were first provided.
    pub fn states(&self) -> impl Iterator<Item = Spanned<Word>> {
        self.states
            .iter()
            .map(|(&value, &span)| Spanned { inner: value, span })
    }
}

/// A [pattern](self#patterns-and-spaces) in the form it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    /// The entitlements, keyed by field, in the order they were added.
    pub entitlements: IndexMap<FieldId, Spanned<Entitlement>>,
}

/// A set of [patterns](Pattern). (*See [entitlement spaces](self#patterns-and-spaces)*)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    /// The patterns, in the order they were added.
    pub patterns: Vec<Spanned<Pattern>>,
}
