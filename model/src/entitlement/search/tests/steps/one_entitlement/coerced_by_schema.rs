use super::*;

/// In this model, with one entitlement, `bar` has no vacuous states, as (1) entitles its only state,
/// but `bar` imposes no entitlements, so `bar` is not relevant to a valuation assigning `foo.B`,
/// demonstrating that the search leaves the fields that are not relevant untouched. (*See
/// [`irrelevant_field`](two_entitlements::coerced_by_entitlements::irrelevant_field) for coercion by entitlements, and
/// [`relevant_field`](one_entitlement::coerced_by_schema::relevant_field) for the counterexample.*)
///
/// ```text
/// foo.A --(1)--> bar.A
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
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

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
        "expected the branch to be satisfied, as it has no remaining obligations, and `bar` is not \
         relevant to the valuation",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, the only state of `bar` imposes (1), which implicates `foo`,
/// so `bar` is relevant to a valuation assigning `foo.B`, demonstrating that the search adopts the
/// exhaustive space of a relevant field the queried pattern does not implicate. (*See
/// [`relevant_field`](two_entitlements::coerced_by_entitlements::relevant_field) for coercion by entitlements, and
/// [`irrelevant_field`](one_entitlement::coerced_by_schema::irrelevant_field) for the counterexample.*)
///
/// ```text
/// bar.A --(1)--> foo.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation       obligations
///             start                 {}              [foo.B]
/// foo.B       extend                {foo.B}         []
///             adopt exhaustive      {foo.B}         [bar.A]
/// bar.A       extend                {foo.B, bar.A}  [(1)]
/// (1)         abandon contradicted
/// ```
#[test]
fn relevant_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a]) = enumerated_field(&mut model, r, "bar", ["A"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(bar, &[a])])]);
    let requirement = NormalSpace::new([normal([(foo, &[a])])]);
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
         valuation by (1), exists, and has no vacuous states",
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
        expected: Some(Step::Extend {
            obligation: Dynamic(&exhaustive_space),
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of the \
         exhaustive space of `bar`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, a)].into(),
            obligations: vec![Static(&requirement)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `bar.A`, to become the only obligation of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&requirement))),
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

/// In this model, with one entitlement, `bar.A` makes `foo` volatile, so `bar` is relevant to a
/// valuation assigning `foo.A`, demonstrating that the search adopts the exhaustive spaces of the
/// fields determining whether a relevant field is volatile. (*See
/// [`relevant_volatility`](one_entitlement::coerced_by_entitlements::relevant_volatility) for coercion by
/// entitlements.*)
///
/// ```text
/// volatile foo --(1)--> bar.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step              valuation       obligations
///             start             {}              [foo.A]
/// foo.A       extend            {foo.A}         []
///             adopt exhaustive  {foo.A}         [bar.A]
/// bar.A       extend            {foo.A, bar.A}  []
///             abandon dynamic
/// ```
#[test]
fn relevant_volatility() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let exhaustive_space = NormalSpace::new([normal([(bar, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of \
         obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `foo.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![Dynamic(&exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Dynamic(&exhaustive_space),
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of the \
         exhaustive space of `bar`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bar.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonDynamic(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.A` alongside `bar.A`, \
         which makes `foo` volatile by (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}
