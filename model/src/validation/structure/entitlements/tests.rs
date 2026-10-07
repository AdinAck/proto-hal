use ::diagnostic::Kind as _;

use crate::{
    Model,
    diagnostic::Structure,
    field::{Field, access_modality},
    tests::{enumerated_field, field, peripheral, register, requires, schema, spanned, variant},
    validation::tests::{read, space, summary, volatile_field},
};

#[test]
fn unidentified_entitlements() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let foo = model.add_schema(schema(Some("foo")));
    model.add_variant(foo, variant("A", 0));
    let bar = model.add_schema(schema(Some("bar")));
    model.add_variant(bar, variant("B", 0));

    let [baz, qux, bang] = [
        ("baz", (1, 0), Some(foo), 0x0),
        ("qux", (3, 2), Some(bar), 0x0),
        ("bang", (7, 4), None, 0x0),
    ]
    .map(|(name, domain, schema, reset)| {
        model.add_field(
            r,
            Field {
                access_modality: spanned(access_modality::Store),
                reset: Some(spanned(reset)),
                ..field(name, domain, schema)
            },
        )
    });

    model.add_field(
        r,
        Field {
            ontological_entitlements: Some(space([(baz, &[0x0, 0x1]), (bang, &[0xf, 0x10])])),
            ..field("boom", (8, 8), None)
        },
    );

    model[p].ontological_entitlements = Some(space([(qux, &[0x0])]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x1` has no corresponding variant exposed by field `baz`",
            ),
            (
                Structure::EntitlementOutOfRange.code(),
                "entitlement value `0x10` exceeds field `bang` of width `4`",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for each entitlement to a value identifying no variant of an \
         enumerated field, or exceeding the domain of a numeric field, and none for the entitlements of `baz` and \
         `qux` to `0x0`, which identify variants `A` and `B`, or of `bang` to `0xf`",
    );
}

#[test]
fn access_specific_states() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    let baz = model.add_schema(schema(Some("baz")));
    model.add_variant(baz, variant("A", 0));
    model.add_variant(baz, read(variant("E", 2)));

    let qux = model.add_field(
        bar,
        Field {
            access_modality: spanned(access_modality::Store),
            reset: Some(spanned(0x2)),
            ..field("qux", (1, 0), Some(baz))
        },
    );

    model.add_field(
        bar,
        Field {
            ontological_entitlements: Some(space([(qux, &[0x2])])),
            ..field("bang", (2, 2), None)
        },
    );

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IncompatibleField.code(),
                "field `qux` with modality `store` cannot assume schema `baz`",
            ),
            (
                Structure::UnidentifiedReset.code(),
                "reset `0x2` has no corresponding variant exposed by field `qux`",
            ),
            (
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x2` has no corresponding variant exposed by field `qux`",
            ),
        ],
        found: summary(&diagnostics),
        "expected the reset of field `qux` and the entitlement of `bang` to `0x2`, which identifies only the read \
         variant `E`, to each have no corresponding variant exposed by `qux`, in addition to the diagnostic of \
         `qux` with modality `store` being incompatible with `baz`",
    );
}

#[test]
fn unresolvable_entitlements() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let [foo, bar, baz, qux] = [
        ("foo", Read, 0, None),
        ("bar", Store, 1, Some(0x0)),
        ("baz", Write, 2, None),
        ("qux", VolatileStore, 3, Some(0x0)),
    ]
    .map(|(name, modality, bit, reset)| {
        model.add_field(
            r,
            Field {
                access_modality: spanned(modality),
                reset: reset.map(spanned),
                ..field(name, (bit, bit), None)
            },
        )
    });

    model[qux].hardware_affordance_entitlements = Some(space([(bar, &[0x1])]));

    model.add_field(
        r,
        Field {
            ontological_entitlements: Some(space([
                (foo, &[0x0]),
                (bar, &[0x0]),
                (baz, &[0x0, 0x1]),
                (qux, &[0x0]),
            ])),
            ..field("bang", (4, 4), None)
        },
    );

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                "state `0x0`, required by ontological entitlement `foo.0x0` imposed by field `bang`, is unresolvable",
                vec!["fields with modality `read` do not maintain state"],
            ),
            (
                "states `0x0` and `0x1`, required by ontological entitlement `baz.{0x0, 0x1}` imposed by field \
                 `bang`, are unresolvable",
                vec!["fields with modality `write` do not maintain state"],
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.message.as_str(),
                    diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for the entitlements imposed by `bang` to the unresolvable fields \
         `foo` and `baz`, and none for the store field `bar` or field `qux` with modality `volatile store`, \
         which imposes a hardware affordance entitlement space",
    );
}

#[test]
fn unpermitted_entitlement_spaces() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let foo = model.add_field(
        r,
        Field {
            access_modality: spanned(Store),
            reset: Some(spanned(0x1)),
            ..field("foo", (0, 0), None)
        },
    );

    for (name, modality, bit, affordance, hardware_affordance) in [
        ("bar", Read, 1, true, false),
        ("baz", Write, 2, true, false),
        ("qux", Store, 3, false, true),
        ("bang", VolatileStore, 4, true, true),
        ("boom", Read, 5, false, true),
    ] {
        let space = || space([(foo, &[0x0])]);

        model.add_field(
            r,
            Field {
                access_modality: spanned(modality),
                reset: modality.is_store().then(|| spanned(0x0)),
                affordance_entitlements: affordance.then(space),
                hardware_affordance_entitlements: hardware_affordance.then(space),
                ..field(name, (bit, bit), None)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                "field `bar` with modality `read` cannot impose affordance entitlements",
                vec!["affordance entitlements constrain software writes, which fields with modality `read` do not \
                      support"],
            ),
            (
                "field `qux` with modality `store` cannot impose hardware affordance entitlements",
                vec!["hardware affordance entitlements only serve to determine whether fields with modality \
                      `volatile store` are resolvable"],
            ),
            (
                "field `boom` with modality `read` cannot impose hardware affordance entitlements",
                vec!["hardware affordance entitlements only serve to determine whether fields with modality \
                      `volatile store` are resolvable"],
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.message.as_str(),
                    diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for the affordance entitlements of field `bar` with modality `read` \
         and the hardware affordance entitlements of the fields `qux` and `boom`, and none for `baz` or \
         `bang`",
    );
}

#[test]
fn foreign_statewise_variants() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let foo = model.add_schema(schema(Some("foo")));
    let a = model.add_variant(foo, variant("A", 0));
    let bar = model.add_schema(schema(Some("bar")));
    let b = model.add_variant(bar, variant("B", 0));

    let [baz, qux, bang] = [
        ("baz", (0, 0), Some(foo), 0x0),
        ("qux", (1, 1), Some(bar), 0x0),
        ("bang", (2, 2), None, 0x0),
    ]
    .map(|(name, domain, schema, reset)| {
        model.add_field(
            r,
            Field {
                access_modality: spanned(access_modality::Store),
                reset: Some(spanned(reset)),
                ..field(name, domain, schema)
            },
        )
    });

    let space = || space([(bang, &[0x0])]);

    model[baz].statewise_entitlements = [(a, space()), (b, space())].into();
    model[qux].statewise_entitlements = [(b, space())].into();
    model[bang].statewise_entitlements = [(a, space())].into();

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::ForeignVariant.code(),
                "statewise entitlement variant `B` is foreign to field `baz`",
            ),
            (
                Structure::ForeignVariant.code(),
                "statewise entitlement variant `A` is foreign to field `bang`",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the statewise entitlements imposed by variants foreign to the \
         containing field, `B` within `baz` and `A` within the numeric field `bang`, and none for `A` within \
         `baz` or `B` within `qux`",
    );
}

#[test]
fn duplicate_states() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model.add_field(
        r,
        Field {
            ontological_entitlements: Some(space([(foo, &[0x1, 0x1])])),
            ..field("bar", (8, 8), None)
        },
    );

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::DuplicateState.code(),
            "ontological entitlement imposed by field `bar` entitles state `foo.B` more than once",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the second occurrence of state `foo.B` within the entitlement \
         imposed by field `bar`",
    );
}

/// In this model, with one entitlement, no variant of `bar` identifies the value `0x7`, demonstrating that
/// validation does not report the extraneous entitlements of a space containing an erroneous entitlement.
///
/// ```text
/// field foo --(1)--> bar.{A, B} | bar.0x7
/// ```
#[test]
fn erroneous_entitlements() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(bar, &[a, b])], [(bar, &[0x7])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedEntitlement.code(),
            "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for `bar.{{A, B}}`, \
         as both are contained by the same space",
    );
}

/// In this model, with one entitlement, no variant of `bar` identifies the value `0x7`, and `foo` does not define a
/// reset, demonstrating that validation does not determine whether a field imposing an erroneous entitlement is
/// initially dynamic.
///
/// ```text
/// volatile foo --(1)--> bar.0x7
/// ```
#[test]
fn tainted_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    volatile_field(&mut model, r, "foo", None, requires([[(bar, &[0x7])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedEntitlement.code(),
            "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for `foo` without a \
         reset, as whether `foo` is initially dynamic depends on (1)",
    );
}

/// In this model, with two entitlements, the only pattern of the ontological entitlement space of `baz` cannot be
/// satisfied, and contains an entitlement to `0x7`, a value no variant of `qux` identifies, demonstrating that
/// validation does not search a pattern containing an erroneous entitlement.
///
/// ```text
/// foo.A     --(1)--> bar.A
/// field baz --(2)--> foo.A & bar.B & qux.0x7
/// ```
#[test]
fn erroneous_patterns() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[baz].ontological_entitlements =
        Some(requires([[(foo, &[a]), (bar, &[b]), (qux, &[0x7])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedEntitlement.code(),
            "entitlement value `0x7` has no corresponding variant exposed by field `qux`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `qux.0x7` alone, and none for the pattern \
         containing it, though (1) prevents the pattern from being satisfied",
    );
}

/// In this model, with four entitlements, `foo.A` requires `bar.0x7`, a value no variant of `bar` identifies, and
/// `baz` exists only when `foo` inhabits `foo.A`, demonstrating that validation does not search a pattern whose
/// search would reach an erroneous entitlement.
///
/// ```text
/// foo.A      --(1)--> bar.0x7
/// field baz  --(2)--> foo.A
/// field qux  --(3)--> bar.A
/// field bang --(4)--> bar.B
/// ```
#[test]
fn tainted_patterns() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[0x7])]]));
    model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux].ontological_entitlements = Some(requires([[(bar, &[a])]]));
    model[bang].ontological_entitlements = Some(requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedEntitlement.code(),
            "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for the pattern \
         `foo.A` of (2), whose search reaches the entitlement through (1), though (3) and (4) leave `bar` no \
         vacuous state",
    );
}

/// In this model, with one entitlement, `foo` exists only when `baz` inhabits `baz.0x7`, a value no variant of
/// `baz` identifies, and `foo` overlaps `bar`, demonstrating that validation does not validate the overlaps of a
/// field whose existence condition contains an erroneous entitlement.
///
/// ```text
/// field foo --(1)--> baz.0x7
/// ```
#[test]
fn tainted_overlaps() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_register(p, register("s", 0x4));

    let foo = model.add_field(r, field("foo", (1, 0), None));
    model.add_field(r, field("bar", (0, 0), None));
    let (baz, ..) = enumerated_field(&mut model, s, "baz", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(baz, &[0x7])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedEntitlement.code(),
            "entitlement value `0x7` has no corresponding variant exposed by field `baz`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `baz.0x7` alone, and none for the overlap of \
         `foo` and `bar`, whose superpositioning depends on (1)",
    );
}
