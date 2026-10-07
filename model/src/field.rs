//! The model components related to [Fields](Field).
//!
//! A field [domain](Domain) describes the contiguous bit region within its parent [register](crate::register) that it
//! occupies.
//!
//! A field has an [access modality](access_modality), and may expose the variants of a [schema](crate::schema),
//! potentially common to multiple fields. A field without a schema is [numeric](self#numericity).
//!
//! A field may define a [reset](self#resets).
//!
//! # Schema
//!
//! A field's variants are defined by a *schema*. A field without a schema is [numeric](self#numericity). Otherwise,
//! the field either *assumes* a schema, sharing it with the other fields that assume it, or defines *inherent*
//! variants, forming a schema unique to the field. A field may also *refine* schemas, composing their variants into the
//! field's inherent schema.
//!
//! A variant the field does not expose is *foreign* to the field.
// TODO: expand into a full explanation of the relationship between fields and schemas
//!
//! # Compatibility
//!
//! A variant *implies* a particular access when any property of the variant pertains to that access. For example,
//! variants that participate in *reads* (read variants) necessarily implies that the field *must* be readable.
//! Conversely, a *write* variant implies that the field must be *writable*, as does an [inert](crate::variant#inert)
//! variant, since the property of inertness solely pertains to when the variant is *written*.
//!
//! The variants a field *cannot expose* is determined by the field's [access modality](access_modality):
//!
//! | Access modality          | Variants the field cannot expose   |
//! | ------------------------ | ---------------------------------- |
//! | `Read`                   | variants implying write access     |
//! | `Write`                  | variants implying read access      |
//! | `ReadWrite`              | none                               |
//! | `Store`, `VolatileStore` | access-specific and inert variants |
//!
//! Fields with modality `Store` or `VolatileStore` cannot expose access-specific variants, as the data read from and
//! written to such a field are defined as having the same semantics. These fields also cannot expose
//! [inert](crate::variant#inert) variants, as inertness may only apply to ephemeral write operations. (*See [access
//! modalities](access_modality)*)
//!
//! A field is *compatible* with a schema when the field can expose all variants the schema defines.
//!
//! A field *supports* read and/or write access contingent on the allowance of the respective [access
//! modality](access_modality). A field supporting a particular access (read or write) should expose variants
//! participating in that access, as the access would otherwise go unused.
//!
//! # Numericity
//!
//! A field is *numeric* when it has no schema, meaning the values read or written to it have no additional semantics
//! beyond a numeric value. A field is *enumerated* when the values read or written to it have non-numeric semantics,
//! represented as [variants](crate::variant) defined by the field's schema.
//!
//! *Note: Numeric fields imply that *any* value representable by the field is valid.*
//!
//! # Resolvability
//!
//! A field is *resolvable* under the following conditions:
//! 1. the field is capable of *maintaining state* (See [`Store`](access_modality::Store) and
//!    [`VolatileStore`](access_modality::VolatileStore))
//! 1. there exist circumstances in which the field's state is statically determinable
//!
//! Resolvable fields are the foundational elements from which the device model graph is built from. Entitlements that
//! constrain software may only require states of resolvable fields, as those entitlements must be statically
//! enforceable. [Hardware affordance](crate::entitlement#hardware-affordance) entitlements may require states of any
//! [store field](self#resets) (volatile or not), as they describe the behavior of hardware.
//!
//! ## Dynamic
//!
//! A store field is *static* while its state is statically known, and *dynamic* while its value can only be determined
//! at run time. A resolvable field *can* be static, but may be dynamic at times, such as while the field is
//! [volatile](crate::entitlement#hardware-affordance), when the field comes into existence [later than the enclosing
//! peripheral](self#innate), or when the user elects for the field to be dynamic. A field with modality
//! [`VolatileStore`](access_modality::VolatileStore) that hardware may write to unconditionally is always dynamic, and
//! as such is *not* resolvable. Fields with any other modality do not maintain state, so they are neither static nor
//! dynamic.
//!
//! Entitlements that constrain software (which are all except for hardware affordance) are satisfied only by
//! [states](self#states), and so only by static fields.
//!
//! # States
//!
//! A *state* is a value a [store field](self#resets) *statically* inhabits. A [numeric](self#numericity) field may
//! inhabit any value representable by the field [domain](Domain). An [enumerated](self#numericity) field may inhabit
//! only the variants the field exposes.
//!
//! A [dynamic](self#dynamic) field inhabits a *value* rather than a state, as the value is not statically knowable.
//!
//! Store fields expose only [access-agnostic](crate::variant#access-specificity) variants that are not
//! [inert](crate::variant#inert), with distinct discriminants, so the states of an enumerated store field
//! correspond exactly to the variants the field exposes.
//!
//! # Resets
//!
//! A field's *reset* is the [state](self#states) the field initially inhabits, namely when the enclosing peripheral
//! comes into existence. (*See [`ValidatedModel`](crate::ValidatedModel)*)
//!
//! A field is a *store field* when the field has modality [`Store`](access_modality::Store) or
//! [`VolatileStore`](access_modality::VolatileStore). Only store fields define resets, as store fields are
//! [resolvable](self#resolvability), [`VolatileStore`](access_modality::VolatileStore) fields conditionally so.
//!
//! ## Innate
//!
//! A field is *innate* to the enclosing peripheral when it comes into existence simultaneously with the peripheral,
//! namely when its [ontological](crate::entitlement#ontological) entitlement space is satisfied by that of the
//! peripheral combined with the initial [states](self#states) of the fields that come into existence simultaneously.
//! For example, when `foo` resets to `foo.A`, a field requiring `foo.A` is innate, and a field requiring `foo.B` is
//! not.
//!
//! Peripherals may come into existence simultaneously as well. For example, when `foo` resets to `foo.A`, a peripheral
//! requiring `foo.A` comes into existence simultaneously with the enclosing peripheral of `foo`.
//!
//! *Only* innate fields define resets, and an innate field that is initially [static](self#dynamic) *must* define one.
//!
//! A field that is not innate is [initially dynamic](self#initially-dynamic), as the bits the field occupies may have
//! been written to since the enclosing peripheral came into existence. The same applies to an innate field that ceases
//! to exist and later comes into existence again.
//!
//! ## Initially dynamic
//!
//! A store field is *initially dynamic* when its initial value is not statically knowable, namely when:
//! 1. the field is not [innate](self#innate), or
//! 1. the field may be [volatile](crate::entitlement#hardware-affordance) as it comes into existence.
//!
//! An initially dynamic field cannot define a reset.
//!
//! A field may be volatile upon existence unless its hardware affordance entitlement space
//! [contradicts](crate::entitlement#contradiction) the states known to be inhabited at that moment, namely those the
//! enclosing peripheral requires, and the resets of the initially static fields that come into existence
//! simultaneously.
//!
//! An [unresolvable](self#resolvability) state cannot be specified as a reset, such as a state that itself satisfies
//! the hardware affordance entitlement space of the field. A field with such a state may omit its reset, in which case
//! the field is initially dynamic.
//!
//! As an initially dynamic field may initially inhabit any of its values, it may satisfy the hardware affordance
//! entitlement space of other fields, causing the other fields to be considered initially dynamic as well.
//!
//! # Superpositioning
//!
//! Fields are *superpositioned* when their [existence conditions](crate::entitlement#ontological) pairwise
//! [contradict](crate::entitlement#contradiction), so no two of the fields can coexist. The [domains](crate#domain) of
//! superpositioned fields may overlap, as at most one of the fields occupies the overlapping region at a time.
//!
//! Of the superpositioned fields enclosed by a peripheral, at most one is [innate](self#innate), namely the field that
//! exists when the peripheral comes into existence.

pub mod access_modality;

use std::collections::BTreeMap;

use derive_more::{Display, From, Into};
use itertools::Either;
use serde::{Deserialize, Serialize};
use source::{Span, Spanned};
use ters::ters;

use self::access_modality::AccessModality;
use crate::{
    Identifier, Leaky, Model, Word,
    entitlement::Space,
    register::RegisterId,
    schema::SchemaId,
    variant::{AccessQualifier, Variant, VariantId},
};

/// A field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// The field name.
    pub name: Spanned<Identifier>,
    /// The bits of the register the field occupies.
    pub domain: Spanned<Domain>,
    /// The field [access modality](access_modality).
    pub access_modality: Spanned<AccessModality>,
    /// The [schema](crate::field#schema) defining the field's variants, if applicable.
    pub schema: Option<Spanned<SchemaId>>,
    /// The field [reset](crate::field#resets), if applicable.
    pub reset: Option<Spanned<Word>>,
    /// The [ontological](crate::entitlement#ontological) entitlement space, if applicable.
    pub ontological_entitlements: Option<Spanned<Space>>,
    /// The [affordance](crate::entitlement#affordance) entitlement space, if applicable.
    pub affordance_entitlements: Option<Spanned<Space>>,
    /// The [hardware affordance](crate::entitlement#hardware-affordance) entitlement space, if applicable.
    pub hardware_affordance_entitlements: Option<Spanned<Space>>,
    /// The [statewise](crate::entitlement#statewise) entitlement spaces imposed by the variants the field exposes.
    pub statewise_entitlements: BTreeMap<VariantId, Spanned<Space>>,
    /// Doc comments pertaining to this field.
    pub docs: Vec<String>,
    /// The [leaky](crate#leaky) qualifier, if applicable.
    pub leaky: Option<Spanned<Leaky>>,
    /// The span of the declaration.
    pub span: Span,
}

impl Field {
    /// Determine whether the field can [expose](self#compatibility) the provided variant or not.
    pub(crate) fn can_expose(&self, variant: &Variant) -> bool {
        use access_modality::*;

        let access = variant.access.map(|access| *access);

        match *self.access_modality {
            Read => match access {
                Some(access) => access == AccessQualifier::Read,
                None => variant.inert.is_none(),
            },
            Write => access != Some(AccessQualifier::Read),
            ReadWrite => true,
            Store | VolatileStore => access.is_none() && variant.inert.is_none(),
        }
    }

    /// In the provided model, determine whether the provided variant is [foreign](self#schema) to the field or not.
    pub(crate) fn is_foreign(&self, variant: VariantId, model: &Model) -> bool {
        self.schema
            .is_none_or(|schema| *schema != model.parent(variant))
    }

    /// In the provided model, determine whether the provided value is a [state](self#states) of the field or not.
    pub(crate) fn is_state(&self, value: Word, model: &Model) -> bool {
        self.access_modality.is_store()
            && match self.schema {
                Some(..) => self.identified_variant(value, model).is_some(),
                None => value <= self.domain.max_value(),
            }
    }

    /// An iterator visiting all [states](self#states) of the field in the provided model.
    pub(crate) fn states(&self, model: &Model) -> impl Iterator<Item = Word> {
        match self.schema {
            Some(schema) => Either::Left(
                model
                    .agnostic_variants(*schema)
                    .map(|variant| *model[variant].discriminant),
            ),
            None => Either::Right(0..=self.domain.max_value()),
        }
    }

    /// In the provided model, retrieve the [access-agnostic](crate::variant#access-specificity) variant identified by
    /// the provided state of the field. If the field is [numeric](self#numericity) or no such variant exists, returns
    /// `None`.
    pub(crate) fn identified_variant(&self, state: Word, model: &Model) -> Option<VariantId> {
        model
            .agnostic_variants(*self.schema?)
            .find(|&variant| *model[variant].discriminant == state)
    }
}

/// A [`Field`] node in the model.
#[ters]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FieldNode {
    pub(crate) field: Field,
    /// The parent register.
    #[get(deref)]
    register: RegisterId,
}

impl FieldNode {
    /// Create a node containing the provided field as a child of the provided register.
    pub(crate) fn new(field: Field, register: RegisterId) -> Self {
        Self { field, register }
    }
}

/// A handle to a [`Field`] in a [`Model`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, From, Into, Serialize, Deserialize,
)]
pub struct FieldId(usize);

/// A field domain. Displays as its bits, such as `15:0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, Serialize, Deserialize)]
#[display("{msb}:{lsb}")]
pub struct Domain {
    msb: u8,
    lsb: u8,
}

impl Domain {
    /// Create a domain from the provided most and least significant bits, if they are in order.
    pub fn new(msb: u8, lsb: u8) -> Option<Self> {
        (msb >= lsb).then_some(Self { msb, lsb })
    }

    /// The most significant bit.
    pub fn msb(self) -> u8 {
        self.msb
    }

    /// The least significant bit.
    pub fn lsb(self) -> u8 {
        self.lsb
    }

    /// The number of bits.
    pub fn width(self) -> u16 {
        u16::from(self.msb - self.lsb) + 1
    }

    /// The maximum value representable by this domain. (2^width - 1)
    pub fn max_value(self) -> Word {
        // invariant: a domain is at least one bit wide, so the shift is less than `Word::BITS`
        Word::MAX >> Word::BITS.saturating_sub(self.width().into())
    }

    /// Determine whether the provided domain resides entirely within this domain or not.
    pub fn contains(self, other: Self) -> bool {
        self.msb >= other.msb && self.lsb <= other.lsb
    }
}
