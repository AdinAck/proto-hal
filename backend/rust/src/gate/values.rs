//! The values a gate writes that are only known at run time.

use model::Model;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens as _, quote};

use super::{
    field_identifier,
    interaction::{Interaction, Kind},
    output::Output,
};
use crate::{
    tuple,
    variant::{VARIANT, WRITE_VARIANT},
};

/// The values written by the dynamic interactions of a gate.
///
/// The user provides the values as expressions, which may refer to the values the gate reads by name. The gate thus
/// accepts the values as a closure over its output, called after the reads and before the first write. A gate without
/// output accepts the values themselves.
pub struct Values<'a> {
    /// The interactions, each of which writes one of the values.
    interactions: Vec<&'a Interaction<'a>>,
    /// The output of the gate, if it reads any fields.
    output: Option<&'a Output>,
}

impl<'a> Values<'a> {
    /// Create the values written by the dynamic interactions contained in the provided interactions, which may refer to
    /// the provided output. If no interaction is dynamic, returns `None`.
    pub fn new(interactions: &'a [Interaction<'a>], output: Option<&'a Output>) -> Option<Self> {
        let interactions = interactions
            .iter()
            .filter(|interaction| matches!(interaction.kind, Kind::Dynamic(..)))
            .collect::<Vec<_>>();

        (!interactions.is_empty()).then_some(Self {
            interactions,
            output,
        })
    }

    /// The gate parameter accepting the values, such as `values: impl ::core::ops::FnOnce(u32) -> (u32, u32)`, or
    /// `values: (u32, u32)` if the gate has no output.
    pub fn parameter(&self, model: &Model) -> TokenStream {
        let types = self
            .interactions
            .iter()
            .map(|interaction| interaction.write_ty(model));
        let types = tuple(types);

        match self.output.map(Output::ty) {
            Some(output) => quote! { values: impl ::core::ops::FnOnce(#output) -> #types },
            None => quote! { values: #types },
        }
    }

    /// The gate argument providing the values.
    ///
    /// For example, the following is rendered when a gate reads field `foo` and writes `foo + 1` to a field:
    ///
    /// ```ignore
    /// |output| {
    ///     let foo = output;
    ///
    ///     foo + 1
    /// }
    /// ```
    pub fn argument(&self, model: &Model) -> TokenStream {
        let expressions = self
            .interactions
            .iter()
            .filter_map(|interaction| expression(interaction, model));
        let expressions = tuple(expressions);

        let Some(output) = self.output else {
            return expressions;
        };

        // note: the name of the parameter is hidden from the expressions of the user
        let parameter = Ident::new("output", Span::mixed_site());
        let pattern = output.pattern();

        quote! {
            |#parameter| {
                #[allow(unused_variables)]
                let #pattern = #parameter;

                #expressions
            }
        }
    }

    /// Render the statement binding the values within the gate, such as
    /// `let (foo__bar__baz, foo__bar__bang) = values(output);`.
    pub fn render(&self, model: &Model) -> TokenStream {
        let names = self
            .interactions
            .iter()
            .map(|interaction| field_identifier(interaction.field, model).into_token_stream());
        let names = tuple(names);
        let output = self.output.map(|_| quote! { (output) });

        quote! { let #names = values #output; }
    }
}

/// The expression producing the value written by the provided interaction, with the variants of the field in scope. If
/// the interaction is not dynamic, returns `None`.
fn expression(interaction: &Interaction, model: &Model) -> Option<TokenStream> {
    let Kind::Dynamic(value) = interaction.kind else {
        None?
    };
    let path = &interaction.entry.path;

    Some(match model[interaction.field].schema {
        Some(..) => quote! {
            {
                #[allow(unused_imports)]
                use #path::#WRITE_VARIANT::{self as #VARIANT, *};

                #value
            }
        },
        None => quote! { #value },
    })
}
