mod steps;

use super::{Validation, exhaustive_spaces};
use crate::{
    Model, Word,
    entitlement::{
        algebra::{NormalPattern, NormalSpace},
        graph::EntitlementGraph,
    },
    field::{FieldId, access_modality},
    tests::{enumerated_field, pattern, peripheral, register, requires, spanned, store_field},
};

/// In this model, with one entitlement, pairs of patterns contradict trivially, through a requirement, and not at
/// all, demonstrating that two patterns contradict exactly when they have no intersection, or when their
/// intersection cannot be satisfied.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
#[test]
fn contradictions() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let contradicting = |intersection: Option<NormalPattern>| {
        intersection.is_none_or(|intersection| !intersection.satisfiable(&validation))
    };

    similar_asserts::assert_eq!(
        expected: contradicting(None),
        found: normal([(bar, &[a])]).contradicts(&normal([(bar, &[b])]), &validation),
        "expected `bar.A` and `bar.B` to contradict, as they have no intersection",
    );

    similar_asserts::assert_eq!(
        expected: contradicting(Some(normal([(foo, &[a]), (bar, &[b])]))),
        found: normal([(foo, &[a])]).contradicts(&normal([(bar, &[b])]), &validation),
        "expected `foo.A` and `bar.B` to contradict exactly when the search cannot satisfy their intersection, \
         `foo.A & bar.B`, which (1) prevents",
    );

    similar_asserts::assert_eq!(
        expected: contradicting(Some(normal([(foo, &[a]), (bar, &[a])]))),
        found: normal([(foo, &[a])]).contradicts(&normal([(bar, &[a])]), &validation),
        "expected `foo.A` and `bar.A` to contradict exactly when the search cannot satisfy their intersection, \
         `foo.A & bar.A`",
    );
}

/// In this model, with two entitlements, each state of `foo` imposes an entitlement or is entitled by one, while
/// `bar.B` and the single state of `baz` are vacuous, demonstrating that only fields with no vacuous states are given
/// an exhaustive space.
///
/// ```text
/// foo.A     --(1)--> bar.A
/// field baz --(2)--> foo.B
/// ```
#[test]
fn enumerated_exhaustive_spaces() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["X"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[baz].ontological_entitlements = Some(requires([[(foo, &[b])]]));

    let spaces = exhaustive_spaces(&model, &EntitlementGraph::new(&model));

    similar_asserts::assert_eq!(
        expected: Some(&NormalSpace::new([normal([(foo, &[a, b])])])),
        found: spaces.get(&foo),
        "expected the exhaustive space of `foo` to entitle each of its states, as `foo.A` imposes (1), and (2) \
         entitles `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: spaces.get(&bar),
        "expected no exhaustive space to be derived for `bar`, as `bar.B` is vacuous",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: spaces.get(&baz),
        "expected no exhaustive space to be derived for `baz`, as its single state is vacuous",
    );
}

/// In this model, with one entitlement, each value of the one-bit `foo` is entitled by (1), while the four-bit `bar`
/// has values no entitlement entitles, demonstrating that a numeric field is given an exhaustive space only when an
/// entitlement entitles each of its values, since numeric values cannot impose entitlements. (*See
/// [statewise entitlements](crate::entitlement#statewise)*)
///
/// ```text
/// field baz --(1)--> foo.{0, 1} & bar.5
/// ```
#[test]
fn numeric_exhaustive_spaces() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let foo = model.add_field(r, store_field(&model, r, "foo", 1, None));
    let bar = model.add_field(r, store_field(&model, r, "bar", 4, None));
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["X"]);

    model[baz].ontological_entitlements = Some(requires([[(foo, &[0, 1]), (bar, &[5])]]));

    let spaces = exhaustive_spaces(&model, &EntitlementGraph::new(&model));

    similar_asserts::assert_eq!(
        expected: Some(&NormalSpace::new([normal([(foo, &[0, 1])])])),
        found: spaces.get(&foo),
        "expected the exhaustive space of `foo` to entitle each of its values, as (1) entitles each value of the \
         one-bit field",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: spaces.get(&bar),
        "expected no exhaustive space to be derived for `bar`, as (1) entitles only `bar.5`, leaving the other values \
         vacuous",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: spaces.get(&baz),
        "expected no exhaustive space to be derived for `baz`, as its single state is vacuous",
    );
}

/// In this model, with three entitlements, `foo` is volatile when the valuation assigns `bar.B`, demonstrating that
/// the exhaustive space of a field with modality `VolatileStore` contains the patterns under which the field is
/// volatile, as the alternative to the field inhabiting a state.
///
/// ```text
/// volatile foo --(1)--> bar.B
/// foo.X        --(2)--> baz.A
/// bar.A        --(3)--> baz.A
/// ```
#[test]
fn volatile_exhaustive_spaces() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];
    let x = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_x]) = enumerated_field(&mut model, r, "foo", ["X"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_x, requires([[(baz, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(baz, &[a])]]));

    let spaces = exhaustive_spaces(&model, &EntitlementGraph::new(&model));

    similar_asserts::assert_eq!(
        expected: Some(&NormalSpace::new([normal([(foo, &[x])]), normal([(bar, &[b])])])),
        found: spaces.get(&foo),
        "expected the exhaustive space of `foo` to entitle `foo.X` or contain the pattern of (1), as `foo.X` imposes \
         (2), and by (1) `foo` may be volatile in place of inhabiting a state",
    );

    similar_asserts::assert_eq!(
        expected: Some(&NormalSpace::new([normal([(bar, &[a, b])])])),
        found: spaces.get(&bar),
        "expected the exhaustive space of `bar` to entitle each of its states, as `bar.A` imposes (3), and (1) \
         entitles `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: spaces.get(&baz),
        "expected no exhaustive space to be derived for `baz`, as `baz.B` is vacuous",
    );
}

/// Create a pattern in normal form, implicating each provided field and entitling the states paired with the field.
fn normal<const N: usize>(entitlements: [(FieldId, &[Word]); N]) -> NormalPattern {
    NormalPattern::from(&pattern(&entitlements))
}
