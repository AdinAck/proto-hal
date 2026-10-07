use super::*;

/// In this model, with two entitlements, `bar` has no vacuous states, as (1) entitles `bar.A` and
/// `bar.B` imposes (2), but `bar` imposes no entitlements implicating `foo`, so `bar` is not relevant
/// to a valuation assigning `foo.B`, demonstrating that the search leaves the fields that are not
/// relevant untouched. (*See [`irrelevant_field`](one_entitlement::coerced_by_schema::irrelevant_field) for coercion by
/// schema, and [`relevant_field`](two_entitlements::coerced_by_entitlements::relevant_field) for the counterexample.*)
///
/// ```text
/// foo.A --(1)--> bar.A
/// bar.B --(2)--> baz.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step    valuation  obligations
///             start   {}         [foo.B]
/// foo.B       extend  {foo.B}    []
///             finish  {foo.B}
/// ```
#[test]
fn irrelevant_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of \
         obligation `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, b)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with two entitlements, both states of `bar` impose an entitlement implicating `foo`,
/// so `bar` is relevant to a valuation assigning `foo.B`, demonstrating that the search adopts the
/// exhaustive space of a relevant field the queried pattern does not implicate. (*See
/// [`relevant_field`](one_entitlement::coerced_by_schema::relevant_field) for coercion by schema, and
/// [`irrelevant_field`](two_entitlements::coerced_by_entitlements::irrelevant_field) for the counterexample.*)
///
/// ```text
/// bar.A --(1)--> foo.A
/// bar.B --(2)--> foo.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation       obligations   branches
///             start                 {}              [foo.B]       []
/// foo.B       extend                {foo.B}         []            []
///             adopt exhaustive      {foo.B}         [bar.{A, B}]  []
/// bar.{A, B}  fork                  {foo.B, bar.B}  [(2)]         [{foo.B, bar.A}]
/// (2)         abandon contradicted                                [{foo.B, bar.A}]
///             resume                {foo.B, bar.A}  [(1)]         []
/// (1)         abandon contradicted
/// ```
#[test]
fn relevant_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(foo, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(bar, &[a, b])])]);
    let bar_a_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let bar_b_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of \
         obligation `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1) and (2), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![Dynamic(&exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&exhaustive_space),
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, b)].into(),
            obligations: vec![Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         (2), the requirement incurred by `bar.B`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (bar, a)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&bar_b_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `foo.B`, contradicts \
         obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `bar.A`, the branch most recently added to \
         the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, a)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork extended by `bar.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&bar_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `foo.B`, contradicts \
         obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}
