//! Rendering schemas.

use std::collections::BTreeMap;

use model::{Model, schema::SchemaId};
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

use crate::{
    Interface, field, fields, path,
    variant::{self, Enumeration, READ_VARIANT, VARIANT, WRITE_VARIANT},
};

/// The map corresponding assumed schemas to the paths of their modules, relative to the root of the interface.
pub type Paths = BTreeMap<SchemaId, Vec<Ident>>;

/// Determine the path of the module of each schema assumed in the provided model, nested within the deepest module
/// enclosing the fields that assume the schema.
pub fn paths(model: &Model) -> Paths {
    let mut enclosing_modules = BTreeMap::<_, Vec<_>>::new();

    for field in fields(model) {
        let Some(schema) = model[field].schema else {
            continue;
        };
        let path = path(field, model);

        enclosing_modules
            .entry(*schema)
            .and_modify(|module| {
                let common = module
                    .iter()
                    .zip(&path)
                    .take_while(|(name, other)| name == other)
                    .count();

                module.truncate(common);
            })
            .or_insert(path);
    }

    enclosing_modules
        .into_iter()
        .filter_map(|(schema, mut path)| {
            let name = model[schema].name.as_ref()?;
            path.push(format_ident!("{}", name.as_str()));

            Some((schema, path))
        })
        .collect()
}

/// Render the modules of the schemas nested directly within the module with the provided path.
pub fn render(enclosing: &[Ident], interface: &Interface) -> TokenStream {
    interface
        .schema_paths
        .iter()
        .filter(|(.., path)| {
            path.split_last()
                .is_some_and(|(.., module)| module == enclosing)
        })
        .filter_map(|(&schema, ..)| module(schema, interface.model))
        .collect()
}

/// Render the module of the provided schema. If the schema has no name, returns `None`.
///
/// For example, the following is rendered from schema `foo`, whose variants `A` and `B` are exposed by a store field:
///
/// ```ignore
/// pub mod foo {
///     pub enum Variant { A = 0, B = 1 }
///     impl Variant { .. }
///
///     pub unsafe trait State: ::proto_hal::stasis::Conjure { .. }
///     pub struct A;
///     pub struct B;
/// }
/// ```
fn module(schema: SchemaId, model: &Model) -> Option<TokenStream> {
    let name = model[schema].name.as_ref()?;
    let docs = &model[schema].docs;
    let module = format_ident!("{}", name.as_str());
    let variants = Enumerations::new(schema, model).map(|enumerations| enumerations.render(model));
    let states = fields(model)
        .map(|field| &model[field])
        .any(|field| {
            field.access_modality.is_store() && field.schema.is_some_and(|other| *other == schema)
        })
        .then(|| states(schema, &format!("schema `{}`", **name), model));

    Some(quote! {
        #(#[doc = #docs])*
        pub mod #module {
            #variants
            #states
        }
    })
}

/// Render the [states](crate#states) corresponding to the variants of the provided schema, and the trait `State` they
/// implement, where the provided owner describes what the states belong to.
///
/// For example, the following is rendered from a schema defining variant `A`:
///
/// ```ignore
/// pub unsafe trait State: ::proto_hal::stasis::Conjure {
///     const VALUE: Variant;
/// }
///
/// pub struct A;
///
/// unsafe impl State for A {
///     const VALUE: Variant = Variant::A;
/// }
/// ```
pub fn states(schema: SchemaId, owner: &str, model: &Model) -> TokenStream {
    let definition = field::state(owner, VARIANT);
    let states = model
        .agnostic_variants(schema)
        .map(|variant| variant::state(&model[variant]));

    quote! {
        #definition
        #(#states)*
    }
}

/// The [enumerations](crate#variants) of the variants a schema defines.
pub enum Enumerations {
    /// The schema defines only [access-agnostic](model::variant#access-specificity) variants, so the variants read from
    /// a field are the same as those written to it, and are enumerated by `Variant`.
    Agnostic(Enumeration),
    /// The schema defines [access-specific](model::variant#access-specificity) variants, so the variants read from a
    /// field are enumerated by `ReadVariant`, and those written to it by `WriteVariant`.
    Specific {
        /// The enumeration of the readable variants, if the schema defines any.
        read: Option<Enumeration>,
        /// The enumeration of the writable variants, if the schema defines any.
        write: Option<Enumeration>,
    },
}

impl Enumerations {
    /// Create the enumerations of the variants the provided schema defines. If the schema doesn't define any variants,
    /// returns `None`.
    pub fn new(schema: SchemaId, model: &Model) -> Option<Self> {
        let is_agnostic = model
            .variants(schema)
            .all(|variant| model[variant].access.is_none());

        Some(if is_agnostic {
            Self::Agnostic(Enumeration::new(VARIANT, model.variants(schema))?)
        } else {
            Self::Specific {
                read: Enumeration::new(READ_VARIANT, model.readable_variants(schema)),
                write: Enumeration::new(WRITE_VARIANT, model.writable_variants(schema)),
            }
        })
    }

    /// Render the enumerations.
    ///
    /// For example, the following is rendered from a schema defining read variant `A`, write variant `B`, and
    /// access-agnostic variant `C`:
    ///
    /// ```ignore
    /// pub enum ReadVariant { A = 0, C = 1 }
    /// impl ReadVariant { .. }
    ///
    /// pub enum WriteVariant { B = 0, C = 1 }
    /// impl WriteVariant { .. }
    /// ```
    pub fn render(&self, model: &Model) -> TokenStream {
        match self {
            Self::Agnostic(variants) => variants.render(model),
            Self::Specific { read, write } => {
                let enumerations = [read, write]
                    .into_iter()
                    .flatten()
                    .map(|enumeration| enumeration.render(model));

                quote! { #(#enumerations)* }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use itertools::Itertools as _;
    use model::{Model, field::access_modality::Store};

    use crate::{
        path,
        tests::{field, peripheral, register, schema, spanned},
    };

    /// In this model, peripherals, registers, and fields are named `foo` or `bar`, demonstrating that the module of a
    /// schema is nested within the deepest module common to the fields that assume the schema.
    #[test]
    fn paths() {
        for (assuming, expected) in [
            (vec!["foo::foo::foo"], "foo::foo::foo::baz"),
            (vec!["foo::foo::foo", "foo::foo::bar"], "foo::foo::baz"),
            (vec!["foo::foo::foo", "foo::bar::foo"], "foo::baz"),
            (vec!["foo::foo::foo", "bar::foo::foo"], "baz"),
            (
                vec!["foo::foo::foo", "foo::foo::bar", "foo::bar::foo"],
                "foo::baz",
            ),
        ] {
            let mut model = Model::new(spanned(4));
            let mut fields = HashMap::new();
            for name in ["foo", "bar"] {
                let parent = model.add_peripheral(peripheral(name, 0));

                for name in ["foo", "bar"] {
                    let parent = model.add_register(parent, register(name, 0));

                    for (bit, name) in [(0, "foo"), (1, "bar")] {
                        let field = model.add_field(parent, field(name, bit, Store));

                        fields.insert(path(field, &model).iter().join("::"), field);
                    }
                }
            }

            let schema = model.add_schema(schema("baz"));
            for field in &assuming {
                model[fields[*field]].schema = Some(spanned(schema));
            }

            similar_asserts::assert_eq!(
                expected: expected,
                found: super::paths(&model)[&schema].iter().join("::"),
                "expected the module of the schema assumed by {assuming:?} to be nested within the deepest module \
                 common to them",
            );
        }
    }
}
