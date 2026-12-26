//! Diagnostics emitted while [composing](crate#composition) a model.

use std::fmt::Display;

use diagnostic::{Class, Code, Label, closest};
use model::Word;
use source::{Span, Spanned};
use syntax::{
    ast::{Declaration, DeclarationKind, PropertyKind, Value},
    token::Ident,
};

pub use diagnostic::{Diagnostic, Diagnostics, Error};

use crate::device::Field;

/// A composition diagnostic kind.
///
/// *Note: The associated [`Code`] of the diagnostic Kind is derived from the enum discriminant.*
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A language feature that is not supported yet.
    Unsupported = 1,
    /// A declaration without a property the declaration kind requires.
    MissingProperty,
    /// A field without an access modality.
    MissingAccessModality,
    /// A value of an unexpected form, such as an identifier where a literal is expected.
    UnexpectedValue,
    /// A domain with reversed bounds, or exceeding the maximum register width.
    InvalidDomain,
    /// A name given to more than one definition.
    DuplicateDefinition,
    /// A name with no definition in scope.
    Unresolved,
    /// A field reset that conflicts with the reset of the enclosing register.
    ConflictingReset,
    /// A path referring to an item where a state is expected.
    UnexpectedItem,
    /// A field implicated by more than one entitlement of a pattern.
    RepeatedField,
}

impl diagnostic::Kind for Kind {
    const CLASS: Class = Class::Elaboration;

    fn code(self) -> Code {
        Code::new(self as u16)
    }
}

/// "{feature} are not supported yet".
pub fn unsupported(feature: &str, span: Span) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::Unsupported,
        format!("{feature} are not supported yet"),
        Label::new("unsupported syntax here", span),
    )
}

/// "expected property `{property}` on {kind} `{name}`".
pub fn missing_property(declaration: &Declaration, property: PropertyKind) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::MissingProperty,
        format!(
            "expected property `{property}` on {} `{}`",
            *declaration.kind, *declaration.name
        ),
        Label::new(
            "expected property here",
            Span {
                start: declaration.name.span.end,
                ..declaration.name.span
            },
        ),
    )
}

/// "expected access modality on field `{name}`".
pub fn missing_access_modality(field: &Declaration) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::MissingAccessModality,
        format!("expected access modality on field `{}`", *field.name),
        Label::new(
            "expected access modality here",
            Span {
                end: field.kind.span.start,
                ..field.kind.span
            },
        ),
    )
}

/// "expected {expected}, found `{value}`".
pub fn unexpected_value(value: Spanned<impl Display>, expected: &str) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::UnexpectedValue,
        format!("expected {expected}, found `{value}`"),
        Label::new("unexpected value here", value.span),
    )
}

/// "invalid domain `{domain}`".
///
/// note: "domains are written from the most significant bit to the least, within the 64 bits a register may have"
pub fn invalid_domain(domain: Spanned<Value>) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::InvalidDomain,
        format!("invalid domain `{domain}`"),
        Label::new("invalid domain here", domain.span),
    )
    .note(format!(
        "domains are written from the most significant bit to the least, within the {} bits a register may have",
        Word::BITS
    ))
}

/// "{kind} `{name}` is defined more than once".
pub fn duplicate_definition(
    kind: DeclarationKind,
    name: Spanned<Ident>,
    first: Span,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::DuplicateDefinition,
        format!("{kind} `{name}` is defined more than once"),
        Label::new("duplicate definition here", name.span),
    )
    .supporting_label(Label::new("first definition here", first))
}

/// "cannot find schema `{name}`".
///
/// When the name is likely a misspelling of a provided candidate, note: "a similarly named schema `{candidate}`
/// exists".
pub fn unresolved_schema<'src>(
    name: Spanned<Ident>,
    candidates: impl IntoIterator<Item = Ident<'src>>,
) -> Diagnostic<Error> {
    unresolved(
        "schema",
        name,
        "",
        candidates
            .into_iter()
            .map(|candidate| candidate.to_string()),
    )
}

/// "cannot find variant `{name}` in field `{field}`".
///
/// When the name is likely a misspelling of a provided candidate, note: "a similarly named variant `{candidate}`
/// exists".
pub fn unresolved_variant<'src>(
    name: Spanned<Ident>,
    field: &Declaration,
    candidates: impl IntoIterator<Item = Ident<'src>>,
) -> Diagnostic<Error> {
    unresolved(
        "variant",
        name,
        &format!(" in field `{}`", *field.name),
        candidates
            .into_iter()
            .map(|candidate| candidate.to_string()),
    )
}

/// "cannot find {kind} `{name}`{context}".
///
/// When the name is likely a misspelling of a provided candidate, note: "a similarly named {kind} `{candidate}`
/// exists".
pub fn unresolved(
    kind: &str,
    name: Spanned<impl Display>,
    context: &str,
    candidates: impl IntoIterator<Item = impl AsRef<str>>,
) -> Diagnostic<Error> {
    let diagnostic = Diagnostic::error(
        Kind::Unresolved,
        format!("cannot find {kind} `{name}`{context}"),
        Label::new("unresolved name here", name.span),
    );

    match closest(&name.to_string(), candidates) {
        Some(candidate) => diagnostic.note(format!(
            "a similarly named {kind} `{}` exists",
            candidate.as_ref()
        )),
        None => diagnostic,
    }
}

/// "reset `{value}` of field `{field}` conflicts with reset of register `{register}`".
///
/// note: "register `{register}` resets the bits of field `{field}` to `{register value}`"
pub fn conflicting_reset(
    field: &Field,
    value: Spanned<Word>,
    register: Ident,
    register_value: Spanned<Word>,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::ConflictingReset,
        format!(
            "reset `{:#x}` of field `{}` conflicts with reset of register `{register}`",
            *value, *field.name
        ),
        Label::new("field reset here", value.span),
    )
    .supporting_label(Label::new("register reset here", register_value.span))
    .note(format!(
        "register `{register}` resets the bits of field `{}` to `{:#x}`",
        *field.name, *register_value
    ))
}

/// "expected state, found {kind} `{name}`".
///
/// note: "entitlements require a field to inhabit particular states"
pub fn unexpected_item(kind: &str, name: Spanned<impl Display>) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::UnexpectedItem,
        format!("expected state, found {kind} `{name}`"),
        Label::new("unexpected item here", name.span),
    )
    .note("entitlements require a field to inhabit particular states")
}

/// "pattern implicates field `{field}` more than once".
///
/// note: "each entitlement of a pattern implicates a different field"
pub fn repeated_field(
    field: &model::field::Field,
    repeated: Span,
    first: Span,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Kind::RepeatedField,
        format!("pattern implicates field `{}` more than once", *field.name),
        Label::new("duplicate entitlement here", repeated),
    )
    .supporting_label(Label::new("first entitlement here", first))
    .note("each entitlement of a pattern implicates a different field")
}
