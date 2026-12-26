//! Rendering fields.

use heck::ToPascalCase as _;
use model::{
    Model,
    field::{Field, FieldId, access_modality::*},
    schema::SchemaId,
};
use proc_macro2::{Ident, TokenStream};
use quote::{ToTokens, format_ident, quote};

use crate::{
    Interface, path,
    schema::{self, Enumerations, Paths},
    variant::{self, Enumeration, EnumerationName, READ_VARIANT, VARIANT, WRITE_VARIANT},
};

/// Render the module of the provided field.
///
/// For example, the following is rendered from store field `foo` with states `A` and `B`, and affordance entitlements:
///
/// ```ignore
/// pub mod foo {
///     pub struct Foo<S> { .. }
///
///     pub unsafe trait State: ::proto_hal::stasis::Conjure { .. }
///     pub struct A;
///     pub struct B;
///
///     pub enum Variant { A = 0, B = 1 }
///     pub use self::Variant as ReadVariant;
///     pub use self::Variant as WriteVariant;
///
///     pub trait Affordance {}
/// }
/// ```
// TODO: a variant with the name of the field, or named `State`, `Variant`, `Affordance`, `Statewise`, or
//       `HardwareAffordance`, collides with the items rendered in the module
pub fn render(id: FieldId, interface: &Interface) -> TokenStream {
    let model = interface.model;
    let field = &model[id];

    if field.ontological_entitlements.is_some() {
        unimplemented!(
            "rendering the ontological entitlements imposed by field `{}`",
            *field.name
        );
    }

    let module = format_ident!("{}", field.name.as_str());
    let ty = type_name(field);
    let docs = &field.docs;

    let resource = if field.access_modality.is_store() {
        store(&ty)
    } else {
        stateless(&ty)
    };
    let schemas = schema::render(&path(id, model), interface);
    let states = states(field, &interface.schema_paths, model);
    let variants = variants(field, &interface.schema_paths, model);
    let traits = interface.traits[&id]
        .iter()
        .map(|entitlement_trait| entitlement_trait.render(model));

    quote! {
        #(#[doc = #docs])*
        pub mod #module {
            #schemas
            #resource
            #states
            #variants
            #(#traits)*
        }
    }
}

/// The type of the provided field's [resource](crate#resources), dynamic if the field is a store field, such as
/// `Foo<::proto_hal::stasis::Dynamic>`.
pub fn dynamic(field: &Field) -> TokenStream {
    let ty = type_name(field);

    if field.access_modality.is_store() {
        quote! { #ty<::proto_hal::stasis::Dynamic> }
    } else {
        quote! { #ty }
    }
}

/// Render the resource type of a store field, generic over the state the field inhabits.
fn store(ty: &Ident) -> TokenStream {
    quote! {
        pub struct #ty<S> {
            _state: S,
        }

        impl<S: ::proto_hal::stasis::Conjure> ::proto_hal::stasis::Conjure for #ty<S> {
            #[inline]
            unsafe fn conjure() -> Self {
                Self {
                    _state: unsafe { ::proto_hal::stasis::Conjure::conjure() },
                }
            }
        }

        impl<S> #ty<S> {
            /// Make the field dynamic, forgetting the state it inhabits.
            #[inline]
            pub fn into_dynamic(self) -> #ty<::proto_hal::stasis::Dynamic> {
                unsafe { ::proto_hal::stasis::Conjure::conjure() }
            }
        }
    }
}

/// Render the resource type of a field that has no state.
fn stateless(ty: &Ident) -> TokenStream {
    quote! {
        pub struct #ty {
            _sealed: (),
        }

        impl ::proto_hal::stasis::Conjure for #ty {
            #[inline]
            unsafe fn conjure() -> Self {
                Self { _sealed: () }
            }
        }
    }
}

/// Render the [states](crate#states) of the provided field, and the trait `State` they implement, which are re-exported
/// from the schema of the field if the field assumes one. If the field is not a store field, returns `None`.
///
/// For example, the following is rendered from a store field assuming schema `baz`, which defines variants `A` and `B`,
/// where the module of the schema is within that of peripheral `foo`:
///
/// ```ignore
/// pub use super::super::super::foo::baz::{State, A, B};
/// ```
///
/// The following is rendered from a numeric field with a width of 4 bits:
///
/// ```ignore
/// pub unsafe trait State: ::proto_hal::stasis::Conjure {
///     const VALUE: u8;
/// }
///
/// unsafe impl<const V: u8> State for ::proto_hal::stasis::UInt8<V> {
///     const VALUE: u8 = V;
/// }
/// ```
fn states(field: &Field, schema_paths: &Paths, model: &Model) -> Option<TokenStream> {
    if !field.access_modality.is_store() {
        None?
    }

    let owner = format!("field `{}`", *field.name);

    if let Some(schema) = field.schema {
        return Some(match schema_path(*schema, schema_paths) {
            Some(path) => {
                let states = model
                    .agnostic_variants(*schema)
                    .map(|variant| variant::type_name(&model[variant]));

                quote! { pub use #path::{State, #(#states),*}; }
            }
            None => schema::states(*schema, &owner, model),
        });
    }

    let (constructor, ty) = numeric_state(field);
    let definition = state(&owner, &ty);

    Some(quote! {
        #definition

        unsafe impl<const V: #ty> State for ::proto_hal::stasis::#constructor<V> {
            const VALUE: #ty = V;
        }
    })
}

/// Render the definition of trait `State`, where the provided owner describes what the states belong to, and the
/// provided type is that of their values.
pub fn state(owner: &str, value: impl ToTokens) -> TokenStream {
    let docs = format!(
        "The states of {owner}. A field inhabits state `S` if its resource has type parameter `S`, such as `Foo<S>`."
    );
    let message = format!("expected a state of {owner}, found `{{Self}}`");

    quote! {
        #[doc = #docs]
        ///
        /// (*See [generated traits](proto_hal::stasis#generated-traits)*)
        ///
        /// # Safety
        ///
        /// The associated value `VALUE` must accurately reflect the implementing type-state, as this value is used to
        /// emplace the state in hardware.
        #[diagnostic::on_unimplemented(message = #message)]
        pub unsafe trait State: ::proto_hal::stasis::Conjure {
            /// The value corresponding to the state.
            const VALUE: #value;
        }
    }
}

/// Render the enumerations of the [variants](crate#variants) the provided field exposes, which are re-exported from the
/// schema of the field if the field assumes one. If the field is numeric, returns `None`.
///
/// For example, the following is rendered from a store field with an inherent schema defining access-agnostic variants
/// `A` and `B`:
///
/// ```ignore
/// pub enum Variant { A = 0, B = 1 }
/// impl Variant { .. }
///
/// pub use self::Variant as ReadVariant;
/// pub use self::Variant as WriteVariant;
/// ```
///
/// The following is rendered if the field assumes schema `baz` instead, where the module of the schema is within that
/// of peripheral `foo`:
///
/// ```ignore
/// pub use super::super::super::foo::baz::Variant as Variant;
/// pub use super::super::super::foo::baz::Variant as ReadVariant;
/// pub use super::super::super::foo::baz::Variant as WriteVariant;
/// ```
fn variants(field: &Field, schema_paths: &Paths, model: &Model) -> Option<TokenStream> {
    let schema = *field.schema?;
    let enumerations = Enumerations::new(schema, model)?;
    let path = schema_path(schema, schema_paths);
    let variants = path.is_none().then(|| enumerations.render(model));
    let names = variant_names(&enumerations, field)
        .map(|(enumeration, name)| (enumeration.name, name))
        .filter(|(enumeration, name)| path.is_some() || enumeration != name)
        .map(|(enumeration, name)| {
            let path = path.clone().unwrap_or_else(|| quote! { self });

            quote! { pub use #path::#enumeration as #name; }
        });

    Some(quote! {
        #variants
        #(#names)*
    })
}

/// The path to the module of the provided schema, relative to the module of any field, such as
/// `super::super::super::foo::baz`. If the schema is inherent to a field, returns `None`.
fn schema_path(schema: SchemaId, schema_paths: &Paths) -> Option<TokenStream> {
    let path = schema_paths.get(&schema)?;

    Some(quote! { super::super::super::#(#path)::* })
}

/// An iterator visiting the [names](crate#variants) of the provided enumerations within the module of the provided
/// field, each paired with the enumeration it refers to.
fn variant_names<'a>(
    enumerations: &'a Enumerations,
    field: &Field,
) -> impl Iterator<Item = (&'a Enumeration, EnumerationName)> {
    let (common, read, write) = match enumerations {
        Enumerations::Agnostic(variants) => (Some(variants), Some(variants), Some(variants)),
        Enumerations::Specific { read, write } => (None, read.as_ref(), write.as_ref()),
    };

    match *field.access_modality {
        Read => vec![(read, VARIANT), (read, READ_VARIANT)],
        Write => vec![(write, VARIANT), (write, WRITE_VARIANT)],
        ReadWrite | Store | VolatileStore => vec![
            (common, VARIANT),
            (read, READ_VARIANT),
            (write, WRITE_VARIANT),
        ],
    }
    .into_iter()
    .filter_map(|(enumeration, name)| Some((enumeration?, name)))
}

/// The type constructor of the states of the provided numeric field, and the type of the values.
pub fn numeric_state(field: &Field) -> (Ident, Ident) {
    let (state, value) = match field.domain.width() {
        1 => ("Bool", "bool"),
        2..=8 => ("UInt8", "u8"),
        9..=16 => ("UInt16", "u16"),
        17..=32 => ("UInt32", "u32"),
        _ => ("UInt64", "u64"),
    };

    (format_ident!("{state}"), format_ident!("{value}"))
}

/// The name of the provided field's resource type.
pub fn type_name(field: &Field) -> Ident {
    format_ident!("{}", field.name.to_pascal_case())
}

#[cfg(test)]
mod tests {
    use model::{
        Model,
        field::{Field, access_modality::*},
        schema::Schema,
        variant::{AccessQualifier, Variant},
    };
    use proc_macro2::Ident;
    use quote::quote;
    use syn::{Item, ItemMod, ItemUse, UseTree};

    use crate::{
        Interface,
        schema::Enumerations,
        tests::{SPAN, field, identifier, peripheral, register, spanned, variant},
        variant::{READ_VARIANT, VARIANT, WRITE_VARIANT},
    };

    /// In this model, field `foo` exposes read variant `A`, write variant `B`, and access-agnostic variant `C`,
    /// demonstrating that the variants read from and written to a field with modality `read write` are enumerated
    /// separately, each with the access-agnostic variants.
    #[test]
    fn read_write_variants() {
        let mut model = Model::new(spanned(4));
        let schema = model.add_schema(Schema {
            name: None,
            docs: Vec::new(),
            span: SPAN,
        });
        for (name, access) in [
            ("A", Some(AccessQualifier::Read)),
            ("B", Some(AccessQualifier::Write)),
            ("C", None),
        ] {
            model.add_variant(
                schema,
                Variant {
                    access: access.map(spanned),
                    ..variant(name, 0)
                },
            );
        }

        similar_asserts::assert_eq!(
            expected: vec!["Foo", "ReadVariant { A, C }", "WriteVariant { B, C }"],
            found: types(
                Field {
                    schema: Some(spanned(schema)),
                    ..field("foo", 0, ReadWrite)
                },
                &mut model,
            ),
            "expected `A` and `B` to be exposed by separate enumerations, and `C` by both",
        );
    }

    /// In this model, a field exposes variants `A` and `B`, demonstrating that types are rendered from the states of
    /// store fields, and that fields with any other modality only enumerate the variants.
    #[test]
    fn states() {
        let mut model = Model::new(spanned(4));
        let schema = model.add_schema(Schema {
            name: None,
            docs: Vec::new(),
            span: SPAN,
        });
        model.add_variant(schema, variant("A", 0));
        model.add_variant(schema, variant("B", 1));

        for (access_modality, expected) in [
            (Read, vec!["Foo", "Variant { A, B }"]),
            (Write, vec!["Foo", "Variant { A, B }"]),
            (Store, vec!["Foo", "A", "B", "Variant { A, B }"]),
            (VolatileStore, vec!["Foo", "A", "B", "Variant { A, B }"]),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: types(
                    Field {
                        schema: Some(spanned(schema)),
                        ..field("foo", 0, access_modality)
                    },
                    &mut model,
                ),
                "expected the types rendered from field `foo` with modality `{access_modality}` to be its resource, \
                 its states if it is a store field, and the enumeration of its variants",
            );
        }
    }

    /// In this model, schema `foo` defines an access-agnostic variant, schema `bar` defines a read variant, and schema
    /// `bang` defines a read variant and a write variant, demonstrating that the enumerations of a field are named by
    /// the accesses they participate in, and that one is also named `Variant`, unless the variants read from the field
    /// differ from those written to it.
    #[test]
    fn variant_names() {
        let mut model = Model::new(spanned(4));
        let [foo, bar, bang] = [
            ("foo", vec![("A", None)]),
            ("bar", vec![("A", Some(AccessQualifier::Read))]),
            (
                "bang",
                vec![
                    ("A", Some(AccessQualifier::Read)),
                    ("B", Some(AccessQualifier::Write)),
                ],
            ),
        ]
        .map(|(name, variants)| {
            let schema = model.add_schema(Schema {
                name: Some(identifier(name)),
                docs: Vec::new(),
                span: SPAN,
            });
            for (discriminant, (name, access)) in (0..).zip(variants) {
                model.add_variant(
                    schema,
                    Variant {
                        access: access.map(spanned),
                        ..variant(name, discriminant)
                    },
                );
            }

            schema
        });

        for (schema, access_modality, expected) in [
            (
                foo,
                Read,
                vec!["Variant as Variant", "Variant as ReadVariant"],
            ),
            (
                foo,
                Write,
                vec!["Variant as Variant", "Variant as WriteVariant"],
            ),
            (
                foo,
                ReadWrite,
                vec![
                    "Variant as Variant",
                    "Variant as ReadVariant",
                    "Variant as WriteVariant",
                ],
            ),
            (
                foo,
                Store,
                vec![
                    "Variant as Variant",
                    "Variant as ReadVariant",
                    "Variant as WriteVariant",
                ],
            ),
            (
                bar,
                Read,
                vec!["ReadVariant as Variant", "ReadVariant as ReadVariant"],
            ),
            (bar, ReadWrite, vec!["ReadVariant as ReadVariant"]),
            (
                bang,
                ReadWrite,
                vec!["ReadVariant as ReadVariant", "WriteVariant as WriteVariant"],
            ),
        ] {
            let field = field("baz", 0, access_modality);
            let enumerations =
                Enumerations::new(schema, &model).expect("expected the schema to define variants");
            let names = super::variant_names(&enumerations, &field)
                .map(|(enumeration, name)| {
                    let enumeration = enumeration.name;

                    quote! { #enumeration as #name }.to_string()
                })
                .collect::<Vec<_>>();

            similar_asserts::assert_eq!(
                expected: expected,
                found: names,
                "expected the enumerations of a field with modality `{access_modality}` to be named by its accesses, \
                 and `Variant` unless the variants read from the field differ from those written to it",
            );
        }
    }

    /// In this model, a field assumes schema `foo`, demonstrating that the module of the field re-exports what the
    /// field exposes from the module of the schema.
    #[test]
    fn assumed_schema() {
        for (access_modality, expected) in [
            (Read, quote! { #VARIANT, #READ_VARIANT }),
            (
                Store,
                quote! { State, A, #VARIANT, #READ_VARIANT, #WRITE_VARIANT },
            ),
        ] {
            let mut model = Model::new(spanned(4));
            let schema = model.add_schema(Schema {
                name: Some(identifier("foo")),
                docs: Vec::new(),
                span: SPAN,
            });
            model.add_variant(schema, variant("A", 0));

            let items = items(
                Field {
                    schema: Some(spanned(schema)),
                    ..field("bang", 0, access_modality)
                },
                &mut model,
            );

            let names = items
                .iter()
                .filter_map(|item| match item {
                    Item::Use(ItemUse { tree, .. }) => Some(names(tree)),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>();

            similar_asserts::assert_eq!(
                expected: expected.to_string(),
                found: quote! { #(#names),* }.to_string(),
                "expected a field with modality `{access_modality}` to re-export the variants of schema `foo`, and \
                 its states if the field is a store field",
            );
        }
    }

    /// The names the provided tree brings into scope.
    fn names(tree: &UseTree) -> Vec<&Ident> {
        match tree {
            UseTree::Path(path) => names(&path.tree),
            UseTree::Name(name) => vec![&name.ident],
            UseTree::Rename(rename) => vec![&rename.rename],
            UseTree::Group(group) => group.items.iter().flat_map(names).collect(),
            UseTree::Glob(..) => Vec::new(),
        }
    }

    /// Add the provided field to the model, producing the types rendered in the module of the field, each enumeration
    /// followed by its variants.
    fn types(field: Field, model: &mut Model) -> Vec<String> {
        items(field, model)
            .iter()
            .filter_map(|item| match item {
                Item::Struct(item) => Some(item.ident.to_string()),
                Item::Enum(item) => {
                    let variants = item
                        .variants
                        .iter()
                        .map(|variant| variant.ident.to_string())
                        .collect::<Vec<_>>();

                    Some(format!("{} {{ {} }}", item.ident, variants.join(", ")))
                }
                _ => None,
            })
            .collect()
    }

    /// Add the provided field to the model, producing the items rendered in the module of the field.
    fn items(field: Field, model: &mut Model) -> Vec<Item> {
        let bar = model.add_peripheral(peripheral("bar", 0));
        let baz = model.add_register(bar, register("baz", 0));
        let field = model.add_field(baz, field);

        syn::parse2::<ItemMod>(super::render(field, &Interface::new(model)))
            .expect("expected the rendered field to parse as a module")
            .content
            .expect("expected the module to have a body")
            .1
    }
}
