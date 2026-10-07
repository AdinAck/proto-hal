//! The model components related to validating a [model](crate).
//!
//! # Layers
//!
//! Validation is conducted in *layers*, each of which relies on what the layers before it establish:
//!
//! 1. The [structure] layer validates names, schemas, and the placement of [memory-mapped items](crate#items), and that
//!    reset and entitlement values are [states](crate::field#states) of the corresponding fields, and establishes the
//!    [entitlement graph](crate::entitlement::graph).
//! 1. The [consistency] layer validates what entitlements permit, and establishes which fields can exist, and when
//!    fields can be [volatile](crate::entitlement#hardware-affordance).
//! 1. The [resets] layer validates that fields can [statically](crate::field#dynamic) inhabit their
//!    [resets](crate::field#resets) as they come into existence, and establishes which fields are
//!    [innate](crate::field#innate), and which of them are initially [static](crate::field#dynamic).
//!
//! Each layer produces its own `Validated` type, containing what the layer establishes along with what the layers
//! before it establish. Only the layer itself can create the type, so a layer cannot be conducted without those it
//! depends on.
//!
//! What a layer finds to be erroneous, ignored, unresolvable, or unable to exist is not considered by the layers after
//! it, so a diagnostic is emitted for the cause of a problem, rather than for its consequences.
//!
//! Each layer also *reforms* the model, transforming it according to what the layer establishes, for the layers after
//! it to operate on. A model is *valid* when no layer emits an error, in which case the model reformed by the last
//! layer is the resulting [`ValidatedModel`].
//!
//! # Tainting
//!
//! An entitlement is *erroneous* when it entitles a value that is not a [state](crate::field#states) of the implicated
//! field. A field is *tainted* when the field, one of its states, or the enclosing peripheral imposes an erroneous
//! ontological, statewise, or hardware affordance entitlement, or when the field is
//! [entangled](crate::entitlement::graph#entanglement) with a tainted field through such an entitlement.
//!
//! The result of a [search](crate::entitlement::search) may depend on any entitlement the search reaches, so the
//! [structure] layer removes tainted fields from the entitlement graph. The diagnostics of the layers after it appear
//! for those fields once the erroneous entitlement is corrected.

mod consistency;
mod encoding;
mod overlap;
mod resets;
mod structure;

#[cfg(test)]
mod tests;

use std::{collections::BTreeSet, hash::Hash};

use ::diagnostic::Diagnostics;
use derive_more::{AsRef, Deref};
use indexmap::IndexMap;
use source::Spanned;

pub use self::encoding::DecodeError;
use crate::{
    Child, Model, Word,
    entitlement::{ImposedSpace, Space},
    field::{Field, FieldId},
    register::{Access, RegisterId},
};

/// A valid [model](Model), as reformed by [validation](Model::validate).
///
/// *Note: Validation currently reforms the model only by removing [resets](crate::field#resets) and
/// [statewise](crate::entitlement#statewise) entitlements that are ignored, so fields define resets only when they are
/// initially [static](crate::field#dynamic).*
#[derive(Debug, Clone, PartialEq, Eq, AsRef, Deref)]
pub struct ValidatedModel {
    model: Model,
}

impl Model {
    /// Validate the model, producing the validated model and the diagnostics to be emitted. If an error is emitted, the
    /// validated model is `None`.
    pub fn validate(self) -> (Option<ValidatedModel>, Diagnostics) {
        let mut diagnostics = Diagnostics::default();

        let structure = structure::validate(self, &mut diagnostics);
        let consistency = consistency::validate(structure, &mut diagnostics);
        let resets = resets::validate(consistency, &mut diagnostics);

        let validated = (!diagnostics.contain_errors()).then(|| ValidatedModel {
            model: resets.into_model(),
        });

        (validated, diagnostics)
    }

    /// The states of the provided field to consider when searching for any state with a particular property, where the
    /// provided states are those entitled by the entitlements the property depends on. A numeric field may have too
    /// many states to search, but the states that are not entitled all affect a search identically, so only the first
    /// of them is included.
    fn searched_states(&self, field: FieldId, entitled: BTreeSet<Word>) -> BTreeSet<Word> {
        match self[field].schema {
            Some(..) => self[field].states(self).collect(),
            None => {
                let unentitled = self[field]
                    .states(self)
                    .find(|state| !entitled.contains(state));

                entitled.into_iter().chain(unentitled).collect()
            }
        }
    }

    /// [Coalesce](crate::diagnostic#coalescing) the provided violations, each paired with the violating item, producing
    /// a group for each diagnostic to be emitted. Violations are grouped when their items are siblings, and the
    /// provided function produces the same key for them. For example, the key of an extraneous access is its width and
    /// position, so the registers of a peripheral that specify the same extraneous access are grouped.
    ///
    /// Each group is paired with the parent of the siblings, and contains the violations in the order they were
    /// provided.
    fn coalesce<C: Child<Parent: Eq + Hash>, T, K: Eq + Hash>(
        &self,
        violations: impl IntoIterator<Item = (C, T)>,
        key: impl Fn(&T) -> K,
    ) -> impl Iterator<Item = (C::Parent, Vec<T>)> {
        let mut groups = IndexMap::<_, Vec<_>>::new();

        for (item, violation) in violations {
            groups
                .entry((self.parent(item), key(&violation)))
                .or_default()
                .push(violation);
        }

        groups
            .into_iter()
            .map(|((parent, ..), violations)| (parent, violations))
    }

    // model sweeps
    // note: not to be confused with *queries* which are located in the crate root

    /// An iterator visiting all entitlement spaces imposed by peripherals, then those imposed by fields and by variants
    /// within fields, grouped by item in the order the items were added.
    fn iter_entitlement_spaces(&self) -> impl Iterator<Item = (ImposedSpace, &Spanned<Space>)> {
        use ImposedSpace::*;

        let peripherals = self.peripherals().map(PeripheralOntological);

        let fields = self.iter_field_ids().flat_map(|field| {
            let statewise = self[field].statewise_entitlements.keys();

            [
                FieldOntological(field),
                Affordance(field),
                HardwareAffordance(field),
            ]
            .into_iter()
            .chain(statewise.map(move |&variant| Statewise(field, variant)))
        });

        peripherals
            .chain(fields)
            .filter_map(|imposed| Some((imposed, imposed.written(self)?)))
    }

    /// An iterator visiting all fields, register by register, in the order they were added.
    fn iter_fields(&self) -> impl Iterator<Item = &Field> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
            .map(|field| &self[field])
    }

    /// An iterator visiting the handles of all fields, register by register, in the order they were added.
    fn iter_field_ids(&self) -> impl Iterator<Item = FieldId> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
    }

    /// An iterator visiting the accesses specified by each peripheral, then those specified by each register, in the
    /// order the items were added.
    fn iter_accesses(&self) -> impl Iterator<Item = &[Access]> {
        let peripherals = self
            .peripherals()
            .map(|peripheral| &*self[peripheral].access);
        let registers = self
            .iter_registers()
            .map(|register| &*self[register].access);

        peripherals.chain(registers)
    }

    /// An iterator visiting all registers, peripheral by peripheral, in the order they were added.
    fn iter_registers(&self) -> impl Iterator<Item = RegisterId> {
        self.peripherals()
            .flat_map(|peripheral| self.registers(peripheral))
    }
}
