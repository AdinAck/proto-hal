//! The states gates transition fields to.

use heck::ToPascalCase as _;
use model::{
    Model, Word,
    field::{Field, FieldId},
    variant::VariantId,
};
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens as _, format_ident, quote};
use syn::{Expr, ExprLit, Lit, Result};

use super::{diagnostic, field_identifier, input::Path};
use crate::field::numeric_state;

/// The state a field inhabits after a static transition.
#[derive(Debug, PartialEq, Eq)]
pub enum State<'a> {
    /// The state corresponding to a variant of an enumerated field.
    Variant {
        /// The variant.
        variant: VariantId,
        /// The name of the variant, as it was provided.
        name: &'a Ident,
    },
    /// A state of a numeric field, provided as a constant expression.
    Value(&'a Expr),
    /// The state is inferred by the type-system, as it was provided as `_`. The associated generic parameter of the
    /// gate represents the state.
    Inferred(Ident),
}

impl<'a> State<'a> {
    /// Create the state of the provided field denoted by the provided expression.
    pub fn new(id: FieldId, expression: &'a Expr, model: &Model) -> Result<Self> {
        let field = &model[id];

        if let Expr::Infer(..) = expression {
            return Ok(Self::Inferred(format_ident!(
                "Destination__{}",
                field_identifier(id, model)
            )));
        }

        let Some(schema) = field.schema else {
            return Ok(Self::Value(expression));
        };

        let name = match expression {
            Expr::Path(path) => path.path.get_ident(),
            _ => None,
        }
        .ok_or_else(|| diagnostic::unnamed_variant(expression, field))?;

        let variant = model
            .agnostic_variants(*schema)
            .find(|&variant| *name == model[variant].name.to_pascal_case())
            .ok_or_else(|| diagnostic::unresolved_variant(name, field))?;

        Ok(Self::Variant { variant, name })
    }

    /// The value of the state. If the state is inferred, or provided as an expression other than a literal, returns
    /// `None`, as only the type-system can determine the value.
    pub fn value(&self, model: &Model) -> Option<Word> {
        match self {
            Self::Variant { variant, .. } => Some(*model[*variant].discriminant),
            Self::Value(Expr::Lit(ExprLit { lit, .. })) => match lit {
                Lit::Int(value) => value.base10_parse().ok(),
                Lit::Bool(value) => Some(value.value.into()),
                _ => None,
            },
            Self::Value(..) | Self::Inferred(..) => None,
        }
    }

    /// The type of the state, where the provided path is that of the provided field, such as `foo::bar::baz::A`, or
    /// `::proto_hal::stasis::UInt8<{ 42 }>`.
    pub fn ty(&self, path: &Path, field: &Field) -> TokenStream {
        match self {
            Self::Variant { name, .. } => quote! { #path::#name },
            Self::Value(value) => {
                let (state, ..) = numeric_state(field);

                quote! { ::proto_hal::stasis::#state<{ #value }> }
            }
            Self::Inferred(parameter) => parameter.to_token_stream(),
        }
    }
}
