//! Rendering peripherals.

use std::slice;

use model::peripheral::{Peripheral, PeripheralId};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::{Interface, dynamic, register, schema};

/// Render the module of the provided peripheral.
///
/// For example, the following is rendered from peripheral `foo` containing registers `bar` and `baz`:
///
/// ```ignore
/// pub mod foo {
///     pub mod bar { .. }
///     pub mod baz { .. }
///
///     pub struct Dynamic {
///         pub bar: bar::Dynamic,
///         pub baz: baz::Dynamic,
///     }
/// }
/// ```
pub fn render(peripheral: PeripheralId, interface: &Interface) -> TokenStream {
    let model = interface.model;
    let Peripheral {
        name,
        ontological_entitlements,
        docs,
        ..
    } = &model[peripheral];

    if ontological_entitlements.is_some() {
        unimplemented!(
            "rendering the entitlements imposed by peripheral `{}`",
            **name
        );
    }

    let module = format_ident!("{}", name.as_str());
    let schemas = schema::render(slice::from_ref(&module), interface);
    let registers = model
        .registers(peripheral)
        .map(|register| register::render(register, interface));
    let dynamic = dynamic(
        model
            .registers(peripheral)
            .map(|register| (model[register].name.as_str(), quote! { Dynamic })),
    );

    quote! {
        #(#[doc = #docs])*
        #[allow(clippy::module_inception)]
        pub mod #module {
            #schemas

            #(#registers)*

            #dynamic
        }
    }
}
