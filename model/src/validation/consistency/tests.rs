use ::diagnostic::{Code, Kind as _};

use crate::{
    Model, Word,
    diagnostic::Structure,
    entitlement::{Space, algebra::NormalPattern, graph::EntitlementGraph},
    field::{Field, FieldId, access_modality},
    tests::{
        enumerated_field, field, pattern, peripheral, register, requires, spanned, store_field,
    },
    validation::tests::{labels, notes, summary, volatile_field},
};

/// In this model, with three entitlements, a pattern of each ontological entitlement space is covered by another
/// pattern of the space, demonstrating that validation reports a covered pattern whether the covering pattern
/// implicates fewer fields, entitles more states, or is equal.
///
/// ```text
/// field foo --(1)--> qux.A | qux.A & bang.B
/// field bar --(2)--> qux.A | qux.{A, B}
/// field baz --(3)--> qux.A | qux.A
/// ```
#[test]
fn covered_patterns() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B", "C"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[foo].ontological_entitlements = Some(spanned(Space {
        patterns: vec![
            spanned(pattern(&[(qux, &[a])])),
            spanned(pattern(&[(qux, &[a]), (bang, &[b])])),
        ],
    }));
    model[bar].ontological_entitlements = Some(requires([[(qux, &[a])], [(qux, &[a, b])]]));
    model[baz].ontological_entitlements = Some(requires([[(qux, &[a])], [(qux, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::CoveredPattern.code(),
                "ontological pattern `qux.A & bang.B` imposed by field `foo` is covered by pattern `qux.A`",
            ),
            (
                Structure::CoveredPattern.code(),
                "ontological pattern `qux.A` imposed by field `bar` is covered by pattern `qux.{A, B}`",
            ),
            (
                Structure::CoveredPattern.code(),
                "ontological pattern `qux.A` imposed by field `baz` is covered by pattern `qux.A`",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `qux.A & bang.B` of (1), as `qux.A` implicates fewer fields, for \
         `qux.A` of (2), as `qux.{{A, B}}` entitles more states, and for only one of the equal patterns of (3)",
    );
}

/// In this model, with four entitlements, `qux` and `bang` each have the states `A` and `B`, demonstrating that
/// validation reports each entitlement whose space is satisfied whichever state the implicated field inhabits.
///
/// ```text
/// field foo  --(1)--> qux.{A, B} & bang.A
/// field bar  --(2)--> qux.A & bang.A | qux.B & bang.A
/// field baz  --(3)--> qux.A | qux.B & bang.A
/// field boom --(4)--> qux.A & bang.A | qux.B & bang.B
/// ```
#[test]
fn extraneous_entitlements() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (boom, ..) = enumerated_field(&mut model, r, "boom", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(qux, &[a, b]), (bang, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([
        [(qux, &[a]), (bang, &[a])],
        [(qux, &[b]), (bang, &[a])],
    ]));
    model[baz].ontological_entitlements = Some(spanned(Space {
        patterns: vec![
            spanned(pattern(&[(qux, &[a])])),
            spanned(pattern(&[(qux, &[b]), (bang, &[a])])),
        ],
    }));
    model[boom].ontological_entitlements = Some(requires([
        [(qux, &[a]), (bang, &[a])],
        [(qux, &[b]), (bang, &[b])],
    ]));

    let extraneous = Structure::ExtraneousEntitlement.code();

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (extraneous, "ontological entitlement `qux.{A, B}` imposed by field `foo` is extraneous"),
            (extraneous, "ontological entitlement `qux.A` imposed by field `bar` is extraneous"),
            (extraneous, "ontological entitlement `qux.B` imposed by field `bar` is extraneous"),
            (extraneous, "ontological entitlement `qux.B` imposed by field `baz` is extraneous"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `qux` of (1), which entitles both of its \
         states, for both entitlements to `qux` of (2), as each pattern entitles the state the other does \
         not, for `qux.B` of (3), as `qux.A` satisfies the space as well, and for no entitlements of (4)",
    );
}

/// In this model, with one entitlement, `bar` has the single state `A`, demonstrating that validation does not
/// report the entitlements to a field with no other states.
///
/// ```text
/// field foo --(1)--> bar.A
/// ```
#[test]
fn single_state_entitlements() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A"]);

    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for the entitlement to `bar.A`, as `bar` has no other states",
    );
}

/// In this model, with two entitlements, the numeric field `baz` has the states `0` to `3`, demonstrating that
/// validation considers the values of a numeric field that no pattern entitles.
///
/// ```text
/// field foo --(1)--> baz.{0, 1} | baz.{2, 3}
/// field bar --(2)--> baz.{0, 1} | baz.2
/// ```
#[test]
fn extraneous_numeric_entitlements() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_register(p, register("s", 0x4));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let baz = model.add_field(
        s,
        Field {
            reset: Some(spanned(0)),
            access_modality: spanned(access_modality::Store),
            ..field("baz", (1, 0), None)
        },
    );

    model[foo].ontological_entitlements = Some(requires([[(baz, &[0, 1])], [(baz, &[2, 3])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[0, 1])], [(baz, &[2])]]));

    let extraneous = Structure::ExtraneousEntitlement.code();

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (extraneous, "ontological entitlement `baz.{0x0, 0x1}` imposed by field `foo` is extraneous"),
            (extraneous, "ontological entitlement `baz.{0x2, 0x3}` imposed by field `foo` is extraneous"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for both entitlements of (1), and none for those of (2), as \
         `baz.0x3` does not satisfy the space",
    );
}

/// In this model, with one entitlement, the affordance entitlement space of `foo` entitles only one state of
/// numeric field `bar`, demonstrating that no extraneous entitlement warning is emitted for an affordance
/// entitlement that other states of the implicated field do not satisfy.
///
/// ```text
/// write foo --(1)--> bar.0x0
/// ```
#[test]
fn numeric_affordance_entitlement() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_register(p, register("s", 0x4));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let bar = model.add_field(
        s,
        Field {
            reset: Some(spanned(0)),
            access_modality: spanned(access_modality::Store),
            ..field("bar", (1, 0), None)
        },
    );

    model[foo].affordance_entitlements = Some(requires([[(bar, &[0])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(diagnostic::Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for (1), as the other states of `bar` do not satisfy the space",
    );
}

/// In this model, with two entitlements, `foo.A` requires `bar.A`, so the pattern `foo.A & bar.B` of the
/// ontological entitlement space of `baz` cannot be satisfied, while its pattern `qux.A` can, demonstrating that
/// validation reports each pattern that cannot be satisfied where its space applies.
///
/// ```text
/// foo.A     --(1)--> bar.A
/// field baz --(2)--> foo.A & bar.B | qux.A
/// ```
#[test]
fn unsatisfiable_patterns() {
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
    model[baz].ontological_entitlements = Some(spanned(Space {
        patterns: vec![
            spanned(pattern(&[(foo, &[a]), (bar, &[b])])),
            spanned(pattern(&[(qux, &[a])])),
        ],
    }));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnsatisfiablePattern.code(),
            "ontological pattern `foo.A & bar.B` imposed by field `baz` cannot be satisfied",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the pattern `foo.A & bar.B`, as (1) requires `bar.A`, and none \
         for `qux.A`",
    );
}

/// In this model, with four entitlements, the only pattern of the ontological entitlement spaces of field `baz`
/// and of peripheral `q` cannot be satisfied, demonstrating that validation reports what the imposing item cannot
/// do in place of its patterns, and does not validate the fields of a peripheral that cannot exist.
///
/// ```text
/// foo.A        --(1)--> bar.A
/// field baz    --(2)--> foo.A & bar.B
/// peripheral q --(3)--> foo.A & bar.B
/// field qux    --(4)--> foo.A & bar.B
/// ```
///
/// The peripheral `q` encloses `qux`.
#[test]
fn unrealizable_items() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, s, "qux", ["A", "B"]);

    let unsatisfiable = || requires([[(foo, &[a]), (bar, &[b])]]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[baz].reset = None;
    model[baz].ontological_entitlements = Some(unsatisfiable());
    model[q].ontological_entitlements = Some(unsatisfiable());
    model[qux].ontological_entitlements = Some(unsatisfiable());

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::UnrealizableItem.code(), "field `baz` cannot exist"),
            (Structure::UnrealizableItem.code(), "peripheral `q` cannot exist"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `baz` and `q`, as (1) prevents (2) and (3) from being satisfied, \
         and none for `qux`, which `q` encloses",
    );
}

/// In this model, with two entitlements, peripheral `p` requires a state of a field it encloses, and `foo` requires one
/// of its own states, demonstrating that validation reports items that cannot exist as their patterns are circular,
/// and notes the fields whose states depend on them.
///
/// ```text
/// peripheral p --(1)--> baz.A
/// field foo    --(2)--> foo.A
/// ```
///
/// The peripheral `p` encloses `baz`, but not `foo`.
#[test]
fn circular_patterns() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, s, "foo", ["A", "B"]);

    model[p].ontological_entitlements = Some(requires([[(baz, &[a])]]));
    model[foo].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::UnrealizableItem.code(), "peripheral `p` cannot exist"),
            (Structure::UnrealizableItem.code(), "field `foo` cannot exist"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `p` and `foo`, as (1) and (2) can only be satisfied once they exist",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "only states of foreign fields can establish the existence of a peripheral",
            "peripheral `p` requires a state of field `baz`, which can only be inhabited once peripheral `p` exists",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `p` to note that the state (1) requires depends on `p`",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "only states of other fields can establish the existence of a field",
            "field `foo` requires a state of field `foo`, which can only be inhabited once field `foo` exists",
        ],
        found: notes(&diagnostics[1]),
        "expected the diagnostic for `foo` to note that the state (2) requires depends on `foo`",
    );
}

/// In this model, with two entitlements, peripherals `p` and `q` are mutually dependent, demonstrating that a pattern
/// may be circular through the existence of other peripherals.
///
/// ```text
/// peripheral p --(1)--> bar.A
/// peripheral q --(2)--> foo.A
/// ```
///
/// The peripheral `p` encloses `foo`, and `q` encloses `bar`.
#[test]
fn mutually_dependent_peripherals() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, s, "bar", ["A", "B"]);

    model[p].ontological_entitlements = Some(requires([[(bar, &[a])]]));
    model[q].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::UnrealizableItem.code(), "peripheral `p` cannot exist"),
            (Structure::UnrealizableItem.code(), "peripheral `q` cannot exist"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `p` and `q`, as (1) and (2) each require the other peripheral to \
         exist first",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "only states of foreign fields can establish the existence of a peripheral",
            "peripheral `p` requires a state of field `foo`, which can only be inhabited once peripheral `p` exists",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `p` to note that (1) requires `foo`, which `p` encloses, by (2)",
    );
}

/// In this model, with one entitlement, `foo.B` can only sustain the enclosing peripheral `p`, whose existence `bar.B`
/// can establish, demonstrating that validation reports only the circular pattern when another pattern can
/// establish the existence of the item.
///
/// ```text
/// peripheral p --(1)--> bar.B | foo.B
/// ```
///
/// The peripheral `p` encloses `foo`, but not `bar`.
#[test]
fn self_sustaining_peripherals() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, s, "bar", ["A", "B"]);

    model[p].ontological_entitlements = Some(requires([[(bar, &[b])], [(foo, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::CircularPattern.code(),
            "ontological pattern `foo.B` imposed by peripheral `p` requires `p` to already exist",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo.B`, and none for `p`, as `bar.B` satisfies (1) before `p` exists",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "only states of foreign fields can establish the existence of a peripheral",
            "pattern `foo.B` requires a state of field `foo`, which can only be inhabited once peripheral `p` exists",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `foo.B` to note that `foo` depends on `p`",
    );
}

/// In this model, `foo_1` requires a state of `foo_0`, along with a state of either `bar_1` or `baz_1`, `foo_2`
/// requires the same of `foo_1`, `bar_2`, and `baz_2`, and so on, demonstrating that validation does not consider each
/// combination of the alternative patterns, the number of which doubles with each field.
///
/// ```text
/// field foo_n --(n)--> foo_(n - 1).A & bar_n.A | foo_(n - 1).A & baz_n.A
/// ```
#[test]
fn nested_alternative_patterns() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let (mut previous, ..) = enumerated_field(&mut model, r, "foo_0", ["A", "B"]);

    for n in 1..=32 {
        let r = model.add_register(p, register(&format!("r_{n}"), n * 4));

        let (foo, ..) = enumerated_field(&mut model, r, &format!("foo_{n}"), ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, &format!("bar_{n}"), ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, &format!("baz_{n}"), ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([
            [(previous, &[a]), (bar, &[a])],
            [(previous, &[a]), (baz, &[a])],
        ]));
        previous = foo;
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted, as the resets satisfy the existence condition of each field",
    );
}

/// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.A`, while `foo.B` requires
/// `bar.B`, demonstrating that validation reports a state whose statewise entitlement space cannot be satisfied
/// together with the state.
///
/// ```text
/// field foo --(1)--> bar.A
/// foo.B     --(2)--> bar.B
/// ```
#[test]
fn uninhabitable_states() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [.., foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_b, requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UninhabitableState.code(), "state `foo.B` cannot be inhabited")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo.B`, as (1) and (2) require different states of `bar`",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "ontological entitlement space of field `foo` contradicts statewise entitlement space of state `foo.B`",
            "a field may inhabit a state only when the statewise entitlement space of the state is satisfied",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `foo.B` to note that (1) contradicts (2)",
    );
}

/// In this model, with three entitlements, `foo` resides within peripheral `q`, which exists only while `baz`
/// inhabits `baz.B`, demonstrating that validation attributes the contradiction to the ontological entitlement space
/// that contradicts the state.
///
/// ```text
/// peripheral q --(1)--> baz.B
/// field foo    --(2)--> bang.B
/// foo.A        --(3)--> baz.A
/// ```
///
/// Field `bang` resides within `q` as well, and resets to `bang.B`. Entitlement (3) is then replaced by `bang.A`.
#[test]
fn uninhabitable_states_within_peripherals() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x4));
    let s = model.add_register(q, register("s", 0x0));

    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, s, "bang", ["A", "B"]);
    let (foo, [foo_a, ..]) = enumerated_field(&mut model, s, "foo", ["A", "B"]);

    model[bang].reset = Some(spanned(b));
    model[q].ontological_entitlements = Some(requires([[(baz, &[b])]]));
    model[foo].ontological_entitlements = Some(requires([[(bang, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(baz, &[a])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: vec![
            "ontological entitlement space of peripheral `q` contradicts statewise entitlement space of state `foo.A`",
            "a field may inhabit a state only when the statewise entitlement space of the state is satisfied",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `foo.A` to note that (1) contradicts (3), and not to implicate (2)",
    );

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bang, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            "ontological entitlement space of field `foo` contradicts statewise entitlement space of state `foo.A`",
            "a field may inhabit a state only when the statewise entitlement space of the state is satisfied",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for `foo.A` to note that (2) contradicts `bang.A`, and not to implicate (1)",
    );
}

/// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, while the affordance
/// entitlement space (2) of `foo` requires `bar.A`, demonstrating that validation reports a field that cannot be
/// written.
///
/// ```text
/// field foo --(1)--> bar.B
/// ```
#[test]
fn unwritable_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].reset = None;
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo].affordance_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UnwritableField.code(), "field `foo` cannot be written")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo`, as (1) and (2) require different states of `bar`",
    );
}

/// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, while `foo` is volatile
/// only when `bar` inhabits `bar.A`, demonstrating that validation reports a field with modality `VolatileStore`
/// that cannot be volatile.
///
/// ```text
/// field foo    --(1)--> bar.B
/// volatile foo --(2)--> bar.A
/// ```
#[test]
fn unused_volatility() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].reset = None;
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UnusedVolatility.code(), "field `foo` cannot be volatile")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo`, as (1) and (2) require different states of `bar`",
    );
}

/// In this model, with four entitlements, `foo` exists only while it is volatile, demonstrating that validation
/// reports an ontological entitlement to a state of `foo`, as the state is not statically knowable, and accepts a
/// field whose volatility depends on that state.
///
/// ```text
/// field foo    --(1)--> qux.A
/// volatile foo --(2)--> qux.A
/// field bar    --(3)--> foo.A
/// volatile baz --(4)--> foo.A
/// ```
#[test]
fn always_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    volatile_field(&mut model, r, "baz", Some(0), requires([[(foo, &[a])]]));

    model[qux].reset = Some(spanned(b));
    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].reset = None;
    model[foo].ontological_entitlements = Some(requires([[(qux, &[a])]]));
    model[foo].hardware_affordance_entitlements = Some(requires([[(qux, &[a])]]));
    model[bar].reset = None;
    model[bar].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnresolvableEntitlement.code(),
            "state `A`, required by ontological entitlement `foo.A` imposed by field `bar`, is unresolvable",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (3), as `qux.A` satisfies both (1) and (2), so `foo` cannot \
         statically inhabit `foo.A`, and none for (4), as `foo` may satisfy (4) while dynamic",
    );
}

/// In this model, with three entitlements, `foo` omits its hardware affordance entitlement space, as with a counter
/// that is always running, demonstrating that validation accepts a field whose volatility depends on a state of
/// `foo`, and considers that field to be volatile whenever it exists as well.
///
/// ```text
/// volatile bar --(1)--> foo.0
/// field baz    --(2)--> foo.0
/// field qux    --(3)--> bar.0
/// ```
#[test]
fn omitted_hardware_affordance() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let foo = model.add_field(
        r,
        Field {
            access_modality: spanned(access_modality::VolatileStore),
            reset: None,
            ..store_field(&model, r, "foo", 4, None)
        },
    );
    let bar = volatile_field(&mut model, r, "bar", None, requires([[(foo, &[0])]]));

    let (.., diagnostics) = model.clone().validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `bar`, as `foo` may satisfy (1) while dynamic",
    );

    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[baz].reset = None;
    model[baz].ontological_entitlements = Some(requires([[(foo, &[0])]]));
    model[qux].reset = None;
    model[qux].ontological_entitlements = Some(requires([[(bar, &[0])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UnresolvableEntitlement.code(),
                "state `0x0`, required by ontological entitlement `foo.0x0` imposed by field `baz`, is unresolvable",
            ),
            (
                Structure::UnresolvableEntitlement.code(),
                "state `0x0`, required by ontological entitlement `bar.0x0` imposed by field `qux`, is unresolvable",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2) and (3), as `foo` is always dynamic, and `foo` may always \
         satisfy (1), so neither `foo.0` nor `bar.0` can be statically inhabited",
    );
}

/// In this model, with three entitlements, `foo` is volatile in each state of `bar`, demonstrating that validation
/// considers a field to be volatile whenever it exists when its hardware affordance entitlement space is satisfied
/// in all circumstances, as though the field omitted the space.
///
/// ```text
/// volatile foo --(1)--> bar.A
///        |
///        | or
///        v
///       (2)
///        |
///        v
///      bar.B
///
/// field baz    --(3)--> foo.A
/// ```
#[test]
fn unconditional_hardware_affordance() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])], [(bar, &[b])]]));
    model[baz].reset = None;
    model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::ExtraneousEntitlement.code(),
                "hardware affordance entitlement `bar.A` imposed by field `foo` is extraneous",
            ),
            (
                Structure::ExtraneousEntitlement.code(),
                "hardware affordance entitlement `bar.B` imposed by field `foo` is extraneous",
            ),
            (
                Structure::UnresolvableEntitlement.code(),
                "state `A`, required by ontological entitlement `foo.A` imposed by field `baz`, is unresolvable",
            ),
            (
                Structure::IgnoredReset.code(),
                "reset of field `foo` is ignored",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `foo` and for (3), as `bar` satisfies either (1) or \
         (2) in each of its states, so `foo` is always volatile, and for (1) and (2), as neither affects whether \
         `foo` is volatile",
    );
}

/// In this model, with two entitlements, `foo` omits its hardware affordance entitlement space, and `bar` is
/// volatile only in circumstances where `bar` cannot exist, demonstrating that validation attributes the
/// contradiction to the space, as hardware affordance entitlements may require states of dynamic fields.
///
/// ```text
/// field bar    --(1)--> baz.B
/// volatile bar --(2)--> foo.0 & baz.A
/// ```
#[test]
fn contradictory_volatility_dependent_on_dynamic_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let foo = model.add_field(
        r,
        Field {
            access_modality: spanned(access_modality::VolatileStore),
            reset: None,
            ..store_field(&model, r, "foo", 4, None)
        },
    );
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let bar = volatile_field(
        &mut model,
        r,
        "bar",
        Some(0),
        requires([[(foo, &[0]), (baz, &[a])]]),
    );

    model[bar].reset = None;
    model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UnusedVolatility.code(), "field `bar` cannot be volatile")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `bar`, as (1) and (2) require different states of `baz`, and none \
         for the entitlement to `foo.0`, as `foo` may satisfy it while dynamic",
    );
}

/// In this model, with one entitlement, `foo` resets to `foo.A`, and is volatile only while it inhabits `foo.B`, as
/// with an enable bit that hardware clears, demonstrating that validation accepts a field whose volatility depends
/// on its own state.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// ```
#[test]
fn self_imposed_volatility() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `foo`, as `foo` may inhabit the value `B`, satisfying (1)",
    );
}

/// In this model, with two entitlements, `foo` and `bar` are volatile only while `foo` inhabits `foo.B`, as with a
/// counter and the enable bit of the counter, demonstrating that validation accepts a field whose volatility
/// depends on the value of another volatile field.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// volatile bar --(2)--> foo.B
/// ```
#[test]
fn volatility_dependent_on_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    volatile_field(&mut model, r, "bar", Some(0), requires([[(foo, &[b])]]));

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `bar`, as `foo` may inhabit the value `B`, satisfying (2), \
         though (1) makes `foo` volatile",
    );
}

/// In this model, with two entitlements, `bar` is volatile only while `foo` inhabits `foo.B` and `baz` inhabits
/// `baz.A`, in which case `foo` is volatile as well, demonstrating that validation accepts fields that are volatile
/// simultaneously, though neither field imposes an entitlement implicating itself.
///
/// ```text
/// volatile foo --(1)--> baz.A
/// volatile bar --(2)--> foo.B & baz.A
/// ```
#[test]
fn simultaneous_volatility() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    volatile_field(
        &mut model,
        r,
        "bar",
        Some(0),
        requires([[(foo, &[b]), (baz, &[a])]]),
    );

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(baz, &[a])]]));
    model[baz].reset = Some(spanned(b));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for `bar`, as `foo` may inhabit the value `B` while `baz` \
         inhabits `baz.A`, satisfying (2), though (1) then makes `foo` volatile",
    );
}

/// In this model, with two entitlements, `bar` exists only when `foo` inhabits `foo.B`, in which case `foo` is
/// volatile, demonstrating that validation reports an ontological entitlement that only a dynamic field can
/// satisfy.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// field bar    --(2)--> foo.B
/// ```
#[test]
fn existence_dependent_on_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[bar].reset = None;
    model[bar].ontological_entitlements = Some(requires([[(foo, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnresolvableEntitlement.code(),
            "state `B`, required by ontological entitlement `foo.B` imposed by field `bar`, is unresolvable",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
         so `foo.B` is not statically knowable",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "a field inhabits a value rather than a state while hardware may write to the field",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic to note that `foo` inhabits no state while volatile",
    );
}

/// In this model, with three entitlements, `bar` exists when `foo` inhabits `foo.B`, in which case `foo` is
/// volatile, or when `baz` inhabits `baz.A`, demonstrating that validation reports an entitlement that only a
/// dynamic field can satisfy when another pattern of the space can be satisfied.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// field bar    --(2)--> foo.B
///        |
///        | or
///        v
///       (3)
///        |
///        v
///      baz.A
/// ```
#[test]
fn existence_partially_dependent_on_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[bar].ontological_entitlements = Some(requires([[(foo, &[b])], [(baz, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnresolvableEntitlement.code(),
            "state `B`, required by ontological entitlement `foo.B` imposed by field `bar`, is unresolvable",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
         and none for `bar`, as `baz.A` satisfies (3)",
    );
}

/// In this model, with three entitlements, `foo` is volatile whenever it inhabits the value `B`, as with an enable
/// bit that hardware clears, demonstrating that validation reports each statewise entitlement imposed by a state
/// that can only be inhabited as a value, and none imposed by the other states of the field.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// foo.A        --(2)--> bar.A
/// foo.B        --(3)--> bar.A & baz.A
/// ```
#[test]
fn ignored_statewise_entitlements() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_b, requires([[(bar, &[a]), (baz, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IgnoredEntitlement.code(),
                "statewise entitlement `bar.A`, imposed by state `foo.B`, is ignored",
            ),
            (
                Structure::IgnoredEntitlement.code(),
                "statewise entitlement `baz.A`, imposed by state `foo.B`, is ignored",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for each entitlement of (3), as (1) makes `foo` volatile whenever \
         `foo` inhabits the value `B`, and none for (2), as `foo` is static while `foo` inhabits `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "a field inhabits a value rather than a state while hardware may write to the field",
            "only states can impose statewise entitlements",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic to note that `foo` inhabits no state while volatile, so (3) is not imposed",
    );
}

/// In this model, with one entitlement, `foo` omits its hardware affordance entitlement space, demonstrating that
/// the statewise entitlements of a field that is always volatile are ignored.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
#[test]
fn ignored_statewise_entitlements_of_always_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].reset = None;
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredEntitlement.code(),
            "statewise entitlement `bar.A`, imposed by state `foo.A`, is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (1), as `foo` is always volatile",
    );
}

/// In this model, with two entitlements, `foo` is volatile whenever it inhabits the value `B`, and `foo.B` contradicts
/// its own requirement, demonstrating that the statewise entitlements of a state are ignored irrespective of whether
/// they can be satisfied.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// foo.B        --(2)--> foo.A
/// ```
#[test]
fn ignored_contradictory_statewise_entitlements() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [_, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_b, requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::IgnoredEntitlement.code(),
            "statewise entitlement `foo.A`, imposed by state `foo.B`, is ignored",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile whenever `foo` inhabits the \
         value `B`",
    );
}

/// In this model, with four entitlements, the statewise entitlements of each state `B` are ignored only while those of
/// the other are not, demonstrating that validation ignores only the entitlements of the first of them, as noted by
/// the diagnostic.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// foo.B        --(2)--> bar.A
/// volatile bar --(3)--> foo.A
/// bar.B        --(4)--> foo.A
/// ```
#[test]
fn mutually_ignored_statewise_entitlements() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [_, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    for (field, b, other) in [(foo, foo_b, bar), (bar, bar_b, foo)] {
        model[field].access_modality = spanned(access_modality::VolatileStore);
        model[field].hardware_affordance_entitlements = Some(requires([[(other, &[a])]]));
        model[field]
            .statewise_entitlements
            .insert(b, requires([[(other, &[a])]]));
        model[field].reset = None;
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::IgnoredEntitlement.code(),
                "statewise entitlement `bar.A`, imposed by state `foo.B`, is ignored",
            ),
            (
                Structure::UnresolvableEntitlement.code(),
                "state `A`, required by statewise entitlement `foo.A` imposed by state `bar.B`, is unresolvable",
            ),
        ],
        found: summary(&diagnostics),
        "expected (2) to be ignored, as (1) and (4) leave `foo` able to inhabit the value `B` only while volatile, and \
         (4) not to be ignored once (2) is, requiring `foo.A`, which makes `bar` volatile by (3)",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            "a field inhabits a value rather than a state while hardware may write to the field",
            "only states can impose statewise entitlements",
            "statewise entitlements imposed by state `bar.B` would be ignored if those imposed by state `foo.B` were \
             not",
        ],
        found: notes(&diagnostics[0]),
        "expected the diagnostic for (2) to note that (4) would be ignored if (2) were not",
    );
}

/// In this model, with three entitlements, `foo` may be volatile while it inhabits the value `B`, but `foo.B`
/// requires a state of `bar` that requires `foo.A`, demonstrating that the statewise entitlements of a state are
/// not ignored when the field could inhabit the state without them.
///
/// ```text
/// volatile foo --(1)--> baz.B
/// foo.B        --(2)--> bar.B
/// bar.B        --(3)--> foo.A
/// ```
#[test]
fn contradictory_state_of_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [_, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(baz, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_b, requires([[(bar, &[b])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UninhabitableState.code(),
            "state `foo.B` cannot be inhabited",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo.B`, as (2) contradicts (3), and `foo` could inhabit `foo.B` \
         without (2) while `baz` inhabits `baz.A`",
    );
}

/// In this model, with four entitlements, `foo` exists only while it inhabits `foo.A`, demonstrating that the
/// statewise entitlements of a state are not ignored when the field cannot inhabit the corresponding value while
/// volatile either.
///
/// ```text
/// field foo    --(1)--> bar.B
/// bar.B        --(2)--> foo.A
/// volatile foo --(3)--> baz.B
/// foo.B        --(4)--> baz.A
/// ```
#[test]
fn contradictory_value_of_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [_, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].reset = None;
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo].hardware_affordance_entitlements = Some(requires([[(baz, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_b, requires([[(baz, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(foo, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::UnusedVolatility.code(), "field `foo` cannot be volatile"),
            (Structure::UninhabitableState.code(), "state `foo.B` cannot be inhabited"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for `foo` and `foo.B`, as `foo` exists only when `bar.B` satisfies \
         (1), which requires the state `foo.A` by (2)",
    );
}

/// In this model, with three entitlements, `foo` is volatile only while `bar` inhabits `bar.B`, which requires a
/// state of `baz`, while `bang` inhabits `bang.B`, which makes `baz` volatile, demonstrating that the requirements
/// of the states that satisfy a hardware affordance entitlement space are themselves satisfied only by states.
///
/// ```text
/// volatile foo --(1)--> bar.B & bang.B
/// bar.B        --(2)--> baz.B
/// volatile baz --(3)--> bang.B
/// ```
#[test]
fn volatility_dependent_on_static_fields() {
    let mut model = Model::new(spanned(4));
    let b = 1;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b]), (bang, &[b])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(baz, &[b])]]));
    model[baz].access_modality = spanned(access_modality::VolatileStore);
    model[baz].hardware_affordance_entitlements = Some(requires([[(bang, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::UnusedVolatility.code(), "field `foo` cannot be volatile")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for (1), as `bar.B` requires the state `baz.B` by (2), but \
         `bang.B` makes `baz` volatile by (3)",
    );
}

/// In this model, with three entitlements, `baz` exists only when `foo` inhabits `foo.A` and `bang` inhabits
/// `bang.B`, which makes `bar` volatile, and `foo` volatile in turn, demonstrating that validation reports only the
/// entitlement of a pattern implicating a field that other volatile fields may make volatile.
///
/// ```text
/// field baz    --(1)--> foo.A & bang.B
/// volatile bar --(2)--> bang.B
/// volatile foo --(3)--> bar.B
/// ```
#[test]
fn existence_dependent_on_possibly_volatile_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

    model[baz].reset = None;
    model[baz].ontological_entitlements = Some(requires([[(foo, &[a]), (bang, &[b])]]));
    model[bar].access_modality = spanned(access_modality::VolatileStore);
    model[bar].hardware_affordance_entitlements = Some(requires([[(bang, &[b])]]));
    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnresolvableEntitlement.code(),
            "state `A`, required by ontological entitlement `foo.A` imposed by field `baz`, is unresolvable",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the entitlement to `foo.A` of (1), as `bang.B` makes `bar` \
         volatile by (2), so `bar` may inhabit the value `B`, making `foo` volatile by (3), and none for \
         the entitlement to `bang.B`, as `bang` is static",
    );
}

/// In this model, with two entitlements, `foo` exists only when `baz` inhabits `baz.A`, and `bar` only when `baz`
/// inhabits `baz.B`, as superpositioned fields do, demonstrating that the search finds the two fields cannot
/// coexist, while each can exist on its own.
///
/// ```text
/// field foo --(1)--> baz.A
/// field bar --(2)--> baz.B
/// ```
#[test]
fn superpositioned_fields() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));

    let graph = EntitlementGraph::new(model);
    let satisfiable = |entitlements: &[(FieldId, &[Word])]| {
        NormalPattern::from(&pattern(entitlements)).satisfiable(&graph)
    };

    similar_asserts::assert_eq!(
        expected: false,
        found: satisfiable(&[(foo, &[a]), (bar, &[a])]),
        "expected the search not to satisfy `foo.A & bar.A`, as (1) requires `baz.A` and (2) requires `baz.B`",
    );

    similar_asserts::assert_eq!(
        expected: true,
        found: satisfiable(&[(foo, &[a]), (baz, &[a])]),
        "expected the search to satisfy `foo.A & baz.A`, as `baz.A` satisfies (1)",
    );

    similar_asserts::assert_eq!(
        expected: true,
        found: satisfiable(&[(bar, &[a]), (baz, &[b])]),
        "expected the search to satisfy `bar.A & baz.B`, as `baz.B` satisfies (2)",
    );
}

/// In this model, with three entitlements, `foo` overlaps both `bar` and `bang`, but the ontological entitlement
/// spaces of `foo` and `bar` contradict, demonstrating that no overlap error is emitted for fields that are
/// superpositioned.
///
/// ```text
/// field foo  --(1)--> baz.A
/// field bar  --(2)--> baz.B
/// field bang --(3)--> baz.A
/// ```
#[test]
fn superpositioned_overlaps() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_register(p, register("s", 0x4));

    let foo = model.add_field(r, field("foo", (1, 0), None));
    let bar = model.add_field(r, field("bar", (0, 0), None));
    let bang = model.add_field(r, field("bang", (1, 1), None));
    let (baz, ..) = enumerated_field(&mut model, s, "baz", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));
    model[bang].ontological_entitlements = Some(requires([[(baz, &[a])]]));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::FieldOverlap.code(), "fields `foo` and `bang` overlap, occupying bits `1:1`")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the overlap of `foo` and `bang` alone, as (1) and (3) can be \
         satisfied simultaneously, while (1) and (2) contradict",
    );

    similar_asserts::assert_eq!(
        expected: (
            vec![
                "`foo` placed here",
                "`bang` placed here",
                "ontological entitlement space of `foo`",
                "ontological entitlement space of `bang`",
            ],
            vec!["overlapping fields have non-trivial intersecting ontological entitlement spaces"],
        ),
        found: (
            labels(&diagnostics[0]),
            diagnostics[0].notes.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        "expected the overlap diagnostic of `foo` and `bang` to label the ontological entitlement spaces of both \
         fields, and to note their intersection, as (1) and (3) can be satisfied simultaneously",
    );
}
