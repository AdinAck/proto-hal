//! The model components related to diagnostics emitted while validating a [model](crate).
//!
//! # Coalescing
//!
//! *Siblings* are items with the same parent, such as the registers a peripheral contains. When siblings violate the
//! same rule in the same way, the violations are *coalesced* into a single diagnostic, which names the siblings and
//! contains an [occurrence](diagnostic#occurrences) for each. For example, when registers `foo` and `bar` of a
//! peripheral each specify the extraneous access `4`, the message of the diagnostic is "access `4` of registers `foo`
//! and `bar` is extraneous".

use std::{
    collections::BTreeSet,
    fmt::{self, Display},
    ops::Range,
};

use diagnostic::{
    Class, Code, Diagnostic, Error, Label, Occurrence, Warning, conjunction, disjunction,
};
use itertools::Itertools;
use source::{Span, Spanned};

use crate::{
    Identifier, Model, Node, WideWord, Word,
    entitlement::{Entitlement, ImposedSpace, Pattern, Space},
    field::{Domain, Field, FieldId, access_modality},
    peripheral::Peripheral,
    register::{Access, Register},
    schema::{AccessSpace, Schema},
    variant::{Variant, VariantId},
    word_size::WordSize,
};

/// A diagnostic kind of the structure of a model.
///
/// *Note: The associated [`Code`] of the diagnostic Kind is derived from the enum discriminant.*
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Structure {
    /// A name given to more than one sibling.
    Duplicate = 1,
    /// A schema without variants.
    EmptySchema,
    /// A schema no field uses.
    UnusedSchema,
    /// Variants occupying the same discriminant within an [access space](crate::schema#access-spaces).
    VariantOverlap,
    /// An [inert](crate::variant#inert) read variant.
    InertReadVariant,
    /// A discriminant exceeding a field domain.
    DiscriminantOutOfRange,
    /// A variant that [cannot be exposed](crate::field#compatibility) by a field.
    InexposableVariant,
    /// A field [incompatible](crate::field#compatibility) with the schema the field assumes.
    IncompatibleField,
    /// A field that [supports](crate::field#compatibility) read access but exposes no
    /// [readable](crate::schema#access-specificity) variants.
    NoReadableVariants,
    /// A field that [supports](crate::field#compatibility) write access but exposes no
    /// [writable](crate::schema#access-specificity) variants.
    NoWritableVariants,
    /// A reset value exceeding the domain of a [numeric](crate::field#numericity) field.
    ResetOutOfRange,
    /// A reset defined by a field whose initial value is not statically knowable, such as a field that is not
    /// [innate](crate::field#innate).
    IgnoredReset,
    /// A reset value identifying no variant exposed by an [enumerated](crate::field#numericity) field.
    UnidentifiedReset,
    /// A [store field](crate::field#resets) without a reset.
    MissingReset,
    /// An [entitlement](crate::entitlement) value identifying no variant exposed by an
    /// [enumerated](crate::field#numericity) field.
    UnidentifiedEntitlement,
    /// An [entitlement](crate::entitlement) value exceeding the domain of the implicated
    /// [numeric](crate::field#numericity) field.
    EntitlementOutOfRange,
    /// A variant imposing [statewise](crate::entitlement#statewise) entitlements within a field the variant is
    /// [foreign](crate::field#schema) to.
    ForeignVariant,
    /// An [entitlement](crate::entitlement) requiring an [unresolvable](crate::field#resolvability) state.
    UnresolvableEntitlement,
    /// An [entitlement space](crate::entitlement#imposing-entitlements) the modality of the imposing field does not
    /// permit.
    UnpermittedEntitlementSpace,
    /// An [ignored](crate::entitlement#statewise) statewise entitlement.
    IgnoredEntitlement,
    /// A [pattern](crate::entitlement#patterns-and-spaces) [covered](crate::entitlement#covering) by another pattern of
    /// its entitlement space.
    CoveredPattern,
    /// A state entitled more than once by the same [entitlement](crate::entitlement).
    DuplicateState,
    /// An [extraneous](crate::entitlement#extraneous-entitlements) entitlement.
    ExtraneousEntitlement,
    /// A [pattern](crate::entitlement#patterns-and-spaces) that cannot be satisfied where its entitlement space
    /// applies.
    UnsatisfiablePattern,
    /// An [ontological](crate::entitlement#ontological) pattern requiring the imposing peripheral or field to already
    /// exist.
    CircularPattern,
    /// A peripheral or field that cannot [exist](crate::entitlement#ontological).
    UnrealizableItem,
    /// A [state](crate::field#states) whose [statewise](crate::entitlement#statewise) entitlement space cannot be
    /// satisfied.
    UninhabitableState,
    /// [Reset](crate::field#resets) states of fields with a common
    /// [existence condition](crate::entitlement#ontological) that cannot be inhabited simultaneously.
    UninhabitableReset,
    /// A [reset](crate::field#resets) state in which the field is
    /// [volatile](crate::entitlement#hardware-affordance).
    VolatileReset,
    /// A field whose [affordance](crate::entitlement#affordance) entitlement space cannot be satisfied.
    UnwritableField,
    /// A field whose [hardware affordance](crate::entitlement#hardware-affordance) entitlement space cannot be
    /// satisfied.
    UnusedVolatility,
    /// A word size exceeding the permitted range.
    InvalidWordSize,
    /// An address that is not word aligned.
    AddressUnaligned,
    /// An address outside the permitted address space.
    AddressOutOfRange,
    /// Peripherals occupying the same addresses.
    PeripheralOverlap,
    /// Registers occupying the same bytes.
    RegisterOverlap,
    /// Fields occupying the same bits.
    FieldOverlap,
    /// A field domain exceeding the parent register domain.
    ExceedsDomain,
    /// An access width that does not divide the word size.
    InvalidAccessWidth,
    /// An access that is not [aligned](crate::register#access).
    UnalignedAccess,
    /// An access position outside the register.
    AccessPositionOutOfRange,
    /// An [access](crate::register#access) specified more than once by the same item.
    DuplicateAccess,
    /// An [extraneous](crate::register#extraneous-accesses) access.
    ExtraneousAccess,
    /// An access width with [extraneous positions](crate::register#extraneous-positions).
    ExtraneousAccessPosition,
    /// An [inaccessible](crate::register#inaccessible-fields) field.
    InaccessibleField,
}

impl diagnostic::Kind for Structure {
    const CLASS: Class = Class::Validation;

    fn code(self) -> Code {
        Code::new(self as u16)
    }
}

/// "{node} `{name}` is defined more than once".
pub(crate) fn duplicate(node: Node, name: &Spanned<Identifier>, first: Span) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::Duplicate,
        format!("{node} `{}` is defined more than once", **name),
        Label::new("duplicate definition here", name.span),
    )
    .supporting_label(Label::new("first definition here", first))
}

// TODO: a correct frontend shouldn't produce empty inherent schemas, as a field without variants is numeric, so the
//       inherent case is caused by a frontend bug, and should indicate as such, as rustc does for internal compiler
//       errors
/// "assumed schema `{schema}` has no variants". When the provided schema is inherent to the provided field, "inherent
/// schema of field `{field}` has no variants". When no field is provided for an inherent schema, "inherent schema has
/// no variants".
pub(crate) fn empty_schema(schema: &Schema, field: Option<&Field>) -> Diagnostic<Warning> {
    let subject = match (&schema.name, field) {
        (Some(name), ..) => format!("assumed schema `{}`", **name),
        (None, Some(field)) => format!("inherent schema of field `{}`", *field.name),
        (None, None) => schema.descriptor(),
    };

    Diagnostic::warning(
        Structure::EmptySchema,
        format!("{subject} has no variants"),
        Label::new(
            "declared here",
            schema.name.as_ref().map_or(schema.span, |name| name.span),
        ),
    )
}

// TODO: a correct frontend shouldn't produce unused schemas, so this diagnostic is caused by a frontend bug, and should
//       indicate as such, as rustc does for internal compiler errors
/// "schema `{schema}` is never used", or "inherent schema is never used".
pub(crate) fn unused_schema(schema: &Schema) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::UnusedSchema,
        format!("{} is never used", schema.descriptor()),
        Label::new(
            "declared here",
            schema.name.as_ref().map_or(schema.span, |name| name.span),
        ),
    )
}

/// "variants {names} overlap, occupying {access space} discriminant `{discriminant}`". When no access space is
/// provided, "variants {names} overlap, occupying discriminant `{discriminant}`".
///
/// Labels each of the provided variants with "`{name}` assigned here".
///
/// note: "a discriminant may identify at most one variant within each access space"
///
/// # Panics
///
/// If no variants are provided.
pub(crate) fn variant_overlap<'a>(
    variants: impl IntoIterator<Item = &'a Variant>,
    space: Option<AccessSpace>,
) -> Diagnostic<Error> {
    let variants = variants.into_iter().collect::<Vec<_>>();
    let (first, others) = variants
        .split_first()
        .expect("expected an overlap to have variants");

    let region = match space {
        Some(space) => format!(
            "{space} discriminant `{}`",
            format_value(*first.discriminant)
        ),
        None => format!("discriminant `{}`", format_value(*first.discriminant)),
    };

    let diagnostic = Diagnostic::error(
        Structure::VariantOverlap,
        format!(
            "variants {} overlap, occupying {region}",
            conjunction(
                variants
                    .iter()
                    .map(|variant| format!("`{}`", *variant.name))
            )
        ),
        Label::new(
            format!("`{}` assigned here", *first.name),
            first.discriminant.span,
        ),
    )
    .note("a discriminant may identify at most one variant within each access space");

    others.iter().fold(diagnostic, |diagnostic, variant| {
        diagnostic.supporting_label(Label::new(
            format!("`{}` assigned here", *variant.name),
            variant.discriminant.span,
        ))
    })
}

/// "read variant `{name}` cannot be inert".
///
/// note: "inertness is a property of writable variants"
///
/// # Panics
///
/// If the provided variant is not inert.
pub(crate) fn inert_read_variant(variant: &Variant) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::InertReadVariant,
        format!("read variant `{}` cannot be inert", *variant.name),
        Label::new(
            "inert qualifier",
            variant
                .inert
                .expect("expected an inert read variant to have an inert qualifier")
                .span,
        ),
    )
    .note("inertness is a property of writable variants")
}

/// "variant `{variant}` with discriminant `{discriminant}` exceeds field `{field}` of width `{width}`".
///
/// note: "discriminant `{discriminant}` does not satisfy `discriminant <= {max value}`"
pub(crate) fn discriminant_out_of_range(variant: &Variant, field: &Field) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::DiscriminantOutOfRange,
        format!(
            "variant `{}` with discriminant `{}` exceeds field `{}` of width `{}`",
            *variant.name,
            format_value(*variant.discriminant),
            *field.name,
            field.domain.width(),
        ),
        Label::new("out-of-range discriminant", variant.discriminant.span),
    )
    .supporting_label(Label::new(
        format!("domain of field `{}`", *field.name),
        field.domain.span,
    ))
    .note(format!(
        "discriminant `{}` does not satisfy `discriminant <= {}`",
        format_value(*variant.discriminant),
        format_value(field.domain.max_value())
    ))
}

// TODO: help: "consider modality `read write` for field `{field}`"
// TODO: for inherent schemas, help: "consider removing qualifier `{qualifier}` from variant `{variant}`"
/// "{qualifier} variant `{variant}` cannot be exposed by field `{field}` with modality `{modality}`", such as "write
/// variant `foo` cannot be exposed by field `bar` with modality `read`".
///
/// When the modality of the provided field is `read`, note: "variants that imply write access cannot be exposed by
/// fields with modality `read`". When the modality of the provided field is `write`, note: "variants that imply read
/// access cannot be exposed by fields with modality `write`". When the modality of the provided field is `store` or
/// `volatile store`, note: "access-specific variants cannot be exposed by fields with modality `{modality}`" for an
/// access qualifier, and "inert variants cannot be exposed by fields with modality `{modality}`" for the inert
/// qualifier.
///
/// # Panics
///
/// If the modality of the provided field is `read write`, or the provided variant has neither an access qualifier nor
/// the inert qualifier.
pub(crate) fn inexposable_variant(variant: &Variant, field: &Field) -> Diagnostic<Error> {
    use access_modality::*;

    let modality = *field.access_modality;

    let note = match (modality, variant.access) {
        (Read, ..) => {
            "variants that imply write access cannot be exposed by fields with modality `read`"
                .to_string()
        }
        (Write, ..) => {
            "variants that imply read access cannot be exposed by fields with modality `write`"
                .to_string()
        }
        (Store | VolatileStore, Some(..)) => {
            format!(
                "access-specific variants cannot be exposed by fields with modality `{modality}`"
            )
        }
        (Store | VolatileStore, None) => {
            format!("inert variants cannot be exposed by fields with modality `{modality}`")
        }
        (ReadWrite, ..) => {
            unreachable!("fields with modality `read write` can expose all variants")
        }
    };

    let (qualifier, span) = match (variant.access, variant.inert) {
        (Some(access), ..) => (access.to_string(), access.span),
        (None, Some(inert)) => ("inert".to_string(), inert.span),
        (None, None) => unreachable!("variants without qualifiers can be exposed by all fields"),
    };

    Diagnostic::error(
        Structure::InexposableVariant,
        format!(
            "{qualifier} variant `{}` cannot be exposed by field `{}` with modality `{modality}`",
            *variant.name, *field.name
        ),
        Label::new(format!("{qualifier} qualifier"), span),
    )
    .supporting_label(Label::new(
        format!("modality of field `{}`", *field.name),
        field.access_modality.span,
    ))
    .note(note)
}

/// "field `{field}` with modality `{modality}` cannot assume schema `{schema}`", containing the provided diagnostics as
/// [children](::diagnostic#children).
///
/// # Panics
///
/// If the provided field doesn't assume a schema.
pub(crate) fn incompatible_field(
    field: &Field,
    schema: &Schema,
    children: impl IntoIterator<Item = Diagnostic<Error>>,
) -> Diagnostic<Error> {
    let diagnostic = Diagnostic::error(
        Structure::IncompatibleField,
        format!(
            "field `{}` with modality `{}` cannot assume {}",
            *field.name,
            *field.access_modality,
            schema.descriptor()
        ),
        Label::new(
            "incompatible schema",
            field
                .schema
                .as_ref()
                .expect("expected an incompatible field to expose a schema")
                .span,
        ),
    )
    .supporting_label(Label::new(
        format!("modality of field `{}`", *field.name),
        field.access_modality.span,
    ));

    children.into_iter().fold(diagnostic, Diagnostic::child)
}

/// "field `{field}` supports read access but exposes no readable variants".
///
/// When the provided field assumes the schema, note: "assumed schema `{schema}` defines no readable variants".
///
/// # Panics
///
/// If the provided field doesn't have a schema.
pub(crate) fn no_readable_variants(field: &Field, schema: &Schema) -> Diagnostic<Warning> {
    missing_variants(
        Structure::NoReadableVariants,
        "read",
        "readable",
        field,
        schema,
    )
}

/// "field `{field}` supports write access but exposes no writable variants".
///
/// When the provided field assumes the schema, note: "assumed schema `{schema}` defines no writable variants".
///
/// # Panics
///
/// If the provided field doesn't have a schema.
pub(crate) fn no_writable_variants(field: &Field, schema: &Schema) -> Diagnostic<Warning> {
    missing_variants(
        Structure::NoWritableVariants,
        "write",
        "writable",
        field,
        schema,
    )
}

/// "reset `{value}` exceeds field `{field}` of width `{width}`".
///
/// note: "reset `{value}` does not satisfy `reset <= {max value}`"
pub(crate) fn reset_out_of_range(value: Spanned<Word>, field: &Field) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::ResetOutOfRange,
        format!(
            "reset `{}` exceeds field `{}` of width `{}`",
            format_value(*value),
            *field.name,
            field.domain.width(),
        ),
        Label::new("out-of-range reset", value.span),
    )
    .supporting_label(Label::new(
        format!("domain of field `{}`", *field.name),
        field.domain.span,
    ))
    .note(format!(
        "reset `{}` does not satisfy `reset <= {}`",
        format_value(*value),
        format_value(field.domain.max_value())
    ))
}

/// "reset of field `{field}` is ignored".
///
/// By the reason the reset is ignored, note:
/// - When the provided field is not a [store field](crate::field#resets), "resets are a property of fields with
///   modality `store` or `volatile store`".
/// - When the field is not [innate](crate::field#innate), "the initial value of a field that does not come into
///   existence with its peripheral is not statically knowable".
/// - When the field may be [volatile upon existence](crate::field#initially-dynamic), "the initial value of a field
///   that may be volatile upon existence is not statically knowable", or, if the field omits hardware affordance
///   entitlements, "fields with modality `volatile store` are always volatile when hardware affordance entitlements are
///   omitted, so the initial value is not statically knowable".
///
/// # Panics
///
/// If the provided field doesn't define a reset, or is a store field that is not innate and doesn't impose ontological
/// entitlements.
pub(crate) fn ignored_reset(field: &Field, is_innate: bool) -> Diagnostic<Warning> {
    let reset = field
        .reset
        .expect("expected an ignored reset to be defined");
    let modality = Label::new(
        format!("modality of field `{}`", *field.name),
        field.access_modality.span,
    );

    let (reason, note) = if !field.access_modality.is_store() {
        (
            modality,
            "resets are a property of fields with modality `store` or `volatile store`",
        )
    } else if !is_innate {
        let space = field
            .ontological_entitlements
            .as_ref()
            .expect("expected a field that is not innate to impose ontological entitlements");

        (
            Label::new(
                format!("ontological entitlement space of `{}`", *field.name),
                space.span,
            ),
            "the initial value of a field that does not come into existence with its peripheral is not statically \
             knowable",
        )
    } else if let Some(space) = &field.hardware_affordance_entitlements {
        (
            Label::new(
                format!("hardware affordance entitlement space of `{}`", *field.name),
                space.span,
            ),
            "the initial value of a field that may be volatile upon existence is not statically knowable",
        )
    } else {
        (
            modality,
            "fields with modality `volatile store` are always volatile when hardware affordance entitlements are \
             omitted, so the initial value is not statically knowable",
        )
    };

    Diagnostic::warning(
        Structure::IgnoredReset,
        format!("reset of field `{}` is ignored", *field.name),
        Label::new("ignored reset", reset.span),
    )
    .supporting_label(reason)
    .note(note)
}

/// "reset `{value}` has no corresponding variant exposed by field `{field}`".
///
/// note: "enumerated field reset values must identify exactly one exposed variant"
///
/// # Panics
///
/// If the provided field doesn't have a schema.
pub(crate) fn unidentified_reset(value: Spanned<Word>, field: &Field) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::UnidentifiedReset,
        format!(
            "reset `{}` has no corresponding variant exposed by field `{}`",
            format_value(*value),
            *field.name
        ),
        Label::new("unidentified reset", value.span),
    )
    .supporting_label(Label::new(
        format!("variants exposed by field `{}`", *field.name),
        field
            .schema
            .expect("expected an unidentified reset to be defined by an enumerated field")
            .span,
    ))
    .note("enumerated field reset values must identify exactly one exposed variant")
}

/// "{fields} with modality `{modality}` has no reset", such as "fields `foo` and `bar` with modality `store` have no
/// reset", where the provided fields are [siblings](self#coalescing) with the same modality.
///
/// note: "resets define the statically known initial state of fields with modality `{modality}`, which is required"
///
/// # Panics
///
/// If no fields are provided.
pub(crate) fn missing_reset(fields: &[&Field]) -> Diagnostic<Error> {
    let (first, rest) = fields.split_first().expect("expected at least one field");
    let modality = *first.access_modality;
    let siblings = Siblings::new(Node::Field, fields.iter().map(|field| &*field.name));
    let occurrence = |field: &&Field| {
        Occurrence::new(Label::new("field without reset", field.name.span))
            .supporting_label(Label::new("field modality", field.access_modality.span))
    };

    let diagnostic = Diagnostic::error(
        Structure::MissingReset,
        format!(
            "{siblings} with modality `{modality}` {} no reset",
            siblings.inflect("has", "have")
        ),
        occurrence(first),
    )
    .note(format!(
        "resets define the statically known initial state of fields with modality `{modality}`, which is required"
    ));

    rest.iter()
        .map(occurrence)
        .fold(diagnostic, Diagnostic::occurrence)
}

/// "entitlement value `{value}` has no corresponding variant exposed by field `{field}`".
///
/// note: "enumerated field entitlement values must identify exactly one exposed variant"
///
/// # Panics
///
/// If the provided field doesn't have a schema.
pub(crate) fn unidentified_entitlement(value: Spanned<Word>, field: &Field) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::UnidentifiedEntitlement,
        format!(
            "entitlement value `{}` has no corresponding variant exposed by field `{}`",
            format_value(*value),
            *field.name
        ),
        Label::new("unidentified entitlement value", value.span),
    )
    .supporting_label(Label::new(
        format!("variants exposed by field `{}`", *field.name),
        field
            .schema
            .expect("expected an unidentified entitlement value to implicate an enumerated field")
            .span,
    ))
    .note("enumerated field entitlement values must identify exactly one exposed variant")
}

/// "entitlement value `{value}` exceeds field `{field}` of width `{width}`".
///
/// note: "entitlement value `{value}` does not satisfy `value <= {max value}`"
pub(crate) fn entitlement_out_of_range(value: Spanned<Word>, field: &Field) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::EntitlementOutOfRange,
        format!(
            "entitlement value `{}` exceeds field `{}` of width `{}`",
            format_value(*value),
            *field.name,
            field.domain.width(),
        ),
        Label::new("out-of-range entitlement value", value.span),
    )
    .supporting_label(Label::new(
        format!("domain of field `{}`", *field.name),
        field.domain.span,
    ))
    .note(format!(
        "entitlement value `{}` does not satisfy `value <= {}`",
        format_value(*value),
        format_value(field.domain.max_value())
    ))
}

/// "state `{state}`, required by {kind} entitlement `{entitlement}` imposed by {item}, is unresolvable", such as "state
/// `A`, required by ontological entitlement `bar.A` imposed by field `foo`, is unresolvable", or, for several states,
/// "states `A` and `B`, required by ontological entitlement `bar.{A, B}` imposed by field `foo`, are unresolvable".
///
/// When the implicated field is a store field, note: "a field inhabits a value rather than a state while hardware may
/// write to the field".
///
/// When the implicated field is not a store field, note: "fields with modality `{modality}` do not maintain state".
pub(crate) fn unresolvable_entitlement(
    model: &Model,
    imposed: ImposedSpace,
    field: &Field,
    entitlement: &Spanned<Entitlement>,
) -> Diagnostic<Error> {
    let kind = imposed.kind();
    let states = entitlement
        .states()
        .map(|state| format!("`{}`", format_state(model, field, *state)))
        .collect::<Vec<_>>();

    let (noun, verb) = match states.as_slice() {
        [_] => ("state", "is"),
        _ => ("states", "are"),
    };

    let note = if field.access_modality.is_store() {
        "a field inhabits a value rather than a state while hardware may write to the field".into()
    } else {
        format!(
            "fields with modality `{}` do not maintain state",
            *field.access_modality
        )
    };

    Diagnostic::error(
        Structure::UnresolvableEntitlement,
        format!(
            "{noun} {}, required by {kind} entitlement `{}` imposed by {}, {verb} unresolvable",
            conjunction(&states),
            format_entitlement(model, field, entitlement),
            imposed.item_descriptor(model)
        ),
        Label::new("entitlement here", entitlement.span),
    )
    .supporting_label(Label::new("implicated field here", field.name.span))
    .supporting_label(Label::new("imposing item here", imposed.item_span(model)))
    .note(note)
}

/// "field `{field}` with modality `read` cannot impose affordance entitlements".
///
/// note: "affordance entitlements constrain software writes, which fields with modality `read` do not support"
///
/// # Panics
///
/// If the provided field doesn't impose affordance entitlements.
pub(crate) fn unpermitted_affordance(field: &Field) -> Diagnostic<Error> {
    unpermitted_entitlement_space(
        "affordance",
        field
            .affordance_entitlements
            .as_ref()
            .expect("expected unpermitted affordance entitlements to be imposed"),
        field,
    )
    .note(format!(
        "affordance entitlements constrain software writes, which fields with modality `{}` do not support",
        *field.access_modality
    ))
}

/// "field `{field}` with modality `{modality}` cannot impose hardware affordance entitlements".
///
/// note: "hardware affordance entitlements only serve to determine whether fields with modality `volatile store` are
/// resolvable"
///
/// # Panics
///
/// If the provided field doesn't impose hardware affordance entitlements.
pub(crate) fn unpermitted_hardware_affordance(field: &Field) -> Diagnostic<Error> {
    unpermitted_entitlement_space(
        "hardware affordance",
        field
            .hardware_affordance_entitlements
            .as_ref()
            .expect("expected unpermitted hardware affordance entitlements to be imposed"),
        field,
    )
    .note(
        "hardware affordance entitlements only serve to determine whether fields with modality `volatile store` are \
         resolvable",
    )
}

// TODO: a correct frontend shouldn't produce statewise entitlements of foreign variants, so this diagnostic is caused
//       by a frontend bug, and should indicate as such, as rustc does for internal compiler errors
/// "statewise entitlement variant `{variant}` is foreign to field `{field}`".
///
/// note: "fields can only inhabit the variants they expose"
pub(crate) fn foreign_statewise_variant(
    variant: &Variant,
    space: &Spanned<Space>,
    field: &Field,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::ForeignVariant,
        format!(
            "statewise entitlement variant `{}` is foreign to field `{}`",
            *variant.name, *field.name
        ),
        Label::new("statewise entitlement space of foreign variant", space.span),
    )
    .supporting_label(Label::new(
        format!("definition of variant `{}`", *variant.name),
        variant.name.span,
    ))
    .note("fields can only inhabit the variants they expose")
}

/// "statewise entitlement `{entitlement}`, imposed by state `{field}.{variant}`, is ignored", where the provided
/// entitlement implicates the provided `implicated` field.
///
/// note: "a field inhabits a value rather than a state while hardware may write to the field"
///
/// note: "only states can impose statewise entitlements"
///
/// When any [mutually ignored](crate::entitlement#statewise) states are provided, each as a field and the variant
/// identifying the state, note: "statewise entitlements imposed by {states} would be ignored if those imposed by state
/// `{field}.{variant}` were not".
pub(crate) fn ignored_entitlement(
    model: &Model,
    (field, variant): (FieldId, VariantId),
    implicated: &Field,
    entitlement: &Spanned<Entitlement>,
    mutually_ignored: &[(FieldId, VariantId)],
) -> Diagnostic<Warning> {
    let state = ImposedSpace::Statewise(field, variant).item_descriptor(model);
    let field = &model[field];

    let diagnostic = Diagnostic::warning(
        Structure::IgnoredEntitlement,
        format!(
            "statewise entitlement `{}`, imposed by {state}, is ignored",
            format_entitlement(model, implicated, entitlement)
        ),
        Label::new("ignored entitlement", entitlement.span),
    )
    .supporting_label(Label::new("imposing state here", model[variant].name.span))
    .supporting_label(match &field.hardware_affordance_entitlements {
        Some(space) => Label::new(
            format!("hardware affordance entitlement space of `{}`", *field.name),
            space.span,
        ),
        None => Label::new(
            format!("modality of field `{}`", *field.name),
            field.access_modality.span,
        ),
    })
    .note("a field inhabits a value rather than a state while hardware may write to the field")
    .note("only states can impose statewise entitlements");

    if mutually_ignored.is_empty() {
        return diagnostic;
    }

    let others = mutually_ignored
        .iter()
        .map(|&(field, variant)| ImposedSpace::Statewise(field, variant).item_descriptor(model));

    diagnostic.note(format!(
        "statewise entitlements imposed by {} would be ignored if those imposed by {state} were not",
        conjunction(others)
    ))
}

/// "{kind} pattern `{pattern}` imposed by {item} is covered by pattern `{covering}`", such as "ontological pattern
/// `bar.A & baz.B` imposed by field `foo` is covered by pattern `bar.A`".
///
/// note: "covered patterns do not affect the satisfying conditions of their respective space, and as such, are
/// extraneous"
pub(crate) fn covered_pattern(
    model: &Model,
    imposed: ImposedSpace,
    pattern: &Spanned<Pattern>,
    covering: &Spanned<Pattern>,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::CoveredPattern,
        format!(
            "{} pattern `{}` imposed by {} is covered by pattern `{}`",
            imposed.kind(),
            format_pattern(model, pattern),
            imposed.item_descriptor(model),
            format_pattern(model, covering)
        ),
        Label::new("covered pattern", pattern.span),
    )
    .supporting_label(Label::new("covering pattern here", covering.span))
    .supporting_label(Label::new("imposing item here", imposed.item_span(model)))
    .note(
        "covered patterns do not affect the satisfying conditions of their respective space, and as such, are \
         extraneous",
    )
}

/// "{kind} entitlement imposed by {item} entitles state `{field}.{state}` more than once", such as "ontological
/// entitlement imposed by field `foo` entitles state `bar.A` more than once".
///
/// note: "duplicate states do not affect the satisfying conditions of the entitlement"
pub(crate) fn duplicate_state(
    model: &Model,
    imposed: ImposedSpace,
    field: &Field,
    state: Spanned<Word>,
    first: Span,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::DuplicateState,
        format!(
            "{} entitlement imposed by {} entitles state `{}.{}` more than once",
            imposed.kind(),
            imposed.item_descriptor(model),
            *field.name,
            format_state(model, field, *state)
        ),
        Label::new("duplicate state here", state.span),
    )
    .supporting_label(Label::new("first state here", first))
    .note("duplicate states do not affect the satisfying conditions of the entitlement")
}

/// "{kind} entitlement `{entitlement}` imposed by {item} is extraneous", such as "ontological entitlement `bar.{A, B}`
/// imposed by field `foo` is extraneous".
///
/// note: "an entitlement is extraneous when, while all other entitlements within the same pattern are satisfied, the
/// space is satisfied irrespective of the state inhabited by the implicated field"
pub(crate) fn extraneous_entitlement(
    model: &Model,
    imposed: ImposedSpace,
    field: &Field,
    entitlement: &Spanned<Entitlement>,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::ExtraneousEntitlement,
        format!(
            "{} entitlement `{}` imposed by {} is extraneous",
            imposed.kind(),
            format_entitlement(model, field, entitlement),
            imposed.item_descriptor(model)
        ),
        Label::new("extraneous entitlement", entitlement.span),
    )
    .supporting_label(Label::new("imposing item here", imposed.item_span(model)))
    .note(
        "an entitlement is extraneous when, while all other entitlements within the same pattern are satisfied, the \
         space is satisfied irrespective of the state inhabited by the implicated field",
    )
}

/// "{kind} pattern `{pattern}` imposed by {item} cannot be satisfied", such as "ontological pattern `bar.B & baz.A`
/// imposed by field `foo` cannot be satisfied".
///
/// note: "unsatisfiable patterns do not affect the satisfying conditions of their respective space, and as such, are
/// extraneous"
pub(crate) fn unsatisfiable_pattern(
    model: &Model,
    imposed: ImposedSpace,
    pattern: &Spanned<Pattern>,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::UnsatisfiablePattern,
        format!(
            "{} pattern `{}` imposed by {} cannot be satisfied",
            imposed.kind(),
            format_pattern(model, pattern),
            imposed.item_descriptor(model)
        ),
        Label::new("unsatisfiable pattern", pattern.span),
    )
    .supporting_label(Label::new("imposing item here", imposed.item_span(model)))
    .note(
        "unsatisfiable patterns do not affect the satisfying conditions of their respective space, and as such, are \
         extraneous",
    )
}

/// "ontological pattern `{pattern}` imposed by {item} requires `{item name}` to already exist", such as "ontological
/// pattern `bar.B` imposed by peripheral `foo` requires `foo` to already exist".
///
/// The notes of [`note_dependence`], with "pattern `{pattern}`" as the subject.
pub(crate) fn circular_pattern(
    model: &Model,
    imposed: ImposedSpace,
    pattern: &Spanned<Pattern>,
    dependent: &BTreeSet<FieldId>,
) -> Diagnostic<Warning> {
    let item = imposed.item_descriptor(model);
    let name = match imposed {
        ImposedSpace::PeripheralOntological(peripheral) => &model[peripheral].name,
        ImposedSpace::FieldOntological(field)
        | ImposedSpace::Affordance(field)
        | ImposedSpace::HardwareAffordance(field)
        | ImposedSpace::Statewise(field, ..) => &model[field].name,
    };
    let text = format_pattern(model, pattern);

    let diagnostic = Diagnostic::warning(
        Structure::CircularPattern,
        format!(
            "ontological pattern `{text}` imposed by {item} requires `{}` to already exist",
            **name
        ),
        Label::new("circular pattern", pattern.span),
    )
    .supporting_label(Label::new("imposing item here", imposed.item_span(model)));

    note_dependence(
        diagnostic,
        model,
        imposed,
        &format!("pattern `{text}`"),
        dependent,
    )
}

/// "field `{field}` cannot statically inhabit state `{state}` on reset".
///
/// note: "the hardware affordance entitlement space of field `{field}` may be satisfied when the field comes into
/// existence inhabiting state `{state}`"
///
/// note: "an unresolvable state cannot be specified as a reset"
///
/// # Panics
///
/// If the provided field doesn't define a reset, or doesn't impose hardware affordance entitlements.
pub(crate) fn volatile_reset(model: &Model, field: FieldId) -> Diagnostic<Error> {
    let field = &model[field];
    let reset = field
        .reset
        .expect("expected a volatile reset to be defined");
    let state = format_state(model, field, *reset);
    let space = field.hardware_affordance_entitlements.as_ref().expect(
        "expected a field with a volatile reset to impose hardware affordance entitlements",
    );

    Diagnostic::error(
        Structure::VolatileReset,
        format!(
            "field `{}` cannot statically inhabit state `{state}` on reset",
            *field.name
        ),
        Label::new("reset state here", reset.span),
    )
    .supporting_label(Label::new(
        format!("hardware affordance entitlement space of `{}`", *field.name),
        space.span,
    ))
    .note(format!(
        "the hardware affordance entitlement space of field `{}` may be satisfied when the field comes into existence \
         inhabiting state `{state}`",
        *field.name
    ))
    .note("an unresolvable state cannot be specified as a reset")
}

/// "reset `{state}` of field `{field}` cannot be inhabited".
///
/// note: "reset states must be inhabitable when the enclosing field comes into existence"
///
/// # Panics
///
/// If the provided field doesn't define a reset.
pub(crate) fn uninhabitable_reset(model: &Model, field: &Field) -> Diagnostic<Error> {
    let reset = field
        .reset
        .expect("expected an uninhabitable reset to be defined");

    Diagnostic::error(
        Structure::UninhabitableReset,
        format!(
            "reset `{}` of field `{}` cannot be inhabited",
            format_state(model, field, *reset),
            *field.name
        ),
        Label::new("reset state here", reset.span),
    )
    .note("reset states must be inhabitable when the enclosing field comes into existence")
}

/// "resets {states} cannot be inhabited simultaneously", such as "resets `foo.A` and `bar.B` cannot be inhabited
/// simultaneously".
///
/// For each of the provided `contradicted` fields, whose reset states impose statewise entitlement spaces contradicted
/// by the other resets, note: "{other resets} contradicts statewise entitlement space of `{state}`", such as "`bar.B`
/// contradicts statewise entitlement space of `foo.A`".
///
/// note: "reset states must be inhabitable when the enclosing field comes into existence"
///
/// note: "reset state consistency is evaluated across fields that come into existence simultaneously"
///
/// # Panics
///
/// If no fields are provided, any of the provided fields doesn't define a reset, or the reset state of a contradicted
/// field doesn't impose statewise entitlements.
pub(crate) fn contradicting_resets(
    model: &Model,
    fields: impl IntoIterator<Item = FieldId>,
    contradicted: &[FieldId],
) -> Diagnostic<Error> {
    let resets = fields
        .into_iter()
        .map(|field| {
            let node = &model[field];
            let reset = node
                .reset
                .expect("expected a contradicting reset to be defined");
            let state = format!("`{}.{}`", *node.name, format_state(model, node, *reset));

            (field, reset, state)
        })
        .collect::<Vec<_>>();

    let ((_, first, _), rest) = resets
        .split_first()
        .expect("expected at least one contradicting reset");

    let mut diagnostic = Diagnostic::error(
        Structure::UninhabitableReset,
        format!(
            "resets {} cannot be inhabited simultaneously",
            conjunction(resets.iter().map(|(.., state)| state))
        ),
        Label::new("reset state here", first.span),
    );

    for (_, reset, _) in rest {
        diagnostic = diagnostic.supporting_label(Label::new("reset state here", reset.span));
    }

    for (field, reset, state) in resets
        .iter()
        .filter(|(field, ..)| contradicted.contains(field))
    {
        let statewise = format!("statewise entitlement space of {state}");
        let others = resets
            .iter()
            .filter(|(other, ..)| other != field)
            .map(|(.., state)| state)
            .collect::<Vec<_>>();
        let contradiction = match others.as_slice() {
            [other] => format!("{other} contradicts"),
            _ => format!("{} contradict", conjunction(others)),
        };

        diagnostic = diagnostic
            .note(format!("{contradiction} {statewise}"))
            .supporting_label(Label::new(
                statewise,
                contradicted_space(model, &model[*field], **reset).span,
            ));
    }

    diagnostic
        .note("reset states must be inhabitable when the enclosing field comes into existence")
        .note("reset state consistency is evaluated across fields that come into existence simultaneously")
}

// TODO: help: "consider removing the hardware affordance entitlement space of field `{field}`, and `volatile` from its
//       modality"
/// By the kind of the provided space:
/// - ontological: "{item} cannot exist", such as "field `foo` cannot exist".
///
///   When any dependent fields are provided, the notes of [`note_dependence`], with {item} as the subject.
/// - statewise: "state `{state}` cannot be inhabited".
///
///   When any contradicting ontological entitlement spaces are provided, note: "ontological entitlement space of {item}
///   contradicts statewise entitlement space of state `{state}`", such as "ontological entitlement space of field `foo`
///   contradicts statewise entitlement space of state `foo.A`".
///
///   note: "a field may inhabit a state only when the statewise entitlement space of the state is satisfied"
/// - affordance: "field `{field}` cannot be written".
/// - hardware affordance: "field `{field}` cannot be volatile".
///
///   note: "a volatile store field with an unsatisfiable hardware affordance space is equivalent to a store field"
///
/// # Panics
///
/// If the provided space, or any of the contradicting spaces, is omitted.
pub(crate) fn unsatisfiable_space(
    model: &Model,
    imposed: ImposedSpace,
    contradicting: &[ImposedSpace],
    dependent: &BTreeSet<FieldId>,
) -> Diagnostic<Warning> {
    let item = imposed.item_descriptor(model);
    let space = imposed
        .written(model)
        .expect("expected an unsatisfiable space to be imposed");

    let (kind, message) = match imposed {
        ImposedSpace::PeripheralOntological(..) | ImposedSpace::FieldOntological(..) => {
            (Structure::UnrealizableItem, format!("{item} cannot exist"))
        }
        ImposedSpace::Statewise(..) => (
            Structure::UninhabitableState,
            format!("{item} cannot be inhabited"),
        ),
        ImposedSpace::Affordance(..) => (
            Structure::UnwritableField,
            format!("{item} cannot be written"),
        ),
        ImposedSpace::HardwareAffordance(..) => (
            Structure::UnusedVolatility,
            format!("{item} cannot be volatile"),
        ),
    };

    let diagnostic = space.patterns.iter().fold(
        Diagnostic::warning(
            kind,
            message,
            Label::new("unsatisfiable entitlement space", space.span),
        ),
        |diagnostic, pattern| {
            diagnostic.supporting_label(Label::new("unsatisfiable pattern", pattern.span))
        },
    );

    let diagnostic = if contradicting.is_empty() {
        diagnostic
    } else {
        let items = contradicting
            .iter()
            .map(|imposed| imposed.item_descriptor(model))
            .collect::<Vec<_>>();
        let contradiction = match items.as_slice() {
            [item] => format!("ontological entitlement space of {item} contradicts"),
            _ => format!(
                "ontological entitlement spaces of {} contradict",
                conjunction(&items)
            ),
        };

        contradicting.iter().zip(&items).fold(
            diagnostic.note(format!(
                "{contradiction} statewise entitlement space of {item}"
            )),
            |diagnostic, (imposed, item)| {
                let space = imposed
                    .written(model)
                    .expect("expected a contradicting space to be imposed");

                diagnostic.supporting_label(Label::new(
                    format!("ontological entitlement space of {item}"),
                    space.span,
                ))
            },
        )
    };

    let diagnostic = if dependent.is_empty() {
        diagnostic
    } else {
        note_dependence(diagnostic, model, imposed, &item, dependent)
    };

    match imposed {
        ImposedSpace::Statewise(..) => diagnostic.note(
            "a field may inhabit a state only when the statewise entitlement space of the state is satisfied",
        ),
        ImposedSpace::HardwareAffordance(..) => diagnostic.note(
            "a volatile store field with an unsatisfiable hardware affordance space is equivalent to a store field",
        ),
        _ => diagnostic,
    }
}

/// "word size must be from {min} to {max} bytes".
///
/// note: "word size `{word size}` does not satisfy `{min} <= word size <= {max}`"
pub(crate) fn invalid_word_size(word_size: &Spanned<Word>) -> Diagnostic<Error> {
    let (min, max) = WordSize::SIZES.into_inner();

    Diagnostic::error(
        Structure::InvalidWordSize,
        format!("word size must be from {min} to {max} bytes"),
        Label::new("invalid word size", word_size.span),
    )
    .note(format!(
        "word size `{}` does not satisfy `{min} <= word size <= {max}`",
        **word_size
    ))
}

/// "{node} address must be word aligned".
///
/// note: "address `{address}` does not satisfy `address % {word size} == 0`"
pub(crate) fn address_unaligned(
    node: Node,
    address: &Spanned<Word>,
    word_size: WordSize,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::AddressUnaligned,
        format!("{node} address must be word aligned"),
        Label::new("unaligned address", address.span),
    )
    .note(format!(
        "address `{}` does not satisfy `address % {word_size} == 0`",
        format_address(WideWord::from(**address), word_size)
    ))
}

/// "{node} address must reside within the address space".
///
/// note: "address `{address}` does not satisfy `address <= {last address}`"
pub(crate) fn address_out_of_range(
    node: Node,
    address: Spanned<WideWord>,
    word_size: WordSize,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::AddressOutOfRange,
        format!("{node} address must reside within the address space"),
        Label::new("out-of-range address", address.span),
    )
    .note(format!(
        "address `{}` does not satisfy `address <= {}`",
        format_address(*address, word_size),
        format_address(WideWord::from(word_size.last_address()), word_size)
    ))
}

/// "peripherals {names} overlap, occupying bytes `{region}`".
///
/// Labels each of the affected registers (those occupying the overlap region) with "register
/// `{peripheral}::{register}` overlaps".
///
/// # Panics
///
/// If no peripherals are provided.
pub(crate) fn peripheral_overlap<'a>(
    peripherals: impl IntoIterator<Item = (&'a Peripheral, impl IntoIterator<Item = &'a Register>)>,
    region: impl Display,
) -> Diagnostic<Error> {
    let peripherals = peripherals
        .into_iter()
        .map(|(peripheral, registers)| (peripheral, registers.into_iter().collect::<Vec<_>>()))
        .collect::<Vec<_>>();

    let diagnostic = overlap(
        Structure::PeripheralOverlap,
        Node::Peripheral,
        peripherals
            .iter()
            .map(|(peripheral, ..)| (&peripheral.name, peripheral.address.span)),
        "bytes",
        region,
    );

    peripherals
        .iter()
        .flat_map(|(peripheral, registers)| {
            registers.iter().map(move |register| (peripheral, register))
        })
        .fold(diagnostic, |diagnostic, (peripheral, register)| {
            diagnostic.supporting_label(Label::new(
                format!(
                    "register `{}::{}` overlaps",
                    *peripheral.name, *register.name
                ),
                register.offset.span,
            ))
        })
}

/// "registers {names} overlap, occupying bytes `{region}`".
///
/// # Panics
///
/// If no registers are provided.
pub(crate) fn register_overlap<'a>(
    registers: impl IntoIterator<Item = &'a Register>,
    region: impl Display,
) -> Diagnostic<Error> {
    overlap(
        Structure::RegisterOverlap,
        Node::Register,
        registers
            .into_iter()
            .map(|register| (&register.name, register.offset.span)),
        "bytes",
        region,
    )
}

/// "fields {names} overlap, occupying bits `{region}`".
///
/// Labels the ontological entitlement space of each field imposing one with "ontological entitlement space of
/// `{field}`".
///
/// When two of the fields can exist simultaneously and both impose ontological entitlements, note: "overlapping fields
/// have non-trivial intersecting ontological entitlement spaces"
///
/// # Panics
///
/// If no fields are provided.
pub(crate) fn field_overlap<'a>(
    fields: impl IntoIterator<Item = &'a Field, IntoIter: Clone>,
    region: impl Display,
    intersecting: bool,
) -> Diagnostic<Error> {
    let fields = fields.into_iter();

    let diagnostic = overlap(
        Structure::FieldOverlap,
        Node::Field,
        fields.clone().map(|field| (&field.name, field.domain.span)),
        "bits",
        region,
    );

    let diagnostic = fields
        .filter_map(|field| Some((field, field.ontological_entitlements.as_ref()?)))
        .fold(diagnostic, |diagnostic, (field, space)| {
            diagnostic.supporting_label(Label::new(
                format!("ontological entitlement space of `{}`", *field.name),
                space.span,
            ))
        });

    if intersecting {
        diagnostic
            .note("overlapping fields have non-trivial intersecting ontological entitlement spaces")
    } else {
        diagnostic
    }
}

/// "field `{name}` with domain `{domain}` exceeds parent register with domain `{register}`".
pub(crate) fn exceeds_domain(field: &Field, register: Domain) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::ExceedsDomain,
        format!(
            "field `{}` with domain `{}` exceeds parent register with domain `{register}`",
            *field.name, *field.domain
        ),
        Label::new("exceeding field domain", field.domain.span),
    )
}

/// "access width `{width}` does not divide the word size `{word size}`".
pub(crate) fn invalid_access_width(
    width: &Spanned<Word>,
    word_size: WordSize,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::InvalidAccessWidth,
        format!(
            "access width `{}` does not divide the word size `{word_size}`",
            **width
        ),
        Label::new("invalid access width", width.span),
    )
}

/// "access `{access}` must be aligned to its width".
///
/// note: "position `{position}` does not satisfy `position % {width} == 0`"
pub(crate) fn unaligned_access(access: &Access, position: &Spanned<Word>) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::UnalignedAccess,
        format!("access `{access}` must be aligned to its width"),
        Label::new("unaligned position", position.span),
    )
    .note(format!(
        "position `{position}` does not satisfy `position % {} == 0`",
        access.width
    ))
}

/// "access `{access}` must reside within the register".
///
/// note: "position `{position}` does not satisfy `position < {word size}`"
pub(crate) fn access_position_out_of_range(
    access: &Access,
    position: &Spanned<Word>,
    word_size: WordSize,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::AccessPositionOutOfRange,
        format!("access `{access}` must reside within the register"),
        Label::new("out-of-range position", position.span),
    )
    .note(format!(
        "position `{position}` does not satisfy `position < {word_size}`"
    ))
}

/// "{node} `{name}` specifies access `{access}` more than once".
///
/// note: "duplicate accesses do not affect the accesses a transaction may make"
pub(crate) fn duplicate_access(
    node: Node,
    name: &Identifier,
    access: &Access,
    first: &Access,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Structure::DuplicateAccess,
        format!("{node} `{name}` specifies access `{access}` more than once"),
        Label::new("duplicate access here", access.span()),
    )
    .supporting_label(Label::new("first access here", first.span()))
    .note("duplicate accesses do not affect the accesses a transaction may make")
}

/// "access `{access}` of {registers} is extraneous", such as "access `4` of registers `foo` and `bar` is extraneous",
/// where the provided accesses are equal, and each is paired with the register specifying it, which the provided
/// peripheral contains.
///
/// note: "{registers} inherits access `{{accesses}}` from peripheral `{peripheral}`"
///
/// # Panics
///
/// If no accesses are provided.
pub(crate) fn extraneous_access(
    accesses: &[(&Register, &Access)],
    peripheral: &Peripheral,
) -> Diagnostic<Warning> {
    let (first @ (.., access), rest) = accesses
        .split_first()
        .expect("expected at least one access");
    let siblings = Siblings::new(
        Node::Register,
        accesses.iter().map(|(register, ..)| &*register.name),
    );
    let occurrence = |(.., access): &(&Register, &Access)| {
        Occurrence::new(Label::new("extraneous access", access.span()))
    };

    let diagnostic = Diagnostic::warning(
        Structure::ExtraneousAccess,
        format!("access `{access}` of {siblings} is extraneous"),
        occurrence(first),
    )
    .note(format!(
        "{siblings} {} access `{{{}}}` from peripheral `{}`",
        siblings.inflect("inherits", "inherit"),
        peripheral.access.iter().format(", "),
        *peripheral.name
    ));

    rest.iter()
        .map(occurrence)
        .fold(diagnostic, Diagnostic::occurrence)
}

/// "access width `{width}` has extraneous positions".
///
/// note: "an access width without a position permits each aligned position"
///
/// # Panics
///
/// If no positions are provided.
pub(crate) fn extraneous_access_positions<'a>(
    width: Word,
    positions: impl IntoIterator<Item = &'a Spanned<Word>>,
) -> Diagnostic<Warning> {
    let mut labels = positions
        .into_iter()
        .map(|position| Label::new("extraneous position", position.span));

    let diagnostic = Diagnostic::warning(
        Structure::ExtraneousAccessPosition,
        format!("access width `{width}` has extraneous positions"),
        labels.next().expect("expected at least one position"),
    )
    .note("an access width without a position permits each aligned position");

    labels.fold(diagnostic, Diagnostic::supporting_label)
}

/// "field `{field}`, occupying bits `{domain}` of register `{register}` with access `{{accesses}}`, cannot be covered
/// by a single access".
///
/// note: "fields can only be read and written in their entirety"
pub(crate) fn inaccessible_field<'a>(
    field: &Field,
    register: &Register,
    accesses: impl Iterator<Item = &'a Access> + Clone,
) -> Diagnostic<Warning> {
    let diagnostic = Diagnostic::warning(
        Structure::InaccessibleField,
        format!(
            "field `{}`, occupying bits `{}` of register `{}` with access `{{{}}}`, cannot be covered by a single \
             access",
            *field.name,
            *field.domain,
            *register.name,
            accesses.clone().format(", ")
        ),
        Label::new("inaccessible field domain", field.domain.span),
    )
    .note("fields can only be read and written in their entirety");

    accesses
        .map(|access| Label::new("permitted access", access.span()))
        .fold(diagnostic, Diagnostic::supporting_label)
}

/// Create a warning of the provided kind, stating that the provided field supports the access named by the provided
/// word, such as "read", but exposes no variants described by the provided adjective, such as "readable".
fn missing_variants(
    kind: Structure,
    access: &str,
    adjective: &str,
    field: &Field,
    schema: &Schema,
) -> Diagnostic<Warning> {
    let diagnostic = Diagnostic::warning(
        kind,
        format!(
            "field `{}` supports {access} access but exposes no {adjective} variants",
            *field.name
        ),
        Label::new(
            format!("schema without {adjective} variants"),
            field
                .schema
                .as_ref()
                .expect("expected a field missing variants to have a schema")
                .span,
        ),
    )
    .supporting_label(Label::new(
        format!("modality of field `{}`", *field.name),
        field.access_modality.span,
    ));

    // note: for an inherent schema, the note would only restate the message
    match &schema.name {
        Some(name) => diagnostic.note(format!(
            "assumed schema `{}` defines no {adjective} variants",
            **name
        )),
        None => diagnostic,
    }
}

/// "field `{field}` with modality `{modality}` cannot impose {quality} entitlements", where the quality names the
/// provided space, such as "affordance".
fn unpermitted_entitlement_space(
    quality: &str,
    space: &Spanned<Space>,
    field: &Field,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Structure::UnpermittedEntitlementSpace,
        format!(
            "field `{}` with modality `{}` cannot impose {quality} entitlements",
            *field.name, *field.access_modality
        ),
        Label::new(
            format!("unpermitted {quality} entitlement space"),
            space.span,
        ),
    )
    .supporting_label(Label::new(
        format!("modality of field `{}`", *field.name),
        field.access_modality.span,
    ))
}

/// Create a diagnostic of the provided kind, labelling where each of the provided occupants was placed. The occupants
/// are siblings of the provided node kind, overlapping in the provided region, which is measured in the provided unit,
/// such as "bits".
fn overlap<'a>(
    kind: Structure,
    node: Node,
    occupants: impl IntoIterator<Item = (&'a Spanned<Identifier>, Span)>,
    unit: &str,
    region: impl Display,
) -> Diagnostic<Error> {
    let occupants = occupants.into_iter().collect::<Vec<_>>();
    let ((first, placement), others) = occupants
        .split_first()
        .expect("expected an overlap to have occupants");

    let diagnostic = Diagnostic::error(
        kind,
        format!(
            "{node}s {} overlap, occupying {unit} `{region}`",
            conjunction(occupants.iter().map(|(name, ..)| format!("`{}`", **name)))
        ),
        Label::new(format!("`{}` placed here", **first), *placement),
    );

    others
        .iter()
        .fold(diagnostic, |diagnostic, (name, placement)| {
            diagnostic.supporting_label(Label::new(format!("`{}` placed here", **name), *placement))
        })
}

/// The [siblings](self#coalescing) a diagnostic names. Displays as the kind of the items and their names, such as
/// "register `foo`", or "registers `foo`, `bar`, and 2 others".
struct Siblings<'a> {
    node: Node,
    names: Vec<&'a Identifier>,
}

impl<'a> Siblings<'a> {
    /// Create siblings of the provided kind with the provided names, including each name once.
    fn new(node: Node, names: impl IntoIterator<Item = &'a Identifier>) -> Self {
        Self {
            node,
            names: names.into_iter().unique().collect(),
        }
    }

    /// The form of a word agreeing with the number of siblings, such as "has" or "have".
    fn inflect(&self, singular: &'static str, plural: &'static str) -> &'static str {
        match self.names.as_slice() {
            [_] => singular,
            _ => plural,
        }
    }
}

impl Display for Siblings<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = conjunction(self.names.iter().map(|name| format!("`{name}`")));

        write!(f, "{}{} {names}", self.node, self.inflect("", "s"))
    }
}

/// Attach notes explaining why the provided subject cannot establish the existence of an item, as the subject requires
/// a state of the provided dependent fields:
/// - for a peripheral, note: "only states of foreign fields can establish the existence of a peripheral"
/// - for a field, note: "only states of other fields can establish the existence of a field"
/// - note: "{subject} requires a state of field {dependent fields}, which can only be inhabited once {item} exists",
///   such as "pattern `bar.B` requires a state of field `bar`, which can only be inhabited once peripheral `foo`
///   exists"
fn note_dependence(
    diagnostic: Diagnostic<Warning>,
    model: &Model,
    imposed: ImposedSpace,
    subject: &str,
    dependent: &BTreeSet<FieldId>,
) -> Diagnostic<Warning> {
    let item = imposed.item_descriptor(model);
    let fields = disjunction(
        dependent
            .iter()
            .map(|&field| format!("`{}`", *model[field].name)),
    );
    let principle = match imposed {
        ImposedSpace::PeripheralOntological(..) => {
            "only states of foreign fields can establish the existence of a peripheral"
        }
        _ => "only states of other fields can establish the existence of a field",
    };

    diagnostic.note(principle).note(format!(
        "{subject} requires a state of field {fields}, which can only be inhabited once {item} exists"
    ))
}

/// In the provided model, retrieve the contradicted statewise entitlement space imposed by the provided state of the
/// provided field.
///
/// # Panics
///
/// If the state doesn't impose statewise entitlements.
fn contradicted_space<'a>(model: &'a Model, field: &'a Field, state: Word) -> &'a Spanned<Space> {
    field
        .identified_variant(state, model)
        .and_then(|variant| field.statewise_entitlements.get(&variant))
        .expect("expected a contradicted statewise entitlement space to be imposed")
}

/// Display the provided address, padded to the word size and grouped into four digits, for use in diagnostic messages,
/// such as "0x0000_0004". An address outside the [address space](crate#address-space) is padded to whole groups, such
/// as "0x0001_0000_0000".
fn format_address(address: WideWord, word_size: WordSize) -> String {
    let digits = format!("{address:x}");
    let word_width = usize::from(word_size.bytes()) * 2; // each character is half a byte

    let width = if digits.len() > word_width {
        digits.len().next_multiple_of(4)
    } else {
        word_width
    };

    format_hex(&format!("{digits:0>width$}"))
}

/// Display the provided value in hex, grouped into four digits, for use in diagnostic messages, such as "0x1_0000".
fn format_value(value: Word) -> String {
    format_hex(&format!("{value:x}"))
}

/// Prefix the provided hex digits with "0x", grouping them into four digits from the right, such as "0x1_0000".
fn format_hex(digits: &str) -> String {
    let groups = digits
        .as_bytes()
        .rchunks(4)
        .rev()
        .map(|group| str::from_utf8(group).expect("expected hex digits to be ascii"))
        .collect::<Vec<_>>();

    format!("0x{}", groups.join("_"))
}

/// In the provided model, display the provided state of the provided field for use in diagnostic messages, naming a
/// state of an enumerated field by variant, such as "A".
fn format_state(model: &Model, field: &Field, state: Word) -> String {
    field.identified_variant(state, model).map_or_else(
        || format_value(state),
        |variant| model[variant].name.to_string(),
    )
}

/// In the provided model, display the provided entitlement implicating the provided field for use in diagnostic
/// messages, naming the states of an enumerated field by variant, such as "foo.{A, B}".
fn format_entitlement(model: &Model, field: &Field, entitlement: &Entitlement) -> String {
    let states = entitlement
        .states()
        .map(|state| format_state(model, field, *state))
        .collect::<Vec<_>>();

    match states.as_slice() {
        [state] => format!("{}.{state}", *field.name),
        _ => format!("{}.{{{}}}", *field.name, states.join(", ")),
    }
}

/// In the provided model, display the provided pattern for use in diagnostic messages, naming the states of enumerated
/// fields by variant, such as "foo.A & bar.{A, B}".
fn format_pattern(model: &Model, pattern: &Pattern) -> String {
    pattern
        .entitlements
        .iter()
        .map(|(&field, entitlement)| format_entitlement(model, &model[field], entitlement))
        .join(" & ")
}

/// Display the provided range of bytes, padded to the word size and grouped into four digits, for use in diagnostic
/// messages, such as "0x0000_0004..0x0000_0008".
pub(crate) fn format_bytes(range: &Range<WideWord>, word_size: WordSize) -> String {
    format!(
        "{}..{}",
        format_address(range.start, word_size),
        format_address(range.end, word_size)
    )
}

/// Display the provided range of bits for use in diagnostic messages, such as "3:2".
pub(crate) fn format_bits(range: &Range<WideWord>) -> String {
    format!("{}:{}", range.end - 1, range.start)
}
