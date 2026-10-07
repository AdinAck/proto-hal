//! The model components related to [Registers](Register).
//!
//! A register is located at an offset from the parent [peripheral](crate::peripheral) base address, and defines exactly
//! which MMIO transactions may access the bytes it occupies, through the register [access](#access).
//!
//! Registers host [fields](crate::field), the smallest units of MMIO interaction. Fields are read and written by
//! transactions on the hosting register.
//!
//! # Access
//!
//! A register's *access* is the set of accesses a transaction may make to the register, each having a *width*, the
//! number of bytes accessed, and optionally a *position*, the first of those bytes within the register. A register
//! *inherits* the accesses of the enclosing peripheral, adding its own to them. If neither specifies any, the register
//! is accessed at the [word size](crate#word-size) alone.
//!
//! Accesses are *aligned*, meaning the position is a multiple of the width. An access without a position is permitted
//! at each aligned position. For example, where the word size is 4 bytes, access `2` permits accessing bytes 0 and 1,
//! or bytes 2 and 3, whereas access `2 @ 0` only permits accessing bytes 0 and 1.
//!
//! ## Extraneous accesses
//!
//! An access of a register is *extraneous* when the accesses the register inherits already permit it.
//!
//! ## Extraneous positions
//!
//! The positions of an access width are *extraneous* when the width permits the same accesses without them. For
//! example, where the word size is 4 bytes, the positions in `{2 @ 0, 2 @ 2}` are extraneous, as `{2}` permits the same
//! accesses.
//!
//! ## Inaccessible fields
//!
//! Fields are read and written in their entirety, by a single transaction. A field is *inaccessible* when its domain
//! exceeds each access a transaction may make to the register. For example, where a register only permits access `1`, a
//! field with domain `11:4` is inaccessible, as the field occupies bits of both bytes 0 and 1.
//!
//! # Unmodifiable registers
//!
//! A write transaction writes to all of the bits it accesses, so software writing to one field also writes to the other
//! fields the transaction accesses. Preserving the values those fields inhabit requires writing the values back.
//!
//! While a field is [volatile](crate::entitlement#hardware-affordance), software cannot guarantee that writing back the
//! value of the field preserves it, as hardware may write to the field after software reads the value. While the
//! [affordance](crate::entitlement#affordance) entitlement space of the field is not satisfied, software cannot write a
//! new value to the field either. A register is *unmodifiable* while each transaction that could write to the register
//! accesses a field for which both are the case.
//!
//! The affordance entitlement spaces of the other fields should not be satisfied while the register is unmodifiable, as
//! the model would then permit software to write to a field that cannot be written to. For example, register `foo`
//! hosts fields `bar` and `baz`, and is only accessed in its entirety, where:
//! 1. software may write to `bar` unconditionally,
//! 1. software may write to `baz` only while `bar` inhabits `B`, and
//! 1. hardware may write to `baz` while `bar` inhabits `A`
//!
//! By (2) and (3), `foo` is unmodifiable while `bar` inhabits `A`, so software cannot write `B` to `bar`, contradicting
//! (1).
//!
//! Such a register is not expected to exist, as hardware that permits software to write to `bar` would not locate `bar`
//! in a register where doing so is impossible. The hardware must also do something with the bits written to `baz` while
//! `bar` inhabits `A`. If the bits take effect, software may in fact write to `baz`, contradicting (2). If the bits are
//! ignored, writing back outdated bits is harmless.
//!
//! # Mutually dependent states
//!
//! Fields with mutually dependent states must be transitioned simultaneously, as transitioning either field first would
//! leave its [statewise](crate::entitlement#statewise) entitlements unsatisfied. For example, where state `foo.A`
//! requires `bar.A`, and state `bar.A` requires `foo.A`, a single transaction must write to both fields. When only one
//! of the states requires the other, separate transactions suffice, whether the fields reside in the same register or
//! not.
//!
//! Fields that cannot be accessed by a single transaction do not have mutually dependent states, as software could
//! transition the fields neither to the states nor away from them, and fields exist for software to use.

use std::{fmt, iter};

use derive_more::{From, Into};
use itertools::{Either, Itertools};
use serde::{Deserialize, Serialize};
use source::{Span, Spanned};
use ters::ters;

use crate::{
    Identifier, Leaky, Word,
    field::{Domain, FieldId},
    peripheral::PeripheralId,
    word_size::WordSize,
};

/// A register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Register {
    /// The register name.
    pub name: Spanned<Identifier>,
    /// The offset from the parent peripheral base address.
    pub offset: Spanned<Word>,
    /// The [accesses](crate::register#access) a transaction may make to the register, in addition to those it
    /// inherits.
    pub access: Vec<Access>,
    /// Doc comments pertaining to this register.
    pub docs: Vec<String>,
    /// The [leaky](crate#leaky) qualifier, if applicable.
    pub leaky: Option<Spanned<Leaky>>,
    /// The span of the declaration.
    pub span: Span,
}

/// An [access](self#access) a transaction may make to a register. Displays as its width and position, such as `4` or
/// `1 @ 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Access {
    /// The access width, in bytes.
    pub width: Spanned<Word>,
    /// The position of the first byte accessed within the register, if applicable.
    pub position: Option<Spanned<Word>>,
}

impl Access {
    /// The span of the access, from its width to its position.
    pub(crate) fn span(self) -> Span {
        Span {
            end: self
                .position
                .map_or(self.width.span.end, |position| position.span.end),
            ..self.width.span
        }
    }

    /// The width and position of the access without their spans, which are equal for equal accesses.
    pub(crate) fn key(self) -> (Word, Option<Word>) {
        (*self.width, self.position.map(|position| *position))
    }

    /// Determine whether the access is [aligned](self#access) and resides within a register of the provided word size
    /// or not.
    pub(crate) fn is_valid(self, word_size: WordSize) -> bool {
        word_size.is_multiple_of(*self.width)
            && self.position.is_none_or(|position| {
                word_size
                    .aligned_positions(*self.width)
                    .contains(&*position)
            })
    }

    /// Determine whether the provided accesses permit the access or not.
    ///
    /// # Panics
    ///
    /// If the access has a width of 0.
    pub(crate) fn is_permitted_by(self, accesses: &[Self], word_size: WordSize) -> bool {
        self.positions(word_size).all(|position| {
            accesses
                .iter()
                .filter(|other| *other.width == *self.width)
                .any(|other| other.position.is_none_or(|other| *other == position))
        })
    }

    /// An iterator visiting the domains that may be accessed within a register of the provided word size.
    ///
    /// # Panics
    ///
    /// If the access exceeds the register, or has a width of 0.
    // note: assumes the least significant byte of a register to have the lowest address
    pub(crate) fn domains(self, word_size: WordSize) -> impl Iterator<Item = Domain> {
        self.positions(word_size).map(move |position| {
            let [msb, lsb] = [(position + *self.width) * 8 - 1, position * 8].map(|bit| {
                u8::try_from(bit).expect("expected the access not to exceed the register")
            });

            Domain::new(msb, lsb).expect("expected the access to be at least one byte wide")
        })
    }

    /// An iterator visiting the positions at which the access is permitted within a register of the provided word size.
    ///
    /// # Panics
    ///
    /// If the access has a width of 0.
    fn positions(self, word_size: WordSize) -> impl Iterator<Item = Word> {
        match self.position {
            Some(position) => Either::Left(iter::once(*position)),
            None => Either::Right(word_size.aligned_positions(*self.width)),
        }
    }
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.position {
            Some(position) => write!(f, "{} @ {position}", self.width),
            None => write!(f, "{}", self.width),
        }
    }
}

/// A [`Register`] node in the model.
#[ters]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RegisterNode {
    pub(crate) register: Register,
    /// The parent peripheral.
    #[get(deref)]
    peripheral: PeripheralId,
    /// The child fields, in the order they were added.
    #[get]
    fields: Vec<FieldId>,
}

impl RegisterNode {
    /// Create a node containing the provided register as a child of the provided peripheral, with no child fields.
    pub(crate) fn new(register: Register, peripheral: PeripheralId) -> Self {
        Self {
            register,
            peripheral,
            fields: Vec::new(),
        }
    }

    /// Add the provided field to the child fields of the register.
    pub(crate) fn add_field(&mut self, field: FieldId) {
        self.fields.push(field);
    }
}

/// A handle to a [`Register`] in a [`Model`](crate::Model).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, From, Into, Serialize, Deserialize,
)]
pub struct RegisterId(usize);
