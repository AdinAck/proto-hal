//! Rendering registers.

use model::register::{Register, RegisterId};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::{Interface, dynamic, field, schema};

/// Render the module of the provided register.
///
/// For example, the following is rendered from register `foo` containing store field `bar` and read field `baz`:
///
/// ```ignore
/// pub mod foo {
///     pub mod bar { .. }
///     pub mod baz { .. }
///
///     pub struct Dynamic {
///         pub bar: bar::Bar<::proto_hal::stasis::Dynamic>,
///         pub baz: baz::Baz,
///     }
/// }
/// ```
pub fn render(register: RegisterId, interface: &Interface) -> TokenStream {
    let model = interface.model;
    let Register { name, docs, .. } = &model[register];

    let module = format_ident!("{}", name.as_str());
    let schemas = schema::render(
        &[
            format_ident!("{}", model[model.parent(register)].name.as_str()),
            module.clone(),
        ],
        interface,
    );
    let fields = model
        .fields(register)
        .map(|field| field::render(field, interface));
    let dynamic = dynamic(
        model
            .fields(register)
            .map(|field| (model[field].name.as_str(), field::dynamic(&model[field]))),
    );

    quote! {
        #(#[doc = #docs])*
        pub mod #module {
            #schemas

            #(#fields)*

            #dynamic
        }
    }
}
