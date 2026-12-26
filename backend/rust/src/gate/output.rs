//! The output of gates.

use indexmap::IndexMap;
use model::Model;
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};

use super::{
    interaction::{Interaction, Kind},
    register_identifier,
};

/// The values a gate reads, rendered as the expression producing them, such as
/// `Output__foo__bar { baz: .., bang: .. }`.
#[derive(Debug)]
pub enum Output {
    /// The value of a field.
    Value {
        /// The name of the field.
        name: Ident,
        /// The type of the value.
        ty: TokenStream,
        /// The expression producing the value.
        value: TokenStream,
    },
    /// A structure containing the output of several items.
    Structure {
        /// The name of the structure.
        name: Ident,
        /// The output of each item, with the name of the item.
        children: Vec<(Ident, Output)>,
    },
}

impl Output {
    /// Create the output containing the value of each field read by the provided interactions, nested by peripheral and
    /// register, without the outermost structures that contain a single item. If the interactions don't read any
    /// fields, returns `None`.
    pub fn new(interactions: &[Interaction], model: &Model) -> Option<Self> {
        let mut peripherals = IndexMap::<_, IndexMap<_, Vec<_>>>::new();

        for interaction in interactions
            .iter()
            .filter(|interaction| matches!(interaction.kind, Kind::Read))
        {
            let register = model.parent(interaction.field);
            let name = format_ident!("{}", model[interaction.field].name.as_str());
            let value = Self::Value {
                name: name.clone(),
                ty: interaction.read_ty(model),
                value: interaction.read_value(model),
            };

            peripherals
                .entry(model.parent(register))
                .or_default()
                .entry(register)
                .or_default()
                .push((name, value));
        }

        let children = peripherals
            .into_iter()
            .map(|(peripheral, registers)| {
                let children = registers
                    .into_iter()
                    .map(|(register, children)| {
                        let structure = Self::Structure {
                            name: format_ident!("Output__{}", register_identifier(register, model)),
                            children,
                        };

                        (
                            format_ident!("{}", model[register].name.as_str()),
                            structure,
                        )
                    })
                    .collect();
                let name = &*model[peripheral].name;
                let structure = Self::Structure {
                    name: format_ident!("Output__{name}"),
                    children,
                };

                (format_ident!("{name}"), structure)
            })
            .collect::<Vec<_>>();

        (!children.is_empty()).then(|| {
            Self::Structure {
                name: format_ident!("Output"),
                children,
            }
            .unnest()
        })
    }

    /// The definitions of the structures within the output.
    ///
    /// For example, the following is rendered when a gate reads field `baz` of register `foo::bar`, and field `bang` of
    /// register `foo::qux`:
    ///
    /// ```ignore
    /// struct Output__foo__bar {
    ///     baz: u32,
    /// }
    ///
    /// struct Output__foo__qux {
    ///     bang: u32,
    /// }
    ///
    /// struct Output__foo {
    ///     bar: Output__foo__bar,
    ///     qux: Output__foo__qux,
    /// }
    /// ```
    pub fn definitions(&self) -> TokenStream {
        let Self::Structure { name, children } = self else {
            return TokenStream::new();
        };

        let (names, types) = children
            .iter()
            .map(|(name, child)| (name, child.ty()))
            .unzip::<_, _, Vec<_>, Vec<_>>();
        let definitions = children.iter().map(|(.., child)| child.definitions());

        quote! {
            #(#definitions)*

            #[allow(dead_code)]
            #[derive(Debug, Clone, Copy)]
            struct #name {
                #(#names: #types,)*
            }
        }
    }

    /// The type of the output, such as `u32`, or `Output__foo__bar`.
    pub fn ty(&self) -> TokenStream {
        match self {
            Self::Value { ty, .. } => ty.clone(),
            Self::Structure { name, .. } => name.into_token_stream(),
        }
    }

    /// The pattern binding the output to the name of the field, or each item within the outermost structure to the name
    /// of the item, such as `baz`, or `Output__foo { bar, qux }`.
    pub fn pattern(&self) -> TokenStream {
        match self {
            Self::Value { name, .. } => name.into_token_stream(),
            Self::Structure { name, children } => {
                let names = children.iter().map(|(name, ..)| name);

                quote! { #name { #(#names),* } }
            }
        }
    }

    /// Replace the output with that of its child, while it contains only one.
    fn unnest(self) -> Self {
        match self {
            Self::Structure { mut children, .. } if children.len() == 1 => {
                children.remove(0).1.unnest()
            }
            output => output,
        }
    }
}

impl ToTokens for Output {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        match self {
            Self::Value { value, .. } => value.to_tokens(tokens),
            Self::Structure { name, children } => {
                let (names, values) = children
                    .iter()
                    .map(|(name, child)| (name, child))
                    .unzip::<_, _, Vec<_>, Vec<_>>();

                tokens.extend(quote! { #name { #(#names: #values,)* } });
            }
        }
    }
}
