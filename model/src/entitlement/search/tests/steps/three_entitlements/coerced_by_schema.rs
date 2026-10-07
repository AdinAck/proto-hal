use super::*;

/// In this model, with three entitlements, the enclosing peripheral of `qux` imposes (1), which
/// implicates `foo`, so `qux` is relevant to a valuation assigning `foo.A`, demonstrating that a field
/// imposes the entitlements imposed by the enclosing peripheral. (*See
/// [`relevant_peripheral`](five_entitlements::coerced_by_entitlements::relevant_peripheral) for coercion by
/// entitlements.*)
///
/// ```text
/// peripheral q --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// boom.A       --(3)--> bang.B
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step                  valuation                       obligations
///             start                 {}                              [foo.A]
/// foo.A       extend                {foo.A}                         []
///             adopt exhaustive      {foo.A}                         [qux.A]
/// qux.A       extend                {foo.A, qux.A}                  [(1), (2)]
/// (1)         dismiss               {foo.A, qux.A}                  [(2)]
/// (2)         extend                {foo.A, bang.A, qux.A}          []
///             adopt exhaustive      {foo.A, bang.A, qux.A}          [boom.A]
/// boom.A      extend                {foo.A, bang.A, boom.A, qux.A}  [(3)]
/// (3)         abandon contradicted
/// ```
#[test]
fn relevant_peripheral() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x100));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (boom, [grault_a]) = enumerated_field(&mut model, r, "boom", ["A"]);
    let (qux, [qux_a]) = enumerated_field(&mut model, s, "qux", ["A"]);

    model[q].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[boom]
        .statewise_entitlements
        .insert(grault_a, requires([[(bang, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_exhaustive_space = NormalSpace::new([normal([(qux, &[a])])]);
    let grault_exhaustive_space = NormalSpace::new([normal([(boom, &[a])])]);
    let ontological = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let grault_requirement = NormalSpace::new([normal([(bang, &[b])])]);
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
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the \
         valuation by (1), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![Dynamic(&qux_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Dynamic(&qux_exhaustive_space),
            candidate: [(qux, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `qux.A`, the single satisfying candidate of the \
         exhaustive space of `qux`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![Static(&ontological), Static(&qux_requirement)],
        }),
        found: active(&search),
        "expected (1) and (2), the requirements incurred by `qux.A`, to become the obligations of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (1), as the valuation, assigning `foo.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![Static(&qux_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (1) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&qux_requirement),
            candidate: [(bang, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.A`, the single satisfying candidate of \
         obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (qux, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bang.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(boom)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `boom`, as `boom` is relevant to the \
         valuation by (3), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (qux, a)].into(),
            obligations: vec![Dynamic(&grault_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `boom` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Dynamic(&grault_exhaustive_space),
            candidate: [(boom, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `boom.A`, the single satisfying candidate of the \
         exhaustive space of `boom`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (boom, a), (qux, a)].into(),
            obligations: vec![Static(&grault_requirement)],
        }),
        found: active(&search),
        "expected (3), the requirement incurred by `boom.A`, to become the only obligation of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&grault_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.A`, contradicts \
         obligation (3)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}
