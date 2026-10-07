use std::collections::BTreeMap;

use ::diagnostic::{Code, Diagnostics, Kind as _, Severity};

use crate::{
    Model,
    diagnostic::Structure,
    entitlement::algebra::{NormalPattern, NormalSpace},
    field::{Field, access_modality},
    tests::{
        enumerated_field, field, pattern, peripheral, register, requires, schema, spanned,
        store_field, variant,
    },
    validation::{
        consistency, resets, structure,
        tests::{notes, summary, volatile_field},
    },
};

#[test]
fn ignored_resets() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    for (name, modality, bit) in [
        ("foo", Read, 0),
        ("bar", Write, 2),
        ("baz", ReadWrite, 4),
        ("qux", Store, 6),
        ("bang", VolatileStore, 8),
    ] {
        model.add_field(
            r,
            Field {
                access_modality: spanned(modality),
                reset: Some(spanned(0x1)),
                ..field(name, (bit + 1, bit), None)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Severity::Warning,
                Structure::IgnoredReset.code(),
                "reset of field `foo` is ignored",
            ),
            (
                Severity::Warning,
                Structure::IgnoredReset.code(),
                "reset of field `bar` is ignored",
            ),
            (
                Severity::Warning,
                Structure::IgnoredReset.code(),
                "reset of field `baz` is ignored",
            ),
            (
                Severity::Warning,
                Structure::IgnoredReset.code(),
                "reset of field `bang` is ignored",
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.id.severity, diagnostic.id.code, diagnostic.message.as_str()))
            .collect::<Vec<_>>(),
        "expected a warning to be emitted for the resets of fields `foo`, `bar`, and `baz`, which are not store \
         fields, and of field `bang`, which hardware may always write to, and none for the store field `qux`",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "resets are a property of fields with modality `store` or `volatile store`",
            "resets are a property of fields with modality `store` or `volatile store`",
            "resets are a property of fields with modality `store` or `volatile store`",
            "fields with modality `volatile store` are always volatile when hardware affordance entitlements are \
             omitted, so the initial value is not statically knowable",
        ],
        found: diagnostics
            .iter()
            .flat_map(|diagnostic| &diagnostic.notes)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        "expected each diagnostic to note why the reset is ignored, namely the modality of `foo`, `bar`, and `baz`, \
         and that hardware may always write to `bang`",
    );
}

#[test]
fn missing_resets() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));

    for (name, modality, bit, reset) in [
        ("baz", Store, 0, None),
        ("qux", VolatileStore, 2, None),
        ("bang", Store, 4, Some(0x1)),
        ("boom", Read, 6, None),
    ] {
        model.add_field(
            bar,
            Field {
                access_modality: spanned(modality),
                reset: reset.map(spanned),
                ..field(name, (bit + 1, bit), None)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: (
            vec![(Structure::MissingReset.code(), "field `baz` with modality `store` has no reset")],
            vec![
                "resets define the statically known initial state of fields with modality `store`, which is required",
            ],
        ),
        found: (
            summary(&diagnostics),
            diagnostics
                .iter()
                .flat_map(|diagnostic| &diagnostic.notes)
                .map(String::as_str)
                .collect::<Vec<_>>(),
        ),
        "expected a diagnostic to be emitted for the store field `baz` without a reset, and none for the store \
         field `bang` defining a reset, the field `qux`, which hardware may always write to, or the field `boom` \
         with modality `read`",
    );
}

/// In this model, fields contained by two registers have no reset, demonstrating that missing resets are
/// [coalesced](crate::diagnostic#coalescing) only when the fields are siblings with the same modality.
#[test]
fn coalesced_missing_resets() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));

    // note: hardware may write to a field with modality `volatile store` only while `foo.1`, so the field is not
    //       volatile as it comes into existence
    let q = model.add_register(p, register("q", 0x0));
    let foo = model.add_field(
        q,
        Field {
            access_modality: spanned(Store),
            reset: Some(spanned(0)),
            ..field("foo", (0, 0), None)
        },
    );

    for (name, offset, fields) in [
        (
            "r",
            0x4,
            [("bar", Store), ("baz", VolatileStore), ("qux", Store)].as_slice(),
        ),
        ("s", 0x8, &[("bang", Store)]),
    ] {
        let register = model.add_register(p, register(name, offset));

        for (&(name, modality), bit) in fields.iter().zip(0..) {
            model.add_field(
                register,
                Field {
                    access_modality: spanned(modality),
                    hardware_affordance_entitlements: matches!(modality, VolatileStore)
                        .then(|| requires([[(foo, &[1])]])),
                    ..field(name, (bit, bit), None)
                },
            );
        }
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::MissingReset.code(),
                "fields `bar` and `qux` with modality `store` have no reset",
            ),
            (
                Structure::MissingReset.code(),
                "field `baz` with modality `volatile store` has no reset",
            ),
            (
                Structure::MissingReset.code(),
                "field `bang` with modality `store` has no reset",
            ),
        ],
        found: summary(&diagnostics),
        "expected a single diagnostic to be emitted for fields `bar` and `qux`, and others for field `baz`, which has \
         another modality, and field `bang`, which another register contains",
    );
}

/// In this model, with one entitlement, `baz` neither imposes an entitlement nor is implicated by one, demonstrating
/// that validation considers only relevant resets.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
#[test]
fn relevant_resets() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let space = |field| NormalSpace::new([NormalPattern::from(&pattern(&[(field, &[a])]))]);

    let mut diagnostics = Diagnostics::default();
    let structure = structure::validate(model, &mut diagnostics);
    let consistency = consistency::validate(structure, &mut diagnostics);
    let resets = resets::validate(consistency, &mut diagnostics);

    similar_asserts::assert_eq!(
        expected: Some(&BTreeMap::from([(foo, space(foo)), (bar, space(bar))])),
        found: resets.simultaneous_fields(foo).map(|simultaneous| &simultaneous.resets),
        "expected the resets of `foo`, whose reset state `foo.A` imposes (1), and `bar`, which (1) implicates, to \
         be considered",
    );
}

/// In this model, with two entitlements, both states of `bar` require `foo.B`, demonstrating that validation reports a
/// reset state that cannot be inhabited irrespective of the other resets.
///
/// ```text
/// bar.A --(1)--> foo.B
/// bar.B --(2)--> foo.B
/// ```
#[test]
fn uninhabitable_resets() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    for state in [bar_a, bar_b] {
        model[bar]
            .statewise_entitlements
            .insert(state, requires([[(foo, &[b])]]));
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UninhabitableReset.code(), "reset `A` of field `foo` cannot be inhabited")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset state `foo.A` alone, as (1) and (2) require `foo.B`, \
         whichever state `bar` inhabits",
    );
}

/// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, the reset state of `bar`,
/// while `foo.A`, the reset state of `foo`, requires `bar.A`, demonstrating that validation reports both the state
/// and the reset when the reset state cannot be inhabited.
///
/// ```text
/// field foo --(1)--> bar.B
/// foo.A     --(2)--> bar.A
/// ```
#[test]
fn resets_to_uninhabitable_states() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[bar].reset = Some(spanned(b));
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::UninhabitableState.code(), "state `foo.A` cannot be inhabited"),
            (Structure::UninhabitableReset.code(), "reset `A` of field `foo` cannot be inhabited"),
        ],
        found: summary(&diagnostics),
        "expected diagnostics to be emitted for the state `foo.A` and the reset of `foo`, as (1) and (2) require \
         different states of `bar`",
    );
}

/// In this model, with one entitlement, `foo` and `bar` exist unconditionally, and `foo.A`, the reset state of
/// `foo`, requires `bar.A`, while `bar` resets to `bar.B`, demonstrating that validation reports reset states that
/// cannot be inhabited simultaneously, though each can be inhabited on its own.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
#[test]
fn simultaneous_resets() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[bar].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UninhabitableReset.code(),
            "resets `foo.A` and `bar.B` cannot be inhabited simultaneously",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset states `foo.A` and `bar.B`, as (1) requires `bar.A`",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "`bar.B` contradicts statewise entitlement space of `foo.A`",
            "reset states must be inhabitable when the enclosing field comes into existence",
            "reset state consistency is evaluated across fields that come into existence simultaneously",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for the reset states `foo.A` and `bar.B` to note that `bar.B` contradicts (1)",
    );
}

/// In this model, with two entitlements, `foo` could be volatile, but is not while it inhabits `foo.A`, its reset
/// state, which requires `bar.B`, while `bar` resets to `bar.A`, demonstrating that the reset state of a volatile store
/// field must be inhabitable like that of any other field that is initially static.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// foo.A        --(2)--> bar.B
/// ```
#[test]
fn simultaneous_resets_of_volatile_store_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UninhabitableReset.code(),
            "resets `foo.A` and `bar.A` cannot be inhabited simultaneously",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset states `foo.A` and `bar.A`, as (2) requires `bar.B`, and \
         `foo.A` does not satisfy (1)",
    );
}

/// In this model, with two entitlements, each field exists unconditionally and resets to its state `A`, where the
/// reset of `bar` contradicts that of `foo`, and the reset of `bang` contradicts that of `baz`, demonstrating that
/// validation reports unrelated contradictions separately, and only implicates the resets involved.
///
/// ```text
/// foo.A --(1)--> bar.B
/// baz.A --(2)--> bang.B
/// ```
///
/// The field `boom` imposes no entitlements, and is not implicated by any.
#[test]
fn unrelated_contradicting_resets() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, [baz_a, ..]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    enumerated_field(&mut model, r, "boom", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[b])]]));
    model[baz]
        .statewise_entitlements
        .insert(baz_a, requires([[(bang, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UninhabitableReset.code(),
                "resets `foo.A` and `bar.A` cannot be inhabited simultaneously",
            ),
            (
                Structure::UninhabitableReset.code(),
                "resets `baz.A` and `bang.A` cannot be inhabited simultaneously",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for each of (1) and (2), which the resets of `bar` and `bang` \
         contradict, and none concerning the reset of `boom`",
    );
}

/// In this model, with three entitlements, `foo.A` and `bar.A` are reset states requiring different states of
/// `baz`, one of them through `bang.A`, demonstrating that a reset may contradict the statewise entitlement space
/// of another through the requirements of either, in which case both spaces are contradicted.
///
/// ```text
/// foo.A  --(1)--> bang.A
/// bang.A --(2)--> baz.A
/// bar.A  --(3)--> baz.B
/// ```
///
/// The fields `foo` and `bar` exist unconditionally, while `bang` and `baz` define no resets.
#[test]
fn indirectly_contradicting_resets() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bang, [bang_a, ..]) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[baz].reset = None;
    model[bang].reset = None;
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bang, &[a])]]));
    model[bang]
        .statewise_entitlements
        .insert(bang_a, requires([[(baz, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.validate();
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.id.code == Structure::UninhabitableReset.code())
        .expect("expected a diagnostic to be emitted for the reset states `foo.A` and `bar.A`");

    similar_asserts::assert_eq!(
        expected: vec![
            "`bar.A` contradicts statewise entitlement space of `foo.A`",
            "`foo.A` contradicts statewise entitlement space of `bar.A`",
            "reset states must be inhabitable when the enclosing field comes into existence",
            "reset state consistency is evaluated across fields that come into existence simultaneously",
        ],
        found: notes(diagnostic),
        "expected the diagnostic for the reset states `foo.A` and `bar.A` to note that `bar.A` contradicts (1), \
         which requires `baz.A` by (2), and that `foo.A` contradicts (3)",
    );
}

/// In this model, with one entitlement, `foo` is volatile only while inhabiting `foo.B`, demonstrating that
/// validation accepts only resets that are statically knowable, and does not require a reset of a field that may
/// initially inhabit a state in which the field is volatile.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// ```
#[test]
fn volatile_resets() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[foo].reset = Some(spanned(a));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset state `foo.A`, which does not satisfy (1)",
    );

    model[foo].reset = Some(spanned(b));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::VolatileReset.code(),
            "field `foo` cannot statically inhabit state `B` on reset",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset state `foo.B`, which satisfies (1)",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "the hardware affordance entitlement space of field `foo` may be satisfied when the field comes into \
             existence inhabiting state `B`",
            "an unresolvable state cannot be specified as a reset",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for the reset state `foo.B` to note that `foo.B` satisfies (1)",
    );

    model[foo].reset = None;

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo` without a reset, as `foo` may initially inhabit the \
         value `B`, which satisfies (1)",
    );
}

/// In this model, with two entitlements, `foo` and `bar` each determine whether the other is volatile, demonstrating
/// that validation rejects a reset, rather than ignoring it, when the field may be volatile upon existence only because
/// of that reset.
///
/// ```text
/// volatile foo --(1)--> bar.B
/// volatile bar --(2)--> foo.B
/// ```
#[test]
fn volatile_reset_through_another_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    for (field, implicated) in [(foo, bar), (bar, foo)] {
        model[field].access_modality = spanned(access_modality::VolatileStore);
        model[field].hardware_affordance_entitlements = Some(requires([[(implicated, &[b])]]));
        model[field].reset = Some(spanned(a));
    }

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset states `foo.A` and `bar.A`, which satisfy neither (1) \
         nor (2)",
    );

    model[foo].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IgnoredReset.code(),
                "reset of field `bar` is ignored",
            ),
            (
                Structure::VolatileReset.code(),
                "field `foo` cannot statically inhabit state `B` on reset",
            ),
        ],
        found: summary(&diagnostics),
        "expected the reset of `bar` to be ignored, as `foo.B` satisfies (2), and the reset of `foo` to be \
         rejected, as `foo` would be static if it reset to `foo.A`",
    );
}

/// In this model, with two entitlements, `bar` resets to `bar.A`, and neither `foo` nor `baz` defines a reset,
/// demonstrating that validation requires a reset only of the field that is not initially dynamic.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// volatile baz --(2)--> bar.B
/// ```
#[test]
fn volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));
    volatile_field(&mut model, r, "baz", None, requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::MissingReset.code(), "field `baz` with modality `volatile store` has no reset")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `baz` alone, as the reset state `bar.A` satisfies (1) but not (2)",
    );
}

/// In this model, with two entitlements, `foo` exists only while it is volatile, demonstrating that a field is
/// initially dynamic when its existence condition alone satisfies its hardware affordance entitlement space. (*See
/// `shared_conditional_volatility_upon_existence` for a condition that satisfies the space only when combined with
/// resets*)
///
/// ```text
/// field foo    --(1)--> bar.A
/// volatile foo --(2)--> bar.A
/// ```
#[test]
fn conditional_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

    model[bar].reset = Some(spanned(b));
    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo` without a reset, as `bar.A` satisfies both (1) and (2)",
    );
}

/// In this model, with three entitlements, `foo` and `bar` come into existence simultaneously, demonstrating that the
/// reset of a field contributes to whether another field with the same existence condition is initially dynamic.
///
/// ```text
/// field foo    --(1)--> baz.A
/// field bar    --(2)--> baz.A
/// volatile foo --(3)--> bar.A
/// ```
#[test]
fn shared_conditional_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

    model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo` without a reset, as the reset state `bar.A` satisfies (3)",
    );

    model[foo].reset = Some(spanned(0));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredReset.code(),
            "reset of field `foo` is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo`, as the reset state `bar.A` satisfies (3)",
    );

    model[foo].reset = None;

    model[bar].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::MissingReset.code(), "field `foo` with modality `volatile store` has no reset")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo`, as the reset state `bar.B` does not satisfy (3)",
    );
}

/// In this model, with two entitlements, `bar` is volatile only while inhabiting the value `B`, and does not define a
/// reset, demonstrating that a field is initially dynamic when the value another field *may* initially inhabit
/// satisfies its hardware affordance entitlement space.
///
/// ```text
/// volatile foo --(1)--> bar.B
/// volatile bar --(2)--> bar.B
/// ```
#[test]
fn spreading_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[b])]]));

    model[bar].reset = None;
    model[bar].access_modality = spanned(access_modality::VolatileStore);
    model[bar].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo` without a reset, as `bar` may initially inhabit the value \
         `B`, satisfying (1)",
    );

    model[foo].reset = Some(spanned(0));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredReset.code(),
            "reset of field `foo` is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo`, as `bar` may initially inhabit the value `B`, \
         satisfying (1)",
    );

    model[bar].reset = Some(spanned(a));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset of `foo`, as the reset state `bar.A` satisfies \
         neither (1) nor (2)",
    );
}

/// In this model, with two entitlements, `bar` does not exist initially, as `baz` resets to `baz.A`, demonstrating that
/// a field is not initially dynamic when a field implicated by its hardware affordance entitlement space does not exist
/// at that moment.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// field bar    --(2)--> baz.B
/// ```
#[test]
fn volatility_dependent_on_non_innate_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    volatile_field(&mut model, r, "foo", Some(0), requires([[(bar, &[0])]]));

    model[bar].reset = None;
    model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset of `foo`, as the reset state `baz.A` does not satisfy \
         (2), so no state of `bar` satisfies (1)",
    );
}

/// In this model, with two entitlements, `baz` resets to `baz.A`, so `bar` is initially dynamic, and may initially
/// inhabit `bar.B`, demonstrating that the ignored reset of a field has no bearing on whether another field is
/// initially dynamic.
///
/// ```text
/// volatile bar --(1)--> baz.A
/// volatile foo --(2)--> bar.B
/// ```
#[test]
fn ignored_reset_contributions() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    volatile_field(&mut model, r, "foo", None, requires([[(bar, &[b])]]));

    model[bar].access_modality = spanned(access_modality::VolatileStore);
    model[bar].hardware_affordance_entitlements = Some(requires([[(baz, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredReset.code(),
            "reset of field `bar` is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `bar`, as the reset state `baz.A` satisfies (1), and \
         none for `foo` without a reset, as `bar` may initially inhabit the value `B` irrespective of its ignored \
         reset",
    );

    model[bar].reset = None;

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted once the ignored reset of `bar` is removed",
    );
}

/// In this model, with two entitlements, `foo` and `bar` are both volatile when initially inhabiting `foo.A` and
/// `bar.A`, demonstrating that the resets of both fields are ignored when each makes the other field initially dynamic.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// volatile bar --(2)--> foo.A
/// ```
#[test]
fn mutually_dependent_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    for (field, other) in [(foo, bar), (bar, foo)] {
        model[field].access_modality = spanned(access_modality::VolatileStore);
        model[field].hardware_affordance_entitlements = Some(requires([[(other, &[a])]]));
    }

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::IgnoredReset.code(), "reset of field `foo` is ignored"),
            (Structure::IgnoredReset.code(), "reset of field `bar` is ignored"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for both resets, as the reset state `bar.A` satisfies (1), and the \
         reset state `foo.A` satisfies (2)",
    );

    model[foo].reset = Some(spanned(b));
    model[bar].reset = Some(spanned(b));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset states `foo.B` and `bar.B`, which satisfy neither (1) \
         nor (2)",
    );

    model[foo].reset = Some(spanned(a));
    model[bar].reset = None;

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredReset.code(),
            "reset of field `foo` is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo`, as `bar` without a reset may initially inhabit \
         the value `A`, satisfying (1)",
    );
}

/// In this model, with two entitlements, `baz` resets to `baz.A`, but may inhabit either of its states by the time
/// `foo` comes into existence with peripheral `q`, demonstrating that a field is initially dynamic unless it is
/// statically knowable that the field is not volatile.
///
/// ```text
/// peripheral q --(1)--> bar.A
/// volatile foo --(2)--> baz.B
/// ```
#[test]
fn unknowable_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let foo = volatile_field(&mut model, s, "foo", None, requires([[(baz, &[b])]]));

    model[bar].reset = Some(spanned(b));
    model[q].ontological_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo` without a reset, as `baz` may inhabit `baz.B` when `foo` \
         comes into existence, which satisfies (2)",
    );

    model[foo].reset = Some(spanned(0));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredReset.code(),
            "reset of field `foo` is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo`, as `baz` may inhabit `baz.B` when `foo` comes \
         into existence, which satisfies (2)",
    );
}

/// In this model, with three entitlements, `foo` resets to `foo.A`, demonstrating that validation reports the reset
/// of each field that is not innate as ignored, where the reset of an innate field may satisfy the existence
/// condition of another.
///
/// ```text
/// field bar  --(1)--> foo.A
/// field baz  --(2)--> foo.B
/// field bang --(3)--> bar.A
/// ```
#[test]
fn resets_of_non_innate_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    // `bang` is added first, so whether `bang` is innate is known only once it is known for `bar`
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model[bar].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[baz].ontological_entitlements = Some(requires([[(foo, &[b])]]));
    model[bang].ontological_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::IgnoredReset.code(), "reset of field `baz` is ignored")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `baz` alone, as the reset state `foo.A` satisfies \
         (1), and the reset state `bar.A` satisfies (3), but no reset state satisfies (2)",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "the initial value of a field that does not come into existence with its peripheral is not statically \
             knowable",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for the reset of `baz` to note why the reset is ignored",
    );

    for field in [bar, baz] {
        model[field].reset = None;
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::IgnoredReset.code(), "reset of field `bang` is ignored"),
            (Structure::MissingReset.code(), "field `bar` with modality `store` has no reset"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `bar` without a reset, as `bar` is innate, and for the reset of \
         `bang`, as no reset state satisfies (3), but none for `baz` without a reset",
    );
}

/// In this model, with three entitlements, `foo` and `qux` reside within `q`, which comes into existence later than
/// `p`, demonstrating that whether a field is innate depends on the states its enclosing peripheral requires, and
/// not on the resets of the fields of another peripheral.
///
/// ```text
/// peripheral q --(1)--> bar.B
/// field foo    --(2)--> bar.B
/// field qux    --(3)--> baz.A
/// ```
#[test]
fn resets_of_non_innate_fields_across_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, s, "foo", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, s, "qux", ["A", "B"]);

    model[q].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[qux].ontological_entitlements = Some(requires([[(baz, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::IgnoredReset.code(), "reset of field `qux` is ignored")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `qux`, as `baz` may inhabit either of its states when \
         `q` comes into existence, and none for the reset of `foo`, as (1) satisfies (2)",
    );
}

/// In this model, with two entitlements, `foo` resets to `foo.A`, so peripheral `q` comes into existence simultaneously
/// with peripheral `p`, demonstrating that validation considers the resets of both peripherals together.
///
/// ```text
/// peripheral q --(1)--> foo.A
/// qux.A        --(2)--> baz.B
/// ```
#[test]
fn resets_of_simultaneous_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, [qux_a, ..]) = enumerated_field(&mut model, s, "qux", ["A", "B"]);

    model[q].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UninhabitableReset.code(),
            "resets `baz.A` and `qux.A` cannot be inhabited simultaneously",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of `baz` and `qux`, as the reset state `foo.A` satisfies \
         (1), and (2) requires `baz.B`",
    );

    model[foo].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted when `foo` resets to `foo.B`, as `baz` may inhabit `baz.B` by the time \
         `q` comes into existence",
    );
}

/// In this model, with three entitlements, `p` comes into existence once `foo` inhabits `foo.B`, and `bar` resets to
/// `bar.A`, demonstrating that validation considers the resets of peripherals that come into existence simultaneously
/// at a later time together.
///
/// ```text
/// peripheral p --(1)--> foo.B
/// peripheral q --(2)--> bar.A
/// qux.A        --(3)--> baz.B
/// ```
#[test]
fn later_resets_of_simultaneous_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));
    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let o = model.add_peripheral(peripheral("o", 0x8));
    let t = model.add_register(o, register("t", 0x0));

    // `qux` is added first, so `q` is only found to come into existence with `p` when `p` is considered before `q`
    let (qux, [qux_a, ..]) = enumerated_field(&mut model, s, "qux", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, t, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[p].ontological_entitlements = Some(requires([[(foo, &[b])]]));
    model[q].ontological_entitlements = Some(requires([[(bar, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UninhabitableReset.code(),
            "resets `qux.A` and `baz.A` cannot be inhabited simultaneously",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of `baz` and `qux`, as the reset state `bar.A` satisfies \
         (2) whenever `p` comes into existence, and (3) requires `baz.B`",
    );
}

/// In this model, with three entitlements, `foo.B` can sustain peripheral `p`, but only `boom.A` can establish the
/// existence of `p`, demonstrating that validation determines which peripherals come into existence simultaneously from
/// only the states that can establish their existence.
///
/// ```text
/// peripheral o --(1)--> qux.B
/// peripheral p --(2)--> boom.A | foo.B
/// bar.A        --(3)--> baz.B
/// ```
///
/// The peripheral `o` encloses `baz` and `boom`, and `p` encloses `foo` and `bar`.
#[test]
fn resets_of_self_sustaining_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let n = model.add_peripheral(peripheral("n", 0x0));
    let r = model.add_register(n, register("r", 0x0));
    let o = model.add_peripheral(peripheral("o", 0x4));
    let s = model.add_register(o, register("s", 0x0));
    let p = model.add_peripheral(peripheral("p", 0x8));
    let t = model.add_register(p, register("t", 0x0));

    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, s, "baz", ["A", "B"]);
    let (boom, ..) = enumerated_field(&mut model, s, "boom", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, t, "foo", ["A", "B"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, t, "bar", ["A", "B"]);

    model[o].ontological_entitlements = Some(requires([[(qux, &[b])]]));
    model[p].ontological_entitlements = Some(requires([[(boom, &[a])], [(foo, &[b])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::CircularPattern.code(),
                "ontological pattern `foo.B` imposed by peripheral `p` requires `p` to already exist",
            ),
            (
                Structure::UninhabitableReset.code(),
                "resets `baz.A` and `bar.A` cannot be inhabited simultaneously",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of `baz` and `bar`, in addition to the pattern `foo.B`, as \
         the reset state `boom.A` satisfies (2) whenever `o` comes into existence, and (3) requires `baz.B`",
    );
}

/// In this model, with two entitlements, `foo` resets to `foo.A`, so peripheral `q` comes into existence simultaneously
/// with peripheral `p`, demonstrating that the resets of one peripheral contribute to whether a field of the other is
/// initially dynamic.
///
/// ```text
/// peripheral q --(1)--> foo.A
/// volatile bar --(2)--> baz.B
/// ```
#[test]
fn volatility_across_simultaneous_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    volatile_field(&mut model, s, "bar", None, requires([[(baz, &[b])]]));

    model[q].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::MissingReset.code(),
            "field `bar` with modality `volatile store` has no reset",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `bar` without a reset, as the reset state `foo.A` satisfies (1), and \
         the reset state `baz.A` does not satisfy (2)",
    );
}

/// In this model, with three entitlements, `q` comes into existence either simultaneously with `p`, as `bar` resets to
/// `bar.A`, or earlier, once `baz` inhabits `baz.B`, demonstrating that what is known when one peripheral comes into
/// existence is not known of another that can exist without it.
///
/// ```text
/// peripheral p --(1)--> foo.B
/// peripheral q --(2)--> bar.A | baz.B
/// volatile qux --(3)--> foo.A
/// ```
#[test]
fn volatility_across_independent_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let o = model.add_peripheral(peripheral("o", 0x0));
    let r = model.add_register(o, register("r", 0x0));
    let p = model.add_peripheral(peripheral("p", 0x4));
    let s = model.add_register(p, register("s", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x8));
    let t = model.add_register(q, register("t", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, s, "bar", ["A", "B"]);
    volatile_field(&mut model, t, "qux", None, requires([[(foo, &[a])]]));

    model[p].ontological_entitlements = Some(requires([[(foo, &[b])]]));
    model[q].ontological_entitlements = Some(requires([[(bar, &[a])], [(baz, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `qux` without a reset, as `foo` may inhabit `foo.A` when `q` comes \
         into existence by `baz.B`, which satisfies (3)",
    );
}

/// In this model, with two entitlements, `foo` is not innate, and would be volatile in its reset state `foo.A`,
/// demonstrating that validation reports only that the reset is ignored.
///
/// ```text
/// field foo    --(1)--> bar.B
/// volatile foo --(2)--> foo.A
/// ```
#[test]
fn reset_of_non_innate_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::IgnoredReset.code(), "reset of field `foo` is ignored")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo`, as the reset state `bar.A` does not satisfy (1), \
         and none for (2), as `foo` does not inhabit its reset",
    );

    model[foo].hardware_affordance_entitlements = None;

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::IgnoredReset.code(), "reset of field `foo` is ignored")],
        found: summary(&diagnostics),
        "expected a single diagnostic to be emitted for the reset of `foo` without (2), though `foo` is always \
         volatile as well",
    );
}

/// In this model, with two entitlements, `foo` is initially dynamic, as `bar` resets to `bar.A`, demonstrating that the
/// ignored reset of a field does not satisfy the existence condition of another.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// field baz    --(2)--> foo.A
/// ```
#[test]
fn resets_of_fields_dependent_on_ignored_resets() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));
    model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IgnoredReset.code(),
                "reset of field `foo` is ignored",
            ),
            (Structure::IgnoredReset.code(), "reset of field `baz` is ignored"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of `foo` and `baz`, as the reset state `bar.A` satisfies \
         (1), so the initial value of `foo` is not known to satisfy (2)",
    );
}

/// In this model, with three entitlements, whether `foo` is initially dynamic is known only once `qux` is found to be
/// innate, demonstrating that the existence and volatility of fields may be mutually dependent.
///
/// ```text
/// volatile foo --(1)--> qux.B
/// field qux    --(2)--> bar.A
/// field baz    --(3)--> foo.A
/// ```
#[test]
fn mutually_dependent_existence_and_volatility() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(qux, &[b])]]));
    model[qux].ontological_entitlements = Some(requires([[(bar, &[a])]]));
    model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the resets, as the reset state `bar.A` satisfies (2), the reset \
         state `qux.A` does not satisfy (1), and so the reset state `foo.A` satisfies (3)",
    );

    model[bar].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::IgnoredReset.code(), "reset of field `qux` is ignored")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `qux` alone, as the reset state `bar.B` does not \
         satisfy (2), so no state of `qux` satisfies (1)",
    );
}

/// In this model, with three entitlements, `boom` resets to `boom.A`, so neither `baz` nor `bar` exist initially,
/// demonstrating that validation considers what the existence of a field requires indirectly when determining whether
/// another field is initially dynamic.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// field bar    --(2)--> baz.A
/// field baz    --(3)--> boom.B
/// ```
#[test]
fn volatility_dependent_on_indirect_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (boom, ..) = enumerated_field(&mut model, r, "boom", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    volatile_field(&mut model, r, "foo", Some(0), requires([[(bar, &[a])]]));

    model[bar].reset = None;
    model[bar].ontological_entitlements = Some(requires([[(baz, &[a])]]));
    model[baz].reset = None;
    model[baz].ontological_entitlements = Some(requires([[(boom, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the reset of `foo`, as (2) and (3) require `boom.B` for `bar` to \
         exist, so the reset state `boom.A` does not satisfy (1)",
    );
}

/// In this model, with two entitlements, `bar` resets to `bar.A`, and `foo` and `baz` both define a reset,
/// demonstrating that validation reports the reset of each field that is initially dynamic as ignored.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// volatile baz --(2)--> bar.A
/// ```
#[test]
fn ignored_resets_upon_existence() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    volatile_field(&mut model, r, "foo", Some(0), requires([[(bar, &[a])]]));
    volatile_field(&mut model, r, "baz", Some(0), requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IgnoredReset.code(),
                "reset of field `foo` is ignored",
            ),
            (
                Structure::IgnoredReset.code(),
                "reset of field `baz` is ignored",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of `foo` and `baz`, as the reset state `bar.A` \
         satisfies (1) and (2)",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "the initial value of a field that may be volatile upon existence is not statically knowable",
        ],
        found: diagnostics[0].notes.iter().map(String::as_str).collect::<Vec<_>>(),
        "expected the diagnostic for the reset of `foo` to note why the reset of a field with modality `volatile \
         store` is ignored",
    );
}

/// In this model, with two entitlements, `bar` resets to `bar.A`, which requires a particular value of the numeric
/// field `foo`, demonstrating that validation considers the entitled values of a numeric field when determining whether
/// the field is initially dynamic.
///
/// ```text
/// volatile foo --(1)--> bar.B
/// bar.A        --(2)--> foo.5
/// ```
#[test]
fn numeric_volatility_upon_existence() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[b])]]));

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[5])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::MissingReset.code(), "field `foo` with modality `volatile store` has no reset")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo`, as `foo` inhabits `foo.5` upon existence, as (2) requires",
    );
}

/// In this model, with two entitlements, `bar` resets to `bar.A`, which requires a state only a volatile `foo` can
/// inhabit, demonstrating that validation reports the entitlement, and not the reset.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// bar.A        --(2)--> foo.B
/// ```
#[test]
fn reset_dependent_on_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, _]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UnresolvableEntitlement.code(),
                "state `B`, required by statewise entitlement `foo.B` imposed by state `bar.A`, is unresolvable",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
         and none for the reset of `bar`, which the diagnostic for (2) covers",
    );
}

/// In this model, with three entitlements, `bar` resets to `bar.A`, which requires a state only a volatile `foo` can
/// inhabit, and `baz` resets to `baz.A`, which requires `bar.B`, demonstrating that validation reports the resets that
/// contradict irrespective of the unresolvable entitlement.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// bar.A        --(2)--> foo.B
/// baz.A        --(3)--> bar.B
/// ```
#[test]
fn simultaneous_resets_with_unresolvable_entitlement() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, _]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, [baz_a, _]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[b])]]));
    model[baz]
        .statewise_entitlements
        .insert(baz_a, requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UnresolvableEntitlement.code(),
                "state `B`, required by statewise entitlement `foo.B` imposed by state `bar.A`, is unresolvable",
            ),
            (
                Structure::UninhabitableReset.code(),
                "resets `bar.A` and `baz.A` cannot be inhabited simultaneously",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, and \
         for the reset states `bar.A` and `baz.A`, as (3) requires `bar.B`",
    );
}

/// In this model, without entitlements, four fields define resets, demonstrating that validation establishes resets
/// only for fields that are initially [static](crate::field#dynamic).
#[test]
fn resets_of_static_fields() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let schema = model.add_schema(schema(None));
    model.add_variant(schema, variant("A", 0));
    model.add_variant(schema, variant("B", 2));

    let fields = [
        ("foo", (3, 0), Store, None, 0x5),
        ("bar", (5, 4), Store, Some(schema), 0x2),
        ("baz", (11, 8), Read, None, 0xf),
        ("qux", (19, 16), VolatileStore, None, 0x3),
    ]
    .map(|(name, domain, modality, schema, reset)| {
        let field = Field {
            access_modality: spanned(modality),
            reset: Some(spanned(reset)),
            ..field(name, domain, schema)
        };

        model.add_field(r, field)
    });

    let (validated, ..) = model.validate();

    similar_asserts::assert_eq!(
        expected: Some([Some(0x5), Some(0x2), None, None]),
        found: validated.map(|validated| fields.map(|field| validated[field].reset.map(|reset| *reset))),
        "expected resets to be established for `foo` and `bar` alone, as `baz` has no state, and hardware may always \
         write to `qux`",
    );
}

/// In this model, with two entitlements, `bar` and `baz` are superpositioned over the same bits, and `foo` resets
/// to `foo.A`, demonstrating that validation establishes resets only for [innate](crate::field#innate) fields.
///
/// ```text
/// field bar --(1)--> foo.A
/// field baz --(2)--> foo.B
/// ```
#[test]
fn resets_of_superpositioned_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    let fields = [("bar", a, 1), ("baz", b, 2)].map(|(name, state, reset)| {
        let field = Field {
            access_modality: spanned(access_modality::Store),
            reset: Some(spanned(reset)),
            ontological_entitlements: Some(requires([[(foo, &[state])]])),
            ..field(name, (5, 4), None)
        };

        model.add_field(r, field)
    });

    let (validated, ..) = model.validate();

    similar_asserts::assert_eq!(
        expected: Some([Some(1), None]),
        found: validated.map(|validated| fields.map(|field| validated[field].reset.map(|reset| *reset))),
        "expected a reset to be established for `bar`, and not for `baz`, as the reset state `foo.A` satisfies (1) \
         but not (2)",
    );
}

/// In this model, with two entitlements, `foo` resets to `foo.A`, and `bar` and `baz` both define the reset `1`,
/// demonstrating that validation establishes no resets for fields that are initially dynamic.
///
/// ```text
/// volatile bar --(1)--> foo.A
/// volatile baz --(2)--> foo.B
/// ```
#[test]
fn resets_of_volatile_fields() {
    use access_modality::VolatileStore;

    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    let fields = [("bar", a), ("baz", b)].map(|(name, state)| {
        let field = Field {
            access_modality: spanned(VolatileStore),
            reset: Some(spanned(1)),
            hardware_affordance_entitlements: Some(requires([[(foo, &[state])]])),
            ..store_field(&model, r, name, 4, None)
        };

        model.add_field(r, field)
    });

    let (validated, ..) = model.validate();

    similar_asserts::assert_eq!(
        expected: Some([None, Some(1)]),
        found: validated.map(|validated| fields.map(|field| validated[field].reset.map(|reset| *reset))),
        "expected a reset to be established for `baz`, and not for `bar`, as the reset state `foo.A` satisfies (1) \
         but not (2)",
    );
}

/// In this model, with one entitlement, `foo` requires a state of its own, so `foo` cannot exist, demonstrating that a
/// validated model does not contain the reset of a field that cannot exist.
///
/// ```text
/// field foo --(1)--> foo.A
/// ```
#[test]
fn reset_of_nonexistent_field() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (validated, ..) = model.validate();

    similar_asserts::assert_eq!(
        expected: Some(None),
        found: validated.map(|validated| validated[foo].reset.map(|reset| *reset)),
        "expected the reset of `foo` to be removed, as (1) can only be satisfied once `foo` exists",
    );
}
