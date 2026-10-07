mod coerced_by_entitlements;
mod coerced_by_schema;

use super::*;

/// In this model, with three entitlements, assigning the queried states incurs three requirements, each
/// with a single satisfying candidate, demonstrating that the search discharges obligations in adoption
/// order when obligations are equally constrained.
///
/// ```text
/// foo.A --(1)--> qux.A
/// bar.A --(2)--> bang.A
/// baz.A --(3)--> boom.A
/// ```
///
/// The search for `foo.A & bar.A & baz.A`:
///
/// ```text
/// obligation             step    valuation                                     obligations
///                        start   {}                                            [foo.A & bar.A & baz.A]
/// foo.A & bar.A & baz.A  extend  {foo.A, bar.A, baz.A}                         [(1), (2), (3)]
/// (1)                    extend  {foo.A, bar.A, baz.A, qux.A}                  [(2), (3)]
/// (2)                    extend  {foo.A, bar.A, baz.A, qux.A, bang.A}          [(3)]
/// (3)                    extend  {foo.A, bar.A, baz.A, qux.A, bang.A, boom.A}  []
///                        finish  {foo.A, bar.A, baz.A, qux.A, bang.A, boom.A}
/// ```
#[test]
fn obligation_order() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, [baz_a, ..]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (boom, ..) = enumerated_field(&mut model, r, "boom", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(qux, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(bang, &[a])]]));
    model[baz]
        .statewise_entitlements
        .insert(baz_a, requires([[(boom, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[a]), (baz, &[a])])]);
    let foo_requirement = NormalSpace::new([normal([(qux, &[a])])]);
    let bar_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let baz_requirement = NormalSpace::new([normal([(boom, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.A & baz.A` to start with the empty valuation, with `foo.A & \
         bar.A & baz.A` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, a), (baz, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.A & baz.A`, the single satisfying candidate \
         of obligation `foo.A & bar.A & baz.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a), (baz, a)].into(),
            obligations: vec![Static(&foo_requirement), Static(&bar_requirement), Static(&baz_requirement)],
        }),
        found: active(&search),
        "expected (1), (2), and (3), the requirements incurred by `foo.A`, `bar.A`, and `baz.A`, to become \
         the obligations of the branch, in the order the fields were added to the model",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&foo_requirement),
            candidate: [(qux, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `qux.A`, the single satisfying candidate of obligation \
         (1), the first of the equally constrained obligations",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a), (baz, a), (qux, a)].into(),
            obligations: vec![Static(&bar_requirement), Static(&baz_requirement)],
        }),
        found: active(&search),
        "expected (2) and (3) to remain the obligations of the branch, in the order they were adopted",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&bar_requirement),
            candidate: [(bang, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.A`, the single satisfying candidate of obligation \
         (2), the first of the equally constrained obligations",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a), (baz, a), (qux, a), (bang, a)].into(),
            obligations: vec![Static(&baz_requirement)],
        }),
        found: active(&search),
        "expected (3) to be the only remaining obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&baz_requirement),
            candidate: [(boom, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `boom.A`, the single satisfying candidate of obligation \
         (3)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a), (baz, a), (qux, a), (bang, a), (boom, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `boom.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish(
            [(foo, a), (bar, a), (baz, a), (qux, a), (bang, a), (boom, a)].into(),
        )),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}
