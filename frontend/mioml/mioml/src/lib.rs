//! The frontend of the MIOML language, composing the [model] of a device from its description in source text.
//!
//! # Composition
//!
//! A model is *composed* in stages, each proceeding only if the stages before it emitted no errors:
//! 1. The source text is [parsed](syntax::parse).
//! 1. The device is [elaborated](self#elaboration).
//! 1. A model is constructed from the elaborated device, resolving the paths of its entitlements.
//!
//! A composed model is yet to be [validated](Model::validate).
//!
//! # Elaboration
//!
//! A device can be described with structures that stand for many items at once, namely arrays, iteration, and
//! templates, whereas a model contains each item individually. *Elaboration* evaluates these structures, rendering the
//! description to a flat device, which contains each item individually, with all of its properties.
//!
//! A definition outside the device, such as a schema or a template, is part of the flat device only where the device
//! uses the definition.
//!
//! *Note: Arrays, iteration, and templates are not supported yet.*

#![deny(missing_docs)]

pub mod diagnostic;

mod composition;
mod device;
mod elaboration;
mod resolution;

use model::Model;
use source::{SourceId, Sources};

use crate::{composition::compose_device, diagnostic::Diagnostics, elaboration::elaborate};

/// [Compose](self#composition) the model of the device the provided source describes, producing the diagnostics emitted
/// by each stage. If an error is emitted, or the source does not contain a device, the model is `None`.
pub fn compose(source: SourceId, sources: &Sources) -> (Option<Model>, Diagnostics) {
    let mut diagnostics = Diagnostics::default();
    let model = compose_stages(source, sources, &mut diagnostics);

    (model, diagnostics)
}

/// Perform each [stage](self#composition), adding the diagnostics it emits to the provided diagnostics. If a stage
/// emits an error, or the source does not contain a device, returns `None`.
fn compose_stages(
    source: SourceId,
    sources: &Sources,
    diagnostics: &mut Diagnostics,
) -> Option<Model> {
    let file = try_stage(syntax::parse(&sources[source].text, source), diagnostics)?;
    let device = try_stage(elaborate(&file), diagnostics)??;

    try_stage(compose_device(device), diagnostics)
}

/// Produce what a stage produced, adding the diagnostics it emitted to the provided diagnostics. If any of them is an
/// error, returns `None`.
fn try_stage<T>((product, emitted): (T, Diagnostics), diagnostics: &mut Diagnostics) -> Option<T> {
    let failed = emitted.contain_errors();

    diagnostics.extend(emitted);

    (!failed).then_some(product)
}

#[cfg(test)]
mod tests {
    use source::Sources;

    use crate::compose;

    /// In this source, the device is valid, demonstrating that each of its items is added to the composed model.
    #[test]
    fn items() {
        let sources = Sources::default();
        let (source, ..) = sources.add(
            "foo.mio".into(),
            include_str!("../tests/items.mio").to_string(),
        );
        let (model, ..) = compose(source, &sources);
        let model = model.expect("expected a model to be composed");

        similar_asserts::assert_eq!(
            expected: vec!["bar".to_string()],
            found: model
                .peripherals()
                .map(|peripheral| model[peripheral].name.to_string())
                .collect::<Vec<_>>(),
            "expected the model to contain peripheral `bar`",
        );
        similar_asserts::assert_eq!(
            expected: vec!["bang".to_string(), "boom".to_string()],
            found: model
                .peripherals()
                .flat_map(|peripheral| model.registers(peripheral))
                .flat_map(|register| model.fields(register))
                .map(|field| model[field].name.to_string())
                .collect::<Vec<_>>(),
            "expected register `baz` to contain fields `bang` and `boom`",
        );
    }

    /// In this source, two fields assume a schema, demonstrating that they share it in the composed model.
    #[test]
    fn assumed_schemas() {
        let sources = Sources::default();
        let (source, ..) = sources.add(
            "foo.mio".into(),
            include_str!("../tests/assumed_schemas.mio").to_string(),
        );
        let (model, diagnostics) = compose(source, &sources);
        let model = model.expect("expected a model to be composed");

        similar_asserts::assert_eq!(
            expected: 0,
            found: diagnostics.len(),
            "expected no diagnostics to be emitted by composing device `bar`",
        );
        similar_asserts::assert_eq!(
            expected: 1,
            found: model.schemas().count(),
            "expected the model to contain schema `foo` only",
        );
        similar_asserts::assert_eq!(
            expected: vec![("bang", Some("foo"), Some(1)), ("boom", Some("foo"), Some(0))],
            found: model
                .peripherals()
                .flat_map(|peripheral| model.registers(peripheral))
                .flat_map(|register| model.fields(register))
                .map(|field| {
                    let field = &model[field];

                    (
                        field.name.as_str(),
                        field
                            .schema
                            .and_then(|schema| model[*schema].name.as_ref())
                            .map(|name| name.as_str()),
                        field.reset.map(|reset| *reset),
                    )
                })
                .collect::<Vec<_>>(),
            "expected fields `bang` and `boom` to share schema `foo`, and to have the resets of their bits",
        );
    }

    /// In these sources, each stage emits an error in turn, demonstrating that the stages after it do not proceed, and
    /// that a model is not produced.
    #[test]
    fn errors() {
        assert_failure(
            "device foo { peripheral bar @ }",
            "expected value, found `}`",
        );
        assert_failure(
            "device foo { peripheral bar @ 1 }",
            "expected property `wordsize` on device `foo`",
        );
        assert_failure(
            "device foo wordsize 4 { peripheral foo @ 0 requires bar.0 }",
            "cannot find peripheral `bar` in device",
        );
    }

    /// Assert that composing the provided source text emits a single diagnostic with the provided message, and produces
    /// no model.
    fn assert_failure(text: &str, message: &str) {
        let sources = Sources::default();
        let (source, ..) = sources.add("foo.mio".into(), text.to_string());
        let (model, diagnostics) = compose(source, &sources);

        similar_asserts::assert_eq!(
            expected: vec![message],
            found: diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>(),
            "expected composing {text:?} to emit a single diagnostic",
        );
        similar_asserts::assert_eq!(
            expected: false,
            found: model.is_some(),
            "expected no model to be composed from {text:?}",
        );
    }
}
