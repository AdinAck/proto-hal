//! Tests of validation as a whole, and utilities shared by the tests of the [layers](super#layers).

use std::iter;

use ::diagnostic::{Code, Diagnostic, Severity};
use source::Spanned;

use crate::{
    Model, Word,
    entitlement::Space,
    field::{Field, FieldId, access_modality},
    register::RegisterId,
    tests::{
        enumerated_field, pattern, peripheral, register, requires, schema, spanned, store_field,
        variant,
    },
    variant::{AccessQualifier, Inert, Variant},
};

/// In this model, `foo` is a peripheral, and `bar` is a schema no field uses, demonstrating that a validated model is
/// produced unless an error is emitted.
#[test]
fn validated_model() {
    let outcome = |model: &Model| {
        let (validated, diagnostics) = model.clone().validate();
        let severities = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.id.severity)
            .collect::<Vec<_>>();

        (severities, validated.is_some())
    };

    let mut model = Model::new(spanned(4));

    model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_schema(schema(Some("bar")));
    model.add_variant(bar, variant("A", 0));

    similar_asserts::assert_eq!(
        expected: (vec![Severity::Warning], true),
        found: outcome(&model),
        "expected a validated model to be produced along with the warning emitted for `bar`",
    );

    model.add_peripheral(peripheral("foo", 0x1000));

    similar_asserts::assert_eq!(
        expected: (vec![Severity::Error, Severity::Warning], false),
        found: outcome(&model),
        "expected no validated model to be produced, as an error is emitted for the duplicate definition of `foo`",
    );
}

/// In this model, with two entitlements, `foo` omits its hardware affordance entitlement space, so `foo` is always
/// volatile, and both its reset and (1) are ignored, demonstrating that a validated model is the model without what is
/// ignored, and that validation does not change a model with nothing ignored.
///
/// ```text
/// foo.A --(1)--> baz.A
/// bar.A --(2)--> baz.A
/// ```
#[test]
fn reformed_model() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let baz_a = requires([[(baz, &[a])]]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo]
        .statewise_entitlements
        .insert(foo_a, baz_a.clone());
    model[bar].statewise_entitlements.insert(bar_a, baz_a);

    let (validated, ..) = model.clone().validate();

    model[foo].reset = None;
    model[foo].statewise_entitlements.clear();

    similar_asserts::assert_eq!(
        expected: Some(&model),
        found: validated.as_deref(),
        "expected the validated model to be the model without (1) and the reset of `foo`, as `foo` only inhabits \
         values",
    );

    let (validated, diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: (Some(&model), vec![]),
        found: (validated.as_deref(), summary(&diagnostics)),
        "expected a model with nothing ignored not to be changed by validation, with no diagnostics emitted",
    );
}

/// The code and message of each of the provided diagnostics.
pub fn summary<'a>(diagnostics: impl IntoIterator<Item = &'a Diagnostic>) -> Vec<(Code, &'a str)> {
    diagnostics
        .into_iter()
        .map(|diagnostic| (diagnostic.id.code, diagnostic.message.as_str()))
        .collect()
}

/// The messages of the labels of the provided diagnostic, with the primary label of each occurrence followed by its
/// supporting labels.
pub fn labels(diagnostic: &Diagnostic) -> Vec<&str> {
    diagnostic
        .occurrences
        .iter()
        .flat_map(|occurrence| {
            iter::once(&occurrence.primary_label).chain(&occurrence.supporting_labels)
        })
        .map(|label| label.message.as_str())
        .collect()
}

/// The notes of the provided diagnostic.
pub fn notes(diagnostic: &Diagnostic) -> Vec<&str> {
    diagnostic.notes.iter().map(String::as_str).collect()
}

/// Create an entitlement space with a single pattern, implicating each provided field and entitling the states
/// paired with the field.
pub fn space<const N: usize>(entitlements: [(FieldId, &[Word]); N]) -> Spanned<Space> {
    spanned(Space {
        patterns: vec![spanned(pattern(&entitlements))],
    })
}

/// Add a numeric field with modality `volatile store` to the provided register, with the provided name, reset, and
/// hardware affordance entitlement space.
pub fn volatile_field(
    model: &mut Model,
    register: RegisterId,
    name: &str,
    reset: Option<Word>,
    hardware_affordance: Spanned<Space>,
) -> FieldId {
    model.add_field(
        register,
        Field {
            access_modality: spanned(access_modality::VolatileStore),
            reset: reset.map(spanned),
            hardware_affordance_entitlements: Some(hardware_affordance),
            ..store_field(model, register, name, 4, None)
        },
    )
}

pub fn inert(variant: Variant) -> Variant {
    Variant {
        inert: Some(spanned(Inert)),
        ..variant
    }
}

pub fn read(variant: Variant) -> Variant {
    Variant {
        access: Some(spanned(AccessQualifier::Read)),
        ..variant
    }
}

pub fn write(variant: Variant) -> Variant {
    Variant {
        access: Some(spanned(AccessQualifier::Write)),
        ..variant
    }
}
