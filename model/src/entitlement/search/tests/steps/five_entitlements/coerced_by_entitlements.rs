use super::*;

/// In this model, with five entitlements, the enclosing peripheral of `qux` imposes (1), which implicates
/// `foo`, so `qux` is relevant to a valuation assigning `foo.A`, demonstrating that a field imposes the
/// entitlements imposed by the enclosing peripheral. (*See
/// [`relevant_peripheral`](three_entitlements::coerced_by_schema::relevant_peripheral) for coercion by schema.*)
///
/// ```text
/// peripheral q --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// qux.B        --(3)--> bang.A
/// boom.A       --(4)--> bang.B
/// boom.B       --(5)--> bang.B
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation   step                  valuation                       obligations    branches
///              start                 {}                              [foo.A]        []
/// foo.A        extend                {foo.A}                         []             []
///              adopt exhaustive      {foo.A}                         [qux.{A, B}]   []
/// qux.{A, B}   fork                  {foo.A, qux.B}                  [(1), (3)]     [{foo.A, qux.A}]
/// (1)          dismiss               {foo.A, qux.B}                  [(3)]          [{foo.A, qux.A}]
/// (3)          extend                {foo.A, bang.A, qux.B}          []             [{foo.A, qux.A}]
///              adopt exhaustive      {foo.A, bang.A, qux.B}          [boom.{A, B}]  [{foo.A, qux.A}]
/// boom.{A, B}  fork                  {foo.A, bang.A, boom.B, qux.B}  [(5)]          [{foo.A, qux.A},
///                                                                                  {foo.A, bang.A, boom.A, qux.B}]
/// (5)          abandon contradicted                                                 [{foo.A, qux.A},
///                                                                                  {foo.A, bang.A, boom.A, qux.B}]
///              resume                {foo.A, bang.A, boom.A, qux.B}  [(4)]          [{foo.A, qux.A}]
/// (4)          abandon contradicted                                                 [{foo.A, qux.A}]
///              resume                {foo.A, qux.A}                  [(1), (2)]     []
/// (1)          dismiss               {foo.A, qux.A}                  [(2)]          []
/// (2)          extend                {foo.A, bang.A, qux.A}          []             []
///              adopt exhaustive      {foo.A, bang.A, qux.A}          [boom.{A, B}]  []
/// boom.{A, B}  fork                  {foo.A, bang.A, boom.B, qux.A}  [(5)]          [{foo.A, bang.A, boom.A, qux.A}]
/// (5)          abandon contradicted                                                 [{foo.A, bang.A, boom.A, qux.A}]
///              resume                {foo.A, bang.A, boom.A, qux.A}  [(4)]          []
/// (4)          abandon contradicted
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
    let (boom, [boom_a, boom_b]) = enumerated_field(&mut model, r, "boom", ["A", "B"]);
    let (qux, [qux_a, qux_b]) = enumerated_field(&mut model, s, "qux", ["A", "B"]);

    model[q].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_b, requires([[(bang, &[a])]]));
    model[boom]
        .statewise_entitlements
        .insert(boom_a, requires([[(bang, &[b])]]));
    model[boom]
        .statewise_entitlements
        .insert(boom_b, requires([[(bang, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_exhaustive_space = NormalSpace::new([normal([(qux, &[a, b])])]);
    let boom_exhaustive_space = NormalSpace::new([normal([(boom, &[a, b])])]);
    let ontological = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_a_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let qux_b_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let boom_a_requirement = NormalSpace::new([normal([(bang, &[b])])]);
    let boom_b_requirement = NormalSpace::new([normal([(bang, &[b])])]);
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
         valuation by (1), exists by (1), and has no vacuous states",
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
        expected: Some(Step::Fork {
            obligation: Dynamic(&qux_exhaustive_space),
            candidates: vec![[(qux, a)].into(), [(qux, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `qux` has two satisfying candidates, \
         `qux.A` and `qux.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (qux, b)].into(),
            obligations: vec![Static(&ontological), Static(&qux_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `qux.B`, the last candidate, to become the active branch, with \
         (1) and (3), the requirements incurred by `qux.B`, as its obligations",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![Static(&ontological), Static(&qux_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `qux.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (1), as the valuation, assigning `foo.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (qux, b)].into(),
            obligations: vec![Static(&qux_b_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (1) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&qux_b_requirement),
            candidate: [(bang, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.A`, the single satisfying candidate of \
         obligation (3)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (qux, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bang.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(boom)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `boom`, as `boom` is relevant to the \
         valuation by (4) and (5), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (qux, b)].into(),
            obligations: vec![Dynamic(&boom_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `boom` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&boom_exhaustive_space),
            candidates: vec![[(boom, a)].into(), [(boom, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `boom` has two satisfying candidates, \
         `boom.A` and `boom.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (boom, b), (qux, b)].into(),
            obligations: vec![Static(&boom_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `boom.B`, the last candidate, to become the active branch, with \
         (5), the requirement incurred by `boom.B`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: [(foo, a), (qux, a)].into(),
                obligations: vec![Static(&ontological), Static(&qux_a_requirement)],
            },
            Branch {
                valuation: [(foo, a), (bang, a), (boom, a), (qux, b)].into(),
                obligations: vec![Static(&boom_a_requirement)],
            },
        ],
        found: inactive(&search),
        "expected the forks extended by `boom.A` and `qux.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&boom_b_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.A`, contradicts \
         obligation (5)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `boom.A`, the branch most recently added \
         to the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (boom, a), (qux, b)].into(),
            obligations: vec![Static(&boom_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `boom.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![Static(&ontological), Static(&qux_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `qux.A` to remain waiting on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&boom_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.A`, contradicts \
         obligation (4)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `qux.A`, the branch most recently added to \
         the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![Static(&ontological), Static(&qux_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `qux.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork extended by `qux.A` is resumed",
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
            obligations: vec![Static(&qux_a_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (1) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&qux_a_requirement),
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
         valuation by (4) and (5), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (qux, a)].into(),
            obligations: vec![Dynamic(&boom_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `boom` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&boom_exhaustive_space),
            candidates: vec![[(boom, a)].into(), [(boom, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `boom` has two satisfying candidates, \
         `boom.A` and `boom.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (boom, b), (qux, a)].into(),
            obligations: vec![Static(&boom_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `boom.B`, the last candidate, to become the active branch, with \
         (5), the requirement incurred by `boom.B`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, a), (bang, a), (boom, a), (qux, a)].into(),
            obligations: vec![Static(&boom_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `boom.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&boom_b_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.A`, contradicts \
         obligation (5)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `boom.A`, the branch most recently added \
         to the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, a), (boom, a), (qux, a)].into(),
            obligations: vec![Static(&boom_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `boom.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork extended by `boom.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&boom_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.A`, contradicts \
         obligation (4)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}
