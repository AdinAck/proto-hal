//! Generating device crates from the description of the device in a MIOML file.
//!
//! A device is made of two crates: a device crate, containing the [interface](rust#interface) of the device, and a
//! codegen crate the device crate depends on, which emits the interface and defines the macros of the device. The
//! codegen crate is a procedural macro crate.
//!
//! The build script of the codegen crate [emits](emit) the model and the interface of the device:
//!
//! ```no_run
//! mioml_rust::emit("../foo.mio");
//! ```
//!
//! The manifest of the codegen crate names the device, so that the build script of the device crate can find the
//! interface:
//!
//! ```toml
//! links = "foo"
//! ```
//!
//! The build script of the device crate makes the interface available to [include](include!):
//!
//! ```no_run
//! mioml_rust::link("foo");
//! ```
//!
//! The codegen crate defines the macros of the device, including the [gates](rust#gates):
//!
//! ```ignore
//! mioml_rust::macros! {}
//! ```
//!
//! The device crate contains the scaffolding of the device, which includes the interface and re-exports the gates:
//!
//! ```ignore
//! codegen::scaffolding! {}
//! ```

#![deny(missing_docs)]

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use diagnostic::{Diagnostic, Severity};
use proc_macro2::TokenStream;
use quote::quote;
use source::Sources;

#[doc(hidden)]
pub use rust;

/// Define the gate macros of the device, and macro `scaffolding`, which includes the [interface](rust#interface) of the
/// device in the device crate and re-exports the gates. The invocation must be within the root of a procedural macro
/// crate.
///
/// The build script of the codegen crate must [emit] the model and the interface of the device, and the build script of
/// the device crate must [link] the interface. The device crate must name its dependency on the codegen crate
/// `codegen`.
///
/// ```ignore
/// macros! {}
/// ```
#[macro_export]
macro_rules! macros {
    () => {
        $crate::rust::gates!(
            || $crate::rust::ValidatedModel::from_bytes(::core::include_bytes!(::core::concat!(
                ::core::env!("OUT_DIR"),
                "/device.model"
            )))
            .expect("expected the build script to have written the model of the device")
        );

        /// Include the interface of the device, and re-export the gates.
        #[proc_macro]
        pub fn scaffolding(_input: ::proc_macro::TokenStream) -> ::proc_macro::TokenStream {
            $crate::scaffolding().into()
        }
    };
}

/// Render the contents of a device crate, for the macro defined by [`macros!`].
#[doc(hidden)]
pub fn scaffolding() -> TokenStream {
    quote! {
        ::core::include!(::core::concat!(::core::env!("OUT_DIR"), "/interface.rs"));

        pub use codegen::{modify, read, write};
    }
}

/// Emit the model and the interface of the device described by the MIOML file at the provided path, which is relative
/// to the root of the crate. The following files are written to the output directory of the build script:
/// - `device.model`, the [bytes](model::ValidatedModel::to_bytes) of the validated model, for the gates of the device
/// - `interface.rs`, the [interface](rust#interface) of the device, for the device crate to [link]
///
/// Diagnostics emitted by [composing](mioml#composition) and validating the model, and by [rendering](rust::render) the
/// interface, are forwarded to Cargo. If any are errors, or the file describes no device, no files are written and the
/// build fails.
///
/// # Panics
///
/// If called outside of a build script, if the provided file cannot be read, if the interface cannot be
/// [rendered](rust::render), or if a file cannot be written.
pub fn emit(path: impl AsRef<Path>) {
    let path = path.as_ref();

    println!("cargo::rerun-if-changed={}", path.display());

    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read `{}`: {error}", path.display()));
    let sources = Sources::default();
    let (source, ..) = sources.add(PathBuf::from(path), text);
    let (model, mut diagnostics) = mioml::compose(source, &sources);
    let model = model.and_then(|model| {
        let (validated, emitted) = model.validate();
        diagnostics.extend(emitted);

        validated
    });
    let rendered = model.and_then(|model| {
        let (interface, emitted) = rust::render(&model);
        diagnostics.extend(emitted);

        Some((model, interface?))
    });

    for diagnostic in &diagnostics {
        forward(diagnostic, &sources);
    }

    match rendered {
        Some((model, interface)) => {
            let interface =
                syn::parse2(interface).expect("expected the interface to parse as a file");
            let path = write("interface.rs", prettyplease::unparse(&interface));

            println!("cargo::metadata=interface={}", path.display());

            write("device.model", model.to_bytes());
        }
        None if !diagnostics.contain_errors() => {
            println!("cargo::error=expected a device in `{}`", path.display());
        }
        None => {}
    }
}

/// Make the [interface](rust#interface) of the provided device, as named by the `links` key in the manifest of its
/// codegen crate, available to the device crate. The interface [emitted](emit) by the build script of the codegen
/// crate is copied to file `interface.rs`, within the output directory of the build script.
///
/// # Panics
///
/// If called outside of a build script, if the crate doesn't depend on the codegen crate of the device, or if the
/// interface cannot be copied.
pub fn link(device: &str) {
    // note: cargo provides the metadata of a build script to the build scripts of dependents in this form
    let variable = format!("DEP_{}_INTERFACE", device.to_uppercase().replace('-', "_"));
    let path = env::var(&variable).unwrap_or_else(|_| {
        panic!("expected a dependency with `links = \"{device}\"` to emit the interface")
    });

    println!("cargo::rerun-if-changed={path}");

    let interface = fs::read(&path).unwrap_or_else(|error| panic!("cannot read `{path}`: {error}"));

    // note: rust-analyzer only loads an included file when the file was generated by the crate including it
    write("interface.rs", interface);
}

/// Forward the provided diagnostic to Cargo, line by line, as Cargo accepts only messages of a single line.
fn forward(diagnostic: &Diagnostic, sources: &Sources) {
    let level = match diagnostic.id.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };

    for line in diagnostic.render(sources).lines() {
        println!("cargo::{level}={line}");
    }
}

/// Write the provided contents to the file with the provided name, within the output directory of the build script,
/// producing the path of the file.
fn write(name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
    let directory = env::var_os("OUT_DIR").expect("expected to be called from a build script");
    let path = Path::new(&directory).join(name);

    fs::write(&path, contents).expect("expected the file to be written to the output directory");

    path
}
