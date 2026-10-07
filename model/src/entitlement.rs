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
//! ## Notation
//!
//! The docs and diagnostics of the model write an entitlement as the implicated field followed by the entitled states,
//! such as `foo.A` or `foo.{A, B}`. The entitlements of a pattern are separated by `&`, and the patterns of a space by
//! `|`. For example, `foo.{A, B} & bar.C | baz.D` is a space containing two patterns. The notation is that of the
//! model, irrespective of the frontend the model is created by.
//!
//! ## Contradiction
//!
//! A pattern *trivially contradicts* another when the patterns implicate a common field with disjoint entitled states.
//!
//! Patterns *contradict* when the patterns cannot be satisfied simultaneously. A field inhabits a state only when the
//! field and the enclosing peripheral [exist](#ontological), and the [statewise](#statewise) entitlement space of
//! the state is satisfied, so patterns may contradict *without* trivially contradicting.
//!
//! Spaces *contradict* when the spaces cannot be satisfied simultaneously.
//!
//! ## Covering
//!
//! A pattern *covers* another when the set of fields the pattern implicates is a *subset* of the other's, and for each
//! field, the set of entitled states is a *superset* of the set for the corresponding field in the other pattern. A
//! pattern covered by another pattern of a space is *extraneous*, as removing the covered pattern does not affect the
//! satisfying conditions of the space.
//!
//! ## Extraneous entitlements
//!
//! An entitlement is *extraneous* when the implicated field has more than one state, and, while all other entitlements
//! within the same pattern are satisfied, the space is satisfied irrespective of the state inhabited by the field. For
//! example, where `foo` has the states `A` and `B`, the entitlement `foo.{A, B}` is extraneous, as are both
//! entitlements of the space `foo.A | foo.B`.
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
//! The *intersection* of spaces S and T is the space satisfied exactly when *both* S and T are satisfied, containing
//! the intersection of each pattern of S with each pattern of T.
//!
//! For example, the intersection of `foo.{A, B} & bar.C` and `foo.{B, C} & baz.D` is `foo.B & bar.C & baz.D`.
//!
//! ## Valuations
//!
//! A *valuation* describes a state of the device by the states its fields inhabit. A valuation *assigns* a
//! [static](crate::field#dynamic) field the state the field inhabits, or *deems* a field
//! [dynamic](crate::field#dynamic), in which case the field may inhabit any of its values.
//!
//! A valuation *satisfies* a pattern when, for *each* field the pattern implicates, the valuation assigns a state the
//! pattern entitles. A valuation *weakly satisfies* a pattern when, for each of those fields, the valuation assigns a
//! state the pattern entitles, or deems the field *dynamic*, in which case the field may still inhabit a value the
//! pattern entitles. For example, when a valuation assigns `foo.A` and deems `bar` dynamic, the valuation:
//!
//! - satisfies the pattern `foo.A`, as it assigns `foo.A`
//! - weakly satisfies the pattern `foo.A & bar.A`, as it assigns `foo.A`, and `bar` may inhabit the value `A`
//! - neither satisfies nor weakly satisfies the pattern `foo.B`, as it assigns `foo.A`
//!
//! A valuation satisfies, or weakly satisfies, a space when it does so for any one pattern of the space.
//!
//! ### Requirements
//!
//! A field inhabits a state only when the field exists. The *requirements* of a state are the [existence
//! condition](#ontological) of the field and the [statewise](#statewise) entitlement space of the state. A valuation
//! *entails the existence* of a field when it satisfies the existence condition of the field.
//!
//! ### Consistency
//!
//! A valuation is *consistent* when the device can inhabit the state the valuation describes, namely when:
//!
//! 1. the valuation satisfies the requirements of each state it assigns,
//! 1. the valuation assigns a state to, or deems dynamic, each [store field](crate::field#resets) whose existence
//!    it entails, and *only* those fields, and
//! 1. each field in the valuation is deemed dynamic exactly when the valuation weakly satisfies the [hardware
//!    affordance](#hardware-affordance) entitlement space of the field, as the field may then be volatile, so its value
//!    is not statically knowable
//!
//! A pattern can be satisfied exactly when a consistent valuation satisfies the pattern, or, for a pattern of a
//! hardware affordance entitlement space, *weakly* satisfies the pattern. Patterns contradict exactly when no
//! consistent valuation satisfies both patterns, which is when the patterns trivially contradict or the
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
//! An *ontological* entitlement space (OES) defines the requirements for the imposing peripheral or field to exist. The
//! item exists exactly when the space is satisfied.
//!
//! The *existence condition* of a field is the [intersection](#intersection) of the ontological entitlement spaces of
//! the field and of the enclosing peripheral. The field exists exactly when its existence condition is satisfied.
//!
//! An item *comes into existence* when its ontological entitlement space becomes satisfied.
//!
//! ### Circular patterns
//!
//! A state can only be inhabited once the enclosing field exists. An ontological pattern is *circular* when the pattern
//! requires a state that can only be inhabited once the imposing item exists, namely a state of the imposing field, or
//! of a field the imposing peripheral encloses. The pattern may require the state directly, or through the existence
//! conditions of other fields.
//!
//! A circular pattern cannot establish the existence of the item, but can, in a way, sustain the item once another
//! pattern has established its existence. Such a device would be strange, so a circular pattern is likely a mistake.
//! When each pattern that can be satisfied is circular, the item cannot exist.
//!
//! ## Affordance
//!
//! An *affordance* entitlement space (AES) defines the requirements for software to write to the imposing field.
//!
//! ## Hardware affordance
//!
//! A *hardware affordance* entitlement space (HAES) defines the requirements for *hardware* to write to the imposing
//! field. Only fields with modality [`VolatileStore`](crate::field::access_modality::VolatileStore) may impose hardware
//! affordance entitlements, and such a field is considered *volatile* while its hardware affordance entitlement space
//! is satisfied, as hardware may then write to the field, so the field is [dynamic](crate::field#dynamic).
//!
//! The other kinds of space constrain *software*, and so can only be satisfied by [states](crate::field#states). A
//! hardware affordance entitlement space instead describes the behavior of *hardware*, which acts irrespective of what
//! software can know, so the space may be satisfied by the values of volatile fields as well. For example, an
//! enable bit that hardware clears is volatile only while it is enabled.
//!
//! ## Statewise
//!
//! A *statewise* entitlement space (SES) defines the requirements for a field to inhabit the imposing variant.
//! Statewise entitlements are imposed per field, so variants shared by fields that assume the same
//! [schema](crate::schema) may impose independent statewise entitlements.
//!
//! *Only* states can impose statewise entitlements. A [dynamic](crate::field#dynamic) field inhabits a value rather
//! than a state, and hardware may write any value to the field, irrespective of the statewise entitlements the
//! corresponding state imposes.
//!
//! The statewise entitlements of a state are *ignored* when, even without them, the field could inhabit the
//! corresponding value *only* while dynamic, as the entitlements then have no effect. For example, an enable bit that
//! hardware clears is always [volatile](#hardware-affordance) while enabled, so the statewise entitlements of its
//! enabled state are ignored.
//!
//! Ignored entitlements are considered omitted, so they cannot be the reason those of another state are ignored. The
//! statewise entitlements of two states are *mutually ignored* when those of each are ignored only while those of the
//! other are not, in which case *only* those of the state whose field was added to the model first are ignored.

pub(crate) mod algebra;
pub(crate) mod graph;
pub(crate) mod search;

use indexmap::IndexMap;
use itertools::Itertools;
use serde::{Deserialize, Serialize};
use source::{Span, Spanned};

use self::algebra::NormalPattern;
use crate::{Model, Word, field::FieldId, peripheral::PeripheralId, variant::VariantId};

/// A requirement for a particular field to inhabit any one of a particular set of states. (*See
/// [entitlements](self#entitlements)*)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entitlement {
    /// The entitled states in the order they were provided, including duplicates.
    states: Vec<Spanned<Word>>,
}

impl Entitlement {
    /// Create an entitlement to the provided states. If no states are provided, returns `None`.
    ///
    /// *Note: Where a state is provided more than once, the entitled state spans the first occurrence.*
    pub fn new(states: impl IntoIterator<Item = Spanned<Word>>) -> Option<Self> {
        let states = states.into_iter().collect::<Vec<_>>();

        (!states.is_empty()).then_some(Self { states })
    }

    /// An iterator visiting all entitled [states](crate::field#states) in the order they were first provided.
    pub fn states(&self) -> impl Iterator<Item = Spanned<Word>> {
        self.provided_states().unique_by(|state| **state)
    }

    /// An iterator visiting all entitled states in the order they were provided, including duplicates.
    pub(crate) fn provided_states(&self) -> impl Iterator<Item = Spanned<Word>> {
        self.states.iter().copied()
    }
}

/// A [pattern](self#patterns-and-spaces) in the form it was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern {
    /// The entitlements, keyed by field, in the order they were added.
    pub entitlements: IndexMap<FieldId, Spanned<Entitlement>>,
}

/// A set of [patterns](Pattern). (*See [entitlement spaces](self#patterns-and-spaces)*)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    /// The patterns, in the order they were added.
    pub patterns: Vec<Spanned<Pattern>>,
}

impl Space {
    /// An iterator visiting all patterns of the space not [covered](self#covering) by another, in the order they were
    /// added.
    pub(crate) fn uncovered_patterns(&self) -> impl Iterator<Item = &Spanned<Pattern>> {
        self.coverage()
            .filter(|(.., covering)| covering.is_none())
            .map(|(pattern, ..)| pattern)
    }

    /// An iterator visiting all patterns of the space in the order they were added, each paired with the first other
    /// pattern [covering](self#covering) it, if any. Of several equal patterns, the first covers the others.
    pub(crate) fn coverage(
        &self,
    ) -> impl Iterator<Item = (&Spanned<Pattern>, Option<&Spanned<Pattern>>)> {
        let normal_patterns = self
            .patterns
            .iter()
            .map(|pattern| NormalPattern::from(&**pattern))
            .collect::<Vec<_>>();

        self.patterns
            .iter()
            .enumerate()
            .map(move |(index, pattern)| {
                let covered = &normal_patterns[index];
                let covering = normal_patterns
                    .iter()
                    .enumerate()
                    .position(|(other_index, other)| {
                        other.covers(covered) && (other != covered || other_index < index)
                    })
                    .map(|other_index| &self.patterns[other_index]);

                (pattern, covering)
            })
    }
}

/// An [entitlement space](self#imposing-entitlements), identified by its kind and the item imposing it.
#[derive(Debug, Clone, Copy)]
pub enum ImposedSpace {
    /// The ontological entitlement space of the associated peripheral.
    PeripheralOntological(PeripheralId),
    /// The ontological entitlement space of the associated field.
    FieldOntological(FieldId),
    /// The affordance entitlement space of the associated field.
    Affordance(FieldId),
    /// The hardware affordance entitlement space of the associated field.
    HardwareAffordance(FieldId),
    /// The statewise entitlement space of the associated variant within the associated field.
    Statewise(FieldId, VariantId),
}

impl ImposedSpace {
    /// The kind of the space, such as "ontological".
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::PeripheralOntological(..) | Self::FieldOntological(..) => "ontological",
            Self::Affordance(..) => "affordance",
            Self::HardwareAffordance(..) => "hardware affordance",
            Self::Statewise(..) => "statewise",
        }
    }

    /// The space as it was written in the provided model. If the space is omitted, returns `None`.
    pub(crate) fn written(self, model: &Model) -> Option<&Spanned<Space>> {
        match self {
            Self::PeripheralOntological(peripheral) => {
                model[peripheral].ontological_entitlements.as_ref()
            }
            Self::FieldOntological(field) => model[field].ontological_entitlements.as_ref(),
            Self::Affordance(field) => model[field].affordance_entitlements.as_ref(),
            Self::HardwareAffordance(field) => {
                model[field].hardware_affordance_entitlements.as_ref()
            }
            Self::Statewise(field, variant) => model[field].statewise_entitlements.get(&variant),
        }
    }

    /// The descriptor of the item imposing the space in the provided model, such as "field `foo`".
    pub(crate) fn item_descriptor(self, model: &Model) -> String {
        match self {
            Self::PeripheralOntological(peripheral) => {
                format!("peripheral `{}`", *model[peripheral].name)
            }
            Self::FieldOntological(field)
            | Self::Affordance(field)
            | Self::HardwareAffordance(field) => {
                format!("field `{}`", *model[field].name)
            }
            Self::Statewise(field, variant) => {
                format!("state `{}.{}`", *model[field].name, *model[variant].name)
            }
        }
    }

    /// The span of the imposing item's name in the provided model.
    pub(crate) fn item_span(self, model: &Model) -> Span {
        match self {
            Self::PeripheralOntological(peripheral) => model[peripheral].name.span,
            Self::FieldOntological(field)
            | Self::Affordance(field)
            | Self::HardwareAffordance(field) => model[field].name.span,
            Self::Statewise(.., variant) => model[variant].name.span,
        }
    }
}
