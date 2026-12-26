//! Rendering variants.

use heck::{ToPascalCase as _, ToSnakeCase as _};
use model::{
    Model,
    variant::{Variant, VariantId},
};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::{ToTokens, format_ident, quote};

use crate::word;

/// An enumeration of variants a schema defines.
pub struct Enumeration {
    /// The name of the enumeration.
    pub name: EnumerationName,
    /// The variants, of which there is at least one.
    variants: Vec<VariantId>,
}

impl Enumeration {
    /// Create an enumeration of the provided variants with the provided name. If no variants are provided, returns
    /// `None`.
    pub fn new(
        name: EnumerationName,
        variants: impl IntoIterator<Item = VariantId>,
    ) -> Option<Self> {
        let variants = variants.into_iter().collect::<Vec<_>>();

        (!variants.is_empty()).then_some(Self { name, variants })
    }

    /// Render the enumeration.
    ///
    /// For example, the following is rendered from variants `A` and `B`:
    ///
    /// ```ignore
    /// #[repr(u32)]
    /// pub enum Variant {
    ///     A = 0,
    ///     B = 1,
    /// }
    ///
    /// impl Variant {
    ///     pub unsafe fn from_bits(bits: u32) -> Self {
    ///         match bits {
    ///             0 => Self::A,
    ///             1 => Self::B,
    ///             _ => unsafe { ::core::hint::unreachable_unchecked() },
    ///         }
    ///     }
    ///
    ///     pub fn is_a(&self) -> bool { .. }
    ///     pub fn is_b(&self) -> bool { .. }
    /// }
    /// ```
    pub fn render(&self, model: &Model) -> TokenStream {
        let variants = self
            .variants
            .iter()
            .map(|&variant| &model[variant])
            .collect::<Vec<_>>();
        let enumeration = self.name;
        let bits = word(model);
        let types = variants
            .iter()
            .map(|variant| type_name(variant))
            .collect::<Vec<_>>();
        let discriminants = variants
            .iter()
            .map(|variant| Literal::u64_unsuffixed(*variant.discriminant))
            .collect::<Vec<_>>();
        let predicates = variants
            .iter()
            .map(|variant| format_ident!("is_{}", variant.name.to_snake_case()));
        let docs = variants.iter().map(|variant| {
            let docs = &variant.docs;

            quote! { #(#[doc = #docs])* }
        });

        quote! {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            #[repr(#bits)]
            pub enum #enumeration {
                #(#docs #types = #discriminants,)*
            }

            impl #enumeration {
                /// Create a variant from its discriminant.
                ///
                /// # Safety
                ///
                /// The provided bits must be the discriminant of a variant. Otherwise, the behavior is undefined.
                #[inline]
                pub unsafe fn from_bits(bits: #bits) -> Self {
                    match bits {
                        #(#discriminants => Self::#types,)*
                        _ => unsafe { ::core::hint::unreachable_unchecked() },
                    }
                }

                #(
                    #[inline]
                    pub fn #predicates(&self) -> bool {
                        matches!(self, Self::#types)
                    }
                )*
            }
        }
    }
}

/// The name of an [enumeration](crate#variants) of variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumerationName(&'static str);

impl ToTokens for EnumerationName {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        format_ident!("{}", self.0).to_tokens(tokens);
    }
}

/// The name of the enumeration of the variants of a field, unless the variants read from the field differ from those
/// written to it.
pub const VARIANT: EnumerationName = EnumerationName("Variant");

/// The name of the enumeration of the variants read from a field.
pub const READ_VARIANT: EnumerationName = EnumerationName("ReadVariant");

/// The name of the enumeration of the variants written to a field.
pub const WRITE_VARIANT: EnumerationName = EnumerationName("WriteVariant");

/// Render the type of the [state](crate#states) corresponding to the provided variant, within the module of the field
/// hosting the state.
pub fn state(variant: &Variant) -> TokenStream {
    let ty = type_name(variant);
    let docs = &variant.docs;

    quote! {
        #(#[doc = #docs])*
        pub struct #ty;

        impl ::proto_hal::stasis::Conjure for #ty {
            #[inline]
            unsafe fn conjure() -> Self {
                Self
            }
        }

        unsafe impl State for #ty {
            const VALUE: #VARIANT = #VARIANT::#ty;
        }
    }
}

/// The name of the provided variant within an enumeration, and of the type of the corresponding state.
pub fn type_name(variant: &Variant) -> Ident {
    format_ident!("{}", variant.name.to_pascal_case())
}

#[cfg(test)]
mod tests {
    use model::{Model, schema::Schema};
    use quote::ToTokens as _;
    use syn::{File, ImplItem, Item};

    use super::{Enumeration, VARIANT};
    use crate::tests::{SPAN, spanned, variant};

    /// In this model, a schema defines variants `Foo` and `FooBar`, demonstrating that the variants are enumerated by
    /// discriminant, and that the names of the predicates are in snake case.
    #[test]
    fn enumeration() {
        let mut model = Model::new(spanned(4));
        let schema = model.add_schema(Schema {
            name: None,
            docs: Vec::new(),
            span: SPAN,
        });
        model.add_variant(schema, variant("Foo", 0));
        model.add_variant(schema, variant("FooBar", 2));

        let rendered = Enumeration::new(VARIANT, model.variants(schema))
            .expect("expected an enumeration of `Foo` and `FooBar`")
            .render(&model);
        let file =
            syn::parse2::<File>(rendered).expect("expected the enumeration to parse as a file");
        let [Item::Enum(enumeration), Item::Impl(implementation)] = file.items.as_slice() else {
            panic!("expected an enumeration, followed by its implementation");
        };

        similar_asserts::assert_eq!(
            expected: vec!["Foo = 0", "FooBar = 2"],
            found: enumeration
                .variants
                .iter()
                .map(|variant| variant.to_token_stream().to_string())
                .collect::<Vec<_>>(),
            "expected the enumeration to contain `Foo` and `FooBar`, each with its discriminant",
        );
        similar_asserts::assert_eq!(
            expected: vec!["from_bits", "is_foo", "is_foo_bar"],
            found: implementation
                .items
                .iter()
                .filter_map(|item| match item {
                    ImplItem::Fn(function) => Some(function.sig.ident.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            "expected the enumeration to have a predicate for each of `Foo` and `FooBar`",
        );
        similar_asserts::assert_eq!(
            expected: None,
            found: Enumeration::new(VARIANT, []).map(|enumeration| enumeration.name),
            "expected no enumeration to be created from no variants",
        );
    }
}
