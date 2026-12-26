//! The [elaborated](crate#elaboration) device.

use indexmap::IndexMap;
use model::{
    Leaky, Word,
    field::{Domain, access_modality::AccessModality},
    variant::{AccessQualifier, Inert},
};
use source::{Span, Spanned};
use syntax::{
    ast::EntitlementSpace,
    token::{Doc, Ident},
};

/// A device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device<'src> {
    /// The device word size, in bytes.
    pub word_size: Spanned<Word>,
    /// The schemas the enclosed fields assume, in the order they were written.
    pub schemas: IndexMap<Ident<'src>, Schema<'src>>,
    /// The peripherals, in the order they were written.
    pub peripherals: Vec<Peripheral<'src>>,
}

/// A peripheral.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peripheral<'src> {
    /// The peripheral name.
    pub name: Spanned<Ident<'src>>,
    /// The peripheral base address.
    pub address: Spanned<Word>,
    /// The registers, in the order they were written.
    pub registers: Vec<Register<'src>>,
    /// The ontological entitlement space, if applicable.
    pub ontological_entitlements: Option<Spanned<EntitlementSpace<'src>>>,
    /// Doc comments pertaining to this peripheral.
    pub docs: Vec<Doc<'src>>,
    /// The leaky qualifier, if applicable.
    pub leaky: Option<Spanned<Leaky>>,
    /// The span of the declaration.
    pub span: Span,
}

/// A register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Register<'src> {
    /// The register name.
    pub name: Spanned<Ident<'src>>,
    /// The offset from the parent peripheral base address.
    pub offset: Spanned<Word>,
    /// The register access widths, in bytes. Empty when unspecified.
    pub access: Vec<Spanned<Word>>,
    /// The fields, in the order they were written.
    pub fields: Vec<Field<'src>>,
    /// Doc comments pertaining to this register.
    pub docs: Vec<Doc<'src>>,
    /// The leaky qualifier, if applicable.
    pub leaky: Option<Spanned<Leaky>>,
    /// The span of the declaration.
    pub span: Span,
}

/// A field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field<'src> {
    /// The field name.
    pub name: Spanned<Ident<'src>>,
    /// The bits of the register the field occupies.
    pub domain: Spanned<Domain>,
    /// The field access modality.
    pub access_modality: Spanned<AccessModality>,
    /// The schema defining the variants the field exposes, if applicable.
    pub schema: Option<FieldSchema<'src>>,
    /// The field reset, if applicable.
    pub reset: Option<Spanned<Word>>,
    /// The ontological entitlement space, if applicable.
    pub ontological_entitlements: Option<Spanned<EntitlementSpace<'src>>>,
    /// The affordance entitlement space, if applicable.
    pub affordance_entitlements: Option<Spanned<EntitlementSpace<'src>>>,
    /// The hardware affordance entitlement space, if applicable.
    pub hardware_affordance_entitlements: Option<Spanned<EntitlementSpace<'src>>>,
    /// The statewise entitlement spaces, each paired with the name of the variant imposing it.
    pub statewise_entitlements: Vec<(Ident<'src>, Spanned<EntitlementSpace<'src>>)>,
    /// Doc comments pertaining to this field.
    pub docs: Vec<Doc<'src>>,
    /// The leaky qualifier, if applicable.
    pub leaky: Option<Spanned<Leaky>>,
    /// The span of the declaration.
    pub span: Span,
}

/// The schema defining the variants a field exposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldSchema<'src> {
    /// The assumed schema with the associated name.
    Assumed(Spanned<Ident<'src>>),
    /// The associated schema, which is inherent to the field.
    Inherent(Schema<'src>),
}

/// A schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema<'src> {
    /// The schema name, if applicable.
    ///
    /// *Note: Schemas inherent to a field have no name.*
    pub name: Option<Spanned<Ident<'src>>>,
    /// The variants, in the order they were written.
    pub variants: Vec<Variant<'src>>,
    /// Doc comments pertaining to this schema.
    pub docs: Vec<Doc<'src>>,
    /// The span of the declaration, or of the variants written within a field.
    pub span: Span,
}

/// A variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant<'src> {
    /// The variant name.
    pub name: Spanned<Ident<'src>>,
    /// The value the variant is represented by.
    pub discriminant: Spanned<Word>,
    /// The inert qualifier, if applicable.
    pub inert: Option<Spanned<Inert>>,
    /// The access qualifier, if applicable.
    pub access: Option<Spanned<AccessQualifier>>,
    /// Doc comments pertaining to this variant.
    pub docs: Vec<Doc<'src>>,
    /// The span of the declaration.
    pub span: Span,
}
