//! The Rust backend, rendering the interface of a device from the [model](Model) of the device.
//!
//! # Interface
//!
//! The *interface* of a device consists of the Rust modules, types, and traits through which software interacts with
//! the device. Each peripheral, register, and field is rendered as a module, nested within the module of its parent.
//!
//! # Resources
//!
//! A *resource* is a zero-sized value granting access to a peripheral, register, or field. The resource of a
//! peripheral or register contains the resources of its children, and the resource of the device contains the resources
//! of all peripherals.
//!
//! The resource of a [store field](model::field#resets) is generic over the state the field inhabits, or `Dynamic` when
//! the field is [dynamic](model::field#dynamic). A resource can be made dynamic at any time, such as before hardware
//! is permitted to write to the field. Fields with any other modality have no state, so their resources are not
//! generic.
//!
//! # Variants
//!
//! The [variants](model::variant) a field exposes are rendered as enumerations, within the module of the field:
//! - `Variant` enumerates the variants of the field, unless the variants read from the field differ from those written
//!   to it, as the name would then be ambiguous.
//! - `ReadVariant` enumerates the variants read from the field, if its
//!   [access modality](model::field::access_modality) permits reads.
//! - `WriteVariant` enumerates the variants written to the field, if its access modality permits writes.
//!
//! The variants read from a field differ from those written to it only if the field has modality
//! [`ReadWrite`](model::field::access_modality::ReadWrite), and its [schema](model::schema) defines
//! [access-specific](model::variant#access-specificity) variants. Otherwise, the names refer to the same enumeration.
//!
//! # States
//!
//! Each [state](model::field#states) of an [enumerated](model::field#numericity) store field is rendered as a type with
//! the name of the corresponding variant, within the module of the field. A resource of type `Foo<A>` indicates that
//! field `foo` statically inhabits state `A`.
//!
//! The states of a store field implement trait `State`, within the module of the field, so that a function can accept
//! any state of the field. The constant `VALUE` is the value of the field, which is a variant if the field is
//! enumerated:
//!
//! ```ignore
//! fn is_a<S: foo::State>(foo: &Foo<S>) -> bool {
//!     match S::VALUE {
//!         foo::Variant::A => true,
//!         foo::Variant::B => false,
//!     }
//! }
//! ```
//!
//! The states of a numeric field are types such as `UInt8<42>`.
//!
//! # Schemas
//!
//! A [schema](model::schema) that fields assume is rendered as a module, containing the variants and states of the
//! schema. The module is nested within the deepest module enclosing the fields that assume the schema, or within the
//! module of the field if only one field assumes it. For example, a schema assumed by fields of two registers is
//! rendered within the module of their peripheral.
//!
//! The module of each field re-exports what the field exposes, so the variants and states of a field are always
//! available within the module of the field, irrespective of the schema location. As the fields share the types, a
//! function can require fields `foo` and `bar` to inhabit the same state of schema `baz`:
//!
//! ```ignore
//! fn bang<S: baz::State>(foo: &Foo<S>, bar: &Bar<S>) { .. }
//! ```
//!
//! # Entitlements
//!
//! The [affordance entitlement space](model::entitlement#affordance) of a field is rendered as trait `Affordance`,
//! within the module of the field. The trait is implemented for the resources of the implicated fields, in the order
//! the fields were added to the model, when the states the fields inhabit satisfy the space. For example, a function
//! that writes to field `foo`, which requires `bar.A`, may accept a resource of type `Bar<S>` where
//! `Bar<S>: foo::Affordance`.
//!
//! The [statewise entitlement spaces](model::entitlement#statewise) of the states of a field are rendered as one trait,
//! `Statewise`, implemented for the resources of the field and the implicated fields, when the resources satisfy the
//! space the inhabited state imposes. When the field is dynamic, the resources must satisfy the spaces of all states,
//! as the value of the field may correspond to any of them.
//!
//! The [hardware affordance entitlement space](model::entitlement#hardware-affordance) of a field is rendered as the
//! trait `HardwareAffordance`, implemented for the resources of the field and the implicated fields when hardware
//! *cannot* invalidate the type-state of the field, namely when:
//! 1. the field is dynamic, as its type-state makes no claim about its value, or
//! 2. the states the implicated fields inhabit rule out that the space is satisfied, so hardware cannot write to the
//!    field
//!
//! For example, when hardware may write to field `foo` while `bar` inhabits `A`, the trait is implemented where `foo`
//! is dynamic, or `bar` inhabits a state other than `A`.
//!
//! *Note: In the interest of feasibility, a [numeric](model::field#numericity) field wider than one bit is not
//! considered by the type-system enforcement of hardware affordance entitlement spaces, as the number of
//! implementations grows quickly. The trait is thus stricter than necessary for such fields.*
//!
//! A trait may have as many implementations as there are combinations of states that satisfy the entitlements, so
//! [rendering](render) warns of traits with many implementations.
//!
//! # Gates
//!
//! A *gate* is a macro through which software accesses fields, performing the MMIO transactions the access requires.
//! [`gates!`] defines the gates of a device, in a procedural macro crate.
//!
//! ## Entries
//!
//! A gate contains *entries*, each describing an interaction with a field:
//! - A *read* produces the value of the field, such as `foo(&mut foo)`. The value of a field with modality
//!   [`Store`](model::field::access_modality::Store) only changes when software writes to the field, so the entry is
//!   `foo(&foo)` instead.
//! - A *write* writes a value to a field that is not a [store field](model::field#resets), such as
//!   `foo(&mut foo) => value`.
//! - A *view* makes the state of a store field known to the gate without accessing the field, such as `foo(&foo)`.
//! - A *transition* changes the state or value a store field inhabits. A *static* transition, such as `foo(foo) => A`,
//!   moves the resource of the field, producing the resource of the field inhabiting state `A`. A *dynamic*
//!   transition, such as `foo(&mut foo) => value`, mutably borrows the resource, and the field remains dynamic.
//!
//! The state of a static transition may be *inferred*, as in `foo(foo) => _`, where the type-system determines the
//! state from how the resource the gate produces is used, or from the [requirements](crate#requirements) of the gate.
//! For example, a function returning a resource of type `Foo<A>` may return `write! { foo(foo) => _ }`.
//!
//! The entries a gate may contain depend on the gate. In particular, [`write`](fn@write) does not read registers, and
//! [`read`] does not write to them.
//!
//! The values of writes and dynamic transitions are expressions, which may refer to the variants of the field by name,
//! such as `foo(&mut foo) => if condition { A } else { B }`.
//!
//! ## Order
//!
//! Reads, writes, and transitions happen in the order of their entries, with registers being the unit of ordering, so
//! the operations on fields within the same register occur simultaneously. Such entries must be contiguous in the gate,
//! meaning that operations on fields of a *different* register cannot be interleaved. Views perform no hardware
//! operations, so the gate is agnostic to their placement.
//!
//! Reads precede writes and transitions, so the values read are available, by name, to the expressions of writes and
//! dynamic transitions.
//!
//! ## Accesses
//!
//! A gate reads a register with the narrowest permitted [access](model::register#access) covering the fields it reads,
//! and writes to the register with the narrowest one covering the fields it writes to and transitions. Fields outside
//! of the bits accessed are thus unaffected. If a gate [preserves](crate#preservation) bits, the read covers the bits
//! written to as well.
//!
//! For example, where register `foo` permits accesses `{1, 2, 4}`, and hosts field `bar` in its first byte and field
//! `baz` in its second:
//! - `bar(&mut bar) => 1` writes to the first byte
//! - `bar(&mut bar) => 1, baz(&mut baz) => 2` writes to the first two bytes
//!
//! If none of the permitted accesses covers the fields, the fields cannot be accessed simultaneously, and must be
//! accessed by more than one gate.
//!
//! ## Requirements
//!
//! A gate requires that the states of the fields it contains satisfy the entitlements its writes and transitions are
//! subject to. Dynamic fields cannot satisfy entitlements.
//!
//! Immediately before a register is written to, the [affordance entitlement space](model::entitlement#affordance) of
//! each field written to or transitioned must be satisfied, where preceding transitions determine the states of the
//! fields they transition. For example, when writing to field `foo` requires `bar.A`:
//! - `foo(foo) => B, bar(&bar)` requires that `bar` is passed in state `A`
//! - `bar(bar) => A, foo(foo) => B` accepts `bar` in any state, if `foo` and `bar` reside in different registers
//!
//! Immediately after a register is written to, the [statewise entitlement spaces](model::entitlement#statewise) of the
//! following fields must be satisfied:
//! 1. each transitioned field, and
//! 2. each field with statewise entitlements that a transition may leave unsatisfied
//!
//! The gate must therefore contain the fields described by (2). For example, when `foo.A` requires `bar.{A, B}`:
//! - `bar(bar) => C, foo(&foo)` requires that `foo` is passed in a state other than `A`
//! - `bar(bar) => B` doesn't need to contain `foo`, as `bar.B` satisfies the entitlement
//!
//! Immediately after a register is written to, hardware must also be unable to write to the following fields, unless
//! they are dynamic:
//! 1. each statically transitioned field with modality
//!    [`VolatileStore`](model::field::access_modality::VolatileStore), and
//! 2. each field with a [hardware affordance entitlement space](model::entitlement#hardware-affordance) that a
//!    transition may satisfy
//!
//! The gate must therefore contain the fields described by (2). For example, when hardware may write to `foo` while
//! `bar` inhabits `A`:
//! - `foo(foo) => B, bar(&bar)` requires that `bar` is passed in a state other than `A`
//! - `bar(bar) => A, foo(&foo)` requires that `foo` is dynamic
//! - `bar(bar) => B` doesn't need to contain `foo`, as `bar.B` does not permit hardware to write to `foo`
//!
//! A dynamic transition may satisfy an entitlement implicating the field, or leave it unsatisfied, as may a transition
//! that permits hardware to write to the field. So may a transition to an inferred state, as the gate determines which
//! fields it must contain before the type-system infers the state.
//!
//! ## Preservation
//!
//! A write overwrites all of the bits it accesses, including the fields the gate does not write to or transition. The
//! [`modify`] gate *preserves* bits of the register, writing back the bits read from the register at the start of the
//! gate. If hardware were to change the bits in the meantime, the bits written back would be outdated, so only the
//! following are preserved:
//! 1. the fields with modality [`Store`](model::field::access_modality::Store) that the gate does not transition, and
//! 2. the bits left unoccupied by any field, if the write accesses a store field
//!
//! *Note: The bits left unoccupied by any field are not preserved where the write accesses no store fields, as reading
//! such bits may have side effects.*
//!
//! A field with modality [`VolatileStore`](model::field::access_modality::VolatileStore) is not preserved, so the gate
//! must have a value to write to the field. (*See [unmodifiable registers](model::register#unmodifiable-registers)*)
//!
//! An interrupt handler may write to the preserved fields, so a gate that preserves bits performs its operations within
//! a critical section.
//!
//! The state of a static field is already known, so a gate can also write the value of the state without reading the
//! register, if the gate views the field.

#![deny(missing_docs)]

mod diagnostic;
mod entitlement;
mod field;
mod gate;
mod peripheral;
mod register;
mod schema;
mod validation;
mod variant;

pub use gate::{modify, read, write};
pub use model::ValidatedModel;

use std::collections::BTreeMap;

use ::diagnostic::Diagnostics;
use model::{Model, Word, field::FieldId};
use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

use crate::{entitlement::Trait, schema::Paths};

/// Render the [interface](self#interface) of the provided model, producing the interface and the diagnostics to be
/// emitted. If an error is emitted, the interface is `None`.
///
/// For example, the following is rendered from a model containing peripherals `foo` and `bar`:
///
/// ```ignore
/// pub mod foo { .. }
/// pub mod bar { .. }
///
/// pub struct Dynamic {
///     pub foo: foo::Dynamic,
///     pub bar: bar::Dynamic,
/// }
///
/// pub unsafe fn acquire() -> Dynamic { .. }
/// ```
///
/// # Panics
///
/// If the name of an item is not a valid Rust identifier, or if the model has either of the following, as rendering
/// them is not yet implemented:
/// - an item imposing [ontological](model::entitlement#ontological) entitlements
/// - an entitlement space with several patterns, where each implicated field is numeric, and is not implicated by each
///   of the patterns
/// - a [word size](model#word-size) other than 1, 2, 4, or 8 bytes
pub fn render(model: &ValidatedModel) -> (Option<TokenStream>, Diagnostics) {
    let interface = Interface::new(model);
    let diagnostics = interface.validate();
    let rendered = (!diagnostics.contain_errors()).then(|| interface.render());

    (rendered, diagnostics)
}

/// What the [interface](self#interface) of a device is validated and rendered from.
struct Interface<'a> {
    /// The model of the device.
    model: &'a Model,
    /// The [paths](schema::paths) of the modules of schemas.
    schema_paths: Paths,
    /// The map corresponding fields to the [traits](self#entitlements) rendered from their entitlements.
    traits: BTreeMap<FieldId, Vec<Trait>>,
}

impl<'a> Interface<'a> {
    /// Derive the interface of the provided model.
    ///
    /// # Panics
    ///
    /// If an entitlement space cannot be [rendered](render).
    fn new(model: &'a Model) -> Self {
        Self {
            model,
            schema_paths: schema::paths(model),
            traits: fields(model)
                .map(|field| (field, entitlement::traits(field, model)))
                .collect(),
        }
    }

    /// Render the interface.
    ///
    /// # Panics
    ///
    /// If the interface cannot be [rendered](render).
    fn render(&self) -> TokenStream {
        let model = self.model;
        let schemas = schema::render(&[], self);
        let peripherals = model
            .peripherals()
            .map(|peripheral| peripheral::render(peripheral, self));
        let dynamic = dynamic(
            model
                .peripherals()
                .map(|peripheral| (model[peripheral].name.as_str(), quote! { Dynamic })),
        );

        quote! {
            #schemas

            #(#peripherals)*

            #dynamic

            /// Acquire the resource of the device, with all store fields dynamic.
            ///
            /// # Safety
            ///
            /// At most one resource of the device may exist at a time. Otherwise, the resource of a field
            /// may claim a state the field no longer inhabits.
            #[inline]
            pub unsafe fn acquire() -> Dynamic {
                unsafe { ::proto_hal::stasis::Conjure::conjure() }
            }
        }
    }
}

/// Render the [resource](self#resources) containing the resources of the provided children, with all store fields
/// dynamic. Each child is provided as its name and the type of its resource, relative to its module.
///
/// For example, the following is rendered from a register containing store field `foo` and read field `bar`:
///
/// ```ignore
/// pub struct Dynamic {
///     pub foo: foo::Foo<::proto_hal::stasis::Dynamic>,
///     pub bar: bar::Bar,
/// }
///
/// impl ::proto_hal::stasis::Conjure for Dynamic { .. }
/// ```
fn dynamic<'a>(children: impl IntoIterator<Item = (&'a str, TokenStream)>) -> TokenStream {
    let (names, types) = children
        .into_iter()
        .map(|(name, ty)| (format_ident!("{name}"), ty))
        .unzip::<_, _, Vec<_>, Vec<_>>();

    quote! {
        pub struct Dynamic {
            #(pub #names: #names::#types,)*
        }

        impl ::proto_hal::stasis::Conjure for Dynamic {
            #[inline]
            unsafe fn conjure() -> Self {
                Self {
                    #(#names: unsafe { ::proto_hal::stasis::Conjure::conjure() },)*
                }
            }
        }
    }
}

/// The integer type of the size of a word.
///
/// # Panics
///
/// If no integer type has the size of a word, as such word sizes are not yet implemented.
fn word(model: &Model) -> Ident {
    integer(**model.word_size())
}

/// The integer type of the provided size, in bytes.
///
/// # Panics
///
/// If no such type exists.
fn integer(size: Word) -> Ident {
    match size {
        1 | 2 | 4 | 8 => format_ident!("u{}", 8 * size),
        _ => unimplemented!("integers of {size} bytes"),
    }
}

/// An iterator visiting all fields of the provided model.
fn fields(model: &Model) -> impl Iterator<Item = FieldId> {
    model
        .peripherals()
        .flat_map(|peripheral| model.registers(peripheral))
        .flat_map(|register| model.fields(register))
}

/// The path of the module of the provided field, relative to the root of the interface.
fn path(field: FieldId, model: &Model) -> Vec<Ident> {
    let register = model.parent(field);
    let peripheral = model.parent(register);

    [
        &model[peripheral].name,
        &model[register].name,
        &model[field].name,
    ]
    .into_iter()
    .map(|name| format_ident!("{}", name.as_str()))
    .collect()
}

/// Render a tuple of the provided items, or the item alone if there is only one.
fn tuple(items: impl IntoIterator<Item = TokenStream>) -> TokenStream {
    let items = items.into_iter().collect::<Vec<_>>();

    match items.as_slice() {
        [item] => item.clone(),
        items => quote! { (#(#items),*) },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use indexmap::IndexMap;
    use model::{
        Identifier, Model, Word,
        entitlement::{Entitlement, Pattern, Space},
        field::{
            Domain, Field, FieldId,
            access_modality::{AccessModality, Read, Store},
        },
        peripheral::Peripheral,
        register::Register,
        schema::Schema,
        variant::Variant,
    };
    use quote::ToTokens as _;
    use source::{Span, Spanned};
    use syn::{File, Item, ItemMod, ItemStruct};

    use super::Interface;

    pub(super) const SPAN: Span = Span {
        source: 0,
        start: 0,
        end: 0,
    };

    /// In this model, register `bar` of peripheral `foo` hosts store field `baz` and read field `qux`, demonstrating
    /// that the types of the interface are nested as the items are in the model, and that only the resource of a store
    /// field is generic over a state.
    #[test]
    fn interface() {
        let mut model = Model::new(spanned(4));
        let foo = model.add_peripheral(peripheral("foo", 0x4000_0000));
        let bar = model.add_register(foo, register("bar", 0x0));
        model.add_field(bar, field("baz", 0, Store));
        model.add_field(bar, field("qux", 1, Read));

        let interface = syn::parse2::<File>(Interface::new(&model).render())
            .expect("expected the interface to parse as a file");

        similar_asserts::assert_eq!(
            expected: vec![
                "foo::bar::baz::Baz<S>",
                "foo::bar::qux::Qux",
                "foo::bar::Dynamic",
                "foo::Dynamic",
                "Dynamic",
            ],
            found: structures("", &interface.items),
            "expected each item to be rendered as a module containing its resource, where only the resource of store \
             field `baz` is generic over a state",
        );
    }

    /// Find the structures within the provided items of the module with the provided path, producing the path and
    /// generic parameters of each.
    fn structures(module: &str, items: &[Item]) -> Vec<String> {
        items
            .iter()
            .flat_map(|item| match item {
                Item::Mod(ItemMod {
                    ident,
                    content: Some((.., items)),
                    ..
                }) => structures(&format!("{module}{ident}::"), items),
                Item::Struct(ItemStruct {
                    ident, generics, ..
                }) => {
                    let generics = generics.to_token_stream().to_string().replace(' ', "");

                    vec![format!("{module}{ident}{generics}")]
                }
                _ => Vec::new(),
            })
            .collect()
    }

    pub(super) fn peripheral(name: &str, address: Word) -> Peripheral {
        Peripheral {
            name: identifier(name),
            address: spanned(address),
            access: Vec::new(),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    pub(super) fn register(name: &str, offset: Word) -> Register {
        Register {
            name: identifier(name),
            offset: spanned(offset),
            access: Vec::new(),
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    /// Create a schema with the provided name.
    pub(super) fn schema(name: &str) -> Schema {
        Schema {
            name: Some(identifier(name)),
            docs: Vec::new(),
            span: SPAN,
        }
    }

    /// Create an access-agnostic variant with the provided discriminant.
    pub(super) fn variant(name: &str, discriminant: Word) -> Variant {
        Variant {
            name: identifier(name),
            discriminant: spanned(discriminant),
            inert: None,
            access: None,
            docs: Vec::new(),
            span: SPAN,
        }
    }

    /// Create a numeric field of width `1` at the provided bit.
    pub(super) fn field(name: &str, bit: u8, access_modality: AccessModality) -> Field {
        Field {
            name: identifier(name),
            domain: spanned(
                Domain::new(bit, bit).expect("expected `bit:bit` to be a valid domain"),
            ),
            access_modality: spanned(access_modality),
            schema: None,
            reset: None,
            ontological_entitlements: None,
            affordance_entitlements: None,
            hardware_affordance_entitlements: None,
            statewise_entitlements: BTreeMap::new(),
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    /// Create a space containing the provided patterns, each provided as its implicated fields and their entitled
    /// states.
    pub(super) fn space(patterns: impl IntoIterator<Item = Vec<(FieldId, Vec<Word>)>>) -> Space {
        Space {
            patterns: patterns
                .into_iter()
                .map(|pattern| {
                    let entitlements = pattern
                        .into_iter()
                        .map(|(field, states)| {
                            let entitlement = Entitlement::new(states.into_iter().map(spanned))
                                .expect("expected the entitlement to entitle a state");

                            (field, spanned(entitlement))
                        })
                        .collect::<IndexMap<_, _>>();

                    spanned(Pattern { entitlements })
                })
                .collect(),
        }
    }

    pub(super) fn spanned<T>(inner: T) -> Spanned<T> {
        Spanned { inner, span: SPAN }
    }

    pub(super) fn identifier(name: &str) -> Spanned<Identifier> {
        spanned(name.parse().expect("expected the name to be an identifier"))
    }
}
