//! The diagnostics emitted while validating the [interface](crate#interface) of a device.

use ::diagnostic::{Class, Code, Diagnostic, Error, Kind, Label, Warning};
use itertools::Itertools as _;
use model::{Identifier, Node, field::Field};
use proc_macro2::Ident;
use source::Spanned;

use crate::validation::Item;

/// A diagnostic kind of rendering an interface.
///
/// *Note: The associated [`Code`] of the diagnostic kind is derived from the enum discriminant.*
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rendering {
    /// Entitlements rendered as a [trait](crate#entitlements) with many implementations.
    ManyImplementations = 1,
    /// A schema with the same [module](crate#schemas) as another item.
    ConflictingModules,
    /// An item whose generated identifier within a [gate](crate#gates) conflicts with that of another item.
    ConflictingIdentifiers,
}

impl Kind for Rendering {
    const CLASS: Class = Class::Codegen;

    fn code(self) -> Code {
        Code::new(self as u16)
    }
}

/// "{kind} entitlements of field `{field}` entail `{implementations}` implementations". note: "the entitlements of each
/// kind should entail at most `{limit}` implementations, as each is part of the interface".
pub fn many_implementations(
    kind: &str,
    field: &Field,
    implementations: usize,
    limit: usize,
) -> Diagnostic<Warning> {
    Diagnostic::warning(
        Rendering::ManyImplementations,
        format!(
            "{kind} entitlements of field `{}` entail `{implementations}` implementations",
            *field.name
        ),
        Label::new("imposing field here", field.name.span),
    )
    .note(format!(
        "the entitlements of each kind should entail at most `{limit}` implementations, as each is part of the \
         interface"
    ))
}

/// "schema `{schema}` and {node} `{other}` result in conflicting module name `{path}`". note: "a schema is
/// rendered as a module within the deepest module enclosing the fields that assume the schema".
pub fn conflicting_modules(
    schema: &Spanned<Identifier>,
    node: Node,
    other: &Spanned<Identifier>,
    path: &str,
) -> Diagnostic<Error> {
    Diagnostic::error(
        Rendering::ConflictingModules,
        format!(
            "schema `{}` and {node} `{}` result in conflicting module name `{path}`",
            **schema, **other
        ),
        Label::new("schema definition here", schema.span),
    )
    .supporting_label(Label::new(format!("{node} definition here"), other.span))
    .note(
        "a schema is rendered as a module within the deepest module enclosing the fields that assume the schema",
    )
}

/// "{node} `{item}` and {node} `{other}` result in conflicting identifier `{identifier}`". note: "within a gate, the
/// identifier of an item is composed of the names within its path, separated by two underscores".
pub fn conflicting_identifiers(item: &Item, other: &Item, identifier: &Ident) -> Diagnostic<Error> {
    Diagnostic::error(
        Rendering::ConflictingIdentifiers,
        format!(
            "{} `{}` and {} `{}` result in conflicting identifier `{identifier}`",
            item.node,
            item.path.iter().format("."),
            other.node,
            other.path.iter().format("."),
        ),
        Label::new(format!("{} definition here", item.node), item.name.span),
    )
    .supporting_label(Label::new(
        format!("{} definition here", other.node),
        other.name.span,
    ))
    .note(
        "within a gate, the identifier of an item is composed of the names within its path, separated by two \
         underscores",
    )
}
