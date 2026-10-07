use super::*;

/// In this model, with three entitlements, `qux` exists only when the valuation assigns `foo.A`, so by
/// (1) `qux` is relevant to a valuation assigning `foo.A`, demonstrating that a field whose existence
/// depends on a relevant field is relevant. (*See
/// [`relevant_conditional_field`](two_entitlements::coerced_by_schema::relevant_conditional_field) for coercion by
/// schema.*)
///
/// ```text
/// field qux --(1)--> foo.A
/// qux.A     --(2)--> bang.A
/// qux.B     --(3)--> bang.B
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step              valuation               obligations   branches
///             start             {}                      [foo.A]       []
/// foo.A       extend            {foo.A}                 []            []
///             adopt exhaustive  {foo.A}                 [qux.{A, B}]  []
/// qux.{A, B}  fork              {foo.A, qux.B}          [(1), (3)]    [{foo.A, qux.A}]
/// (1)         dismiss           {foo.A, qux.B}          [(3)]         [{foo.A, qux.A}]
/// (3)         extend            {foo.A, bang.B, qux.B}  []            [{foo.A, qux.A}]
///             finish            {foo.A, bang.B, qux.B}
/// ```
#[test]
fn relevant_conditional_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a, qux_b]) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[qux].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_b, requires([[(bang, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a, b])])]);
    let ontological = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_a_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let qux_b_requirement = NormalSpace::new([normal([(bang, &[b])])]);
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
            obligations: vec![Dynamic(&exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&exhaustive_space),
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
            candidate: [(bang, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.B`, the single satisfying candidate of \
         obligation (3)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bang, b), (qux, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bang.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (bang, b), (qux, b)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with three entitlements, `qux` is volatile only while `foo.A`, so by (1) `qux` is relevant to a
/// valuation assigning `foo.B`, demonstrating that a field whose volatility depends on a relevant field is relevant.
/// (*See [`relevant_volatile_field`](two_entitlements::coerced_by_schema::relevant_volatile_field) for coercion by
/// schema.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// qux.B        --(3)--> bang.B
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step              valuation               obligations   branches
///             start             {}                      [foo.B]       []
/// foo.B       extend            {foo.B}                 []            []
///             adopt exhaustive  {foo.B}                 [qux.{A, B}]  []
/// qux.{A, B}  fork              {foo.B, qux.B}          [(3)]         [{foo.B, qux?}, {foo.B, qux.A}]
/// (3)         extend            {foo.B, bang.B, qux.B}  []            [{foo.B, qux?}, {foo.B, qux.A}]
///             finish            {foo.B, bang.B, qux.B}
/// ```
#[test]
fn relevant_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B", "C"]);
    let (qux, [qux_a, qux_b]) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_b, requires([[(bang, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a, b])])]);
    let hardware_affordance = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_a_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let qux_b_requirement = NormalSpace::new([normal([(bang, &[b])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of obligation `foo.B`",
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
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the valuation by (1), \
         exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![Dynamic(&exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&exhaustive_space),
            candidates: vec![
                valuation([], [qux]),
                [(qux, a)].into(),
                [(qux, b)].into(),
            ],
        }),
        found: search.next(),
        "expected the branch to fork, as `qux` may be either dynamic or static, so one candidate deems `qux` \
         dynamic, and the others assign `qux.A` and `qux.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (qux, b)].into(),
            obligations: vec![Static(&qux_b_requirement)],
        }),
        found: active(&search),
        "expected the fork assigning `qux.B`, the last candidate, to become the active branch, with (3), the \
         requirement incurred by `qux.B`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: valuation([(foo, b)], [qux]),
                obligations: vec![Dynamic(&hardware_affordance)],
            },
            Branch {
                valuation: [(foo, b), (qux, a)].into(),
                obligations: vec![Static(&qux_a_requirement)],
            },
        ],
        found: inactive(&search),
        "expected the other forks to wait inactive on the stack, where the fork deeming `qux` dynamic has (1) \
         as its only obligation, as `qux` is dynamic only while it may be volatile",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&qux_b_requirement),
            candidate: [(bang, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.B`, the single satisfying candidate of obligation (3)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bang, b), (qux, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bang.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, b), (bang, b), (qux, b)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with three entitlements, `qux` is volatile while `foo.A`, demonstrating that the valuation deems a
/// field dynamic once it may be volatile, satisfying the exhaustive space of the field without assigning it a state.
/// (*See [`volatile_exhaustive_space`](two_entitlements::coerced_by_schema::volatile_exhaustive_space) for coercion by
/// schema.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// qux.B        --(3)--> bang.B
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step    valuation      obligations
///             start   {}             [foo.A]
/// foo.A       extend  {foo.A, qux?}  []
///             finish  {foo.A, qux?}
/// ```
#[test]
fn volatile_exhaustive_space() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B", "C"]);
    let (qux, [qux_a, qux_b]) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_b, requires([[(bang, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: valuation([(foo, a)], [qux]),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the valuation to deem `qux` dynamic, as `qux` may be volatile by (1), and the branch to have \
         no obligations, as `foo.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish(valuation([(foo, a)], [qux]))),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations, and a dynamic field satisfies its \
         exhaustive space",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with three entitlements, the query contradicts the statewise entitlements imposed by both states of
/// `qux`, so only the branch deeming `qux` dynamic is satisfied, demonstrating that only states can impose statewise
/// entitlements. (*See
/// [`dynamic_statewise_entitlements`](two_entitlements::coerced_by_schema::dynamic_statewise_entitlements) for coercion
/// by schema.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// qux.B        --(3)--> bang.A
/// ```
///
/// The search for `bang.B`:
///
/// ```text
/// obligation  step                  valuation              obligations   branches
///             start                 {}                     [bang.B]      []
/// bang.B      extend                {bang.B}               []            []
///             adopt exhaustive      {bang.B}               [qux.{A, B}]  []
/// qux.{A, B}  fork                  {bang.B, qux.B}        [(3)]         [{bang.B, qux?}, {bang.B, qux.A}]
/// (3)         abandon contradicted                                       [{bang.B, qux?}, {bang.B, qux.A}]
///             resume                {bang.B, qux.A}        [(2)]         [{bang.B, qux?}]
/// (2)         abandon contradicted                                       [{bang.B, qux?}]
///             resume                {bang.B, qux?}         [(1)]         []
/// (1)         extend                {foo.A, bang.B, qux?}  []            []
///             finish                {foo.A, bang.B, qux?}
/// ```
#[test]
fn dynamic_statewise_entitlements() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a, qux_b]) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_b, requires([[(bang, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(bang, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a, b])])]);
    let hardware_affordance = NormalSpace::new([normal([(foo, &[a])])]);
    let qux_a_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let qux_b_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `bang.B` to start with the empty valuation, with `bang.B` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(bang, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.B`, the single satisfying candidate of obligation `bang.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(bang, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `bang.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the valuation by (2) and \
         (3), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(bang, b)].into(),
            obligations: vec![Dynamic(&exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&exhaustive_space),
            candidates: vec![
                valuation([], [qux]),
                [(qux, a)].into(),
                [(qux, b)].into(),
            ],
        }),
        found: search.next(),
        "expected the branch to fork, as `qux` may be either dynamic or static, so one candidate deems `qux` \
         dynamic, and the others assign `qux.A` and `qux.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(bang, b), (qux, b)].into(),
            obligations: vec![Static(&qux_b_requirement)],
        }),
        found: active(&search),
        "expected the fork assigning `qux.B`, the last candidate, to become the active branch, with (3), the \
         requirement incurred by `qux.B`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: valuation([(bang, b)], [qux]),
                obligations: vec![Dynamic(&hardware_affordance)],
            },
            Branch {
                valuation: [(bang, b), (qux, a)].into(),
                obligations: vec![Static(&qux_a_requirement)],
            },
        ],
        found: inactive(&search),
        "expected the other forks to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&qux_b_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.B`, contradicts obligation (3)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the branch most recently added to the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(bang, b), (qux, a)].into(),
            obligations: vec![Static(&qux_a_requirement)],
        }),
        found: active(&search),
        "expected the fork assigning `qux.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: valuation([(bang, b)], [qux]),
                obligations: vec![Dynamic(&hardware_affordance)],
            },
        ],
        found: inactive(&search),
        "expected the fork deeming `qux` dynamic to remain waiting on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&qux_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.B`, contradicts obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the branch most recently added to the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: valuation([(bang, b)], [qux]),
            obligations: vec![Dynamic(&hardware_affordance)],
        }),
        found: active(&search),
        "expected the fork deeming `qux` dynamic to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork deeming `qux` dynamic is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Dynamic(&hardware_affordance),
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: valuation([(foo, a), (bang, b)], [qux]),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `foo.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish(valuation([(foo, a), (bang, b)], [qux]))),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with three entitlements, `bar` exists only when the valuation assigns a state of
/// `baz`, so `baz` is relevant whenever `bar` is, demonstrating that the search adopts the exhaustive
/// spaces of the fields responsible for the existence of a relevant field. (*See
/// [`relevant_existence`](two_entitlements::coerced_by_schema::relevant_existence) for coercion by schema.*)
///
/// ```text
/// bar.A     --(1)--> foo.A
/// bar.B     --(2)--> foo.A
/// field bar --(3)--> baz.{A, B}
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation              obligations   branches
///             start                 {}                     [foo.B]       []
/// foo.B       extend                {foo.B}                []            []
///             adopt exhaustive      {foo.B}                [baz.{A, B}]  []
/// baz.{A, B}  fork                  {foo.B, baz.B}         []            [{foo.B, baz.A}]
///             adopt exhaustive      {foo.B, baz.B}         [bar.{A, B}]  [{foo.B, baz.A}]
/// bar.{A, B}  fork                  {foo.B, bar.B, baz.B}  [(3), (2)]    [{foo.B, baz.A}, {foo.B, bar.A, baz.B}]
/// (3)         dismiss               {foo.B, bar.B, baz.B}  [(2)]         [{foo.B, baz.A}, {foo.B, bar.A, baz.B}]
/// (2)         abandon contradicted                                       [{foo.B, baz.A}, {foo.B, bar.A, baz.B}]
///             resume                {foo.B, bar.A, baz.B}  [(3), (1)]    [{foo.B, baz.A}]
/// (3)         dismiss               {foo.B, bar.A, baz.B}  [(1)]         [{foo.B, baz.A}]
/// (1)         abandon contradicted                                       [{foo.B, baz.A}]
///             resume                {foo.B, baz.A}         []            []
///             adopt exhaustive      {foo.B, baz.A}         [bar.{A, B}]  []
/// bar.{A, B}  fork                  {foo.B, bar.B, baz.A}  [(3), (2)]    [{foo.B, bar.A, baz.A}]
/// (3)         dismiss               {foo.B, bar.B, baz.A}  [(2)]         [{foo.B, bar.A, baz.A}]
/// (2)         abandon contradicted                                       [{foo.B, bar.A, baz.A}]
///             resume                {foo.B, bar.A, baz.A}  [(3), (1)]    []
/// (3)         dismiss               {foo.B, bar.A, baz.A}  [(1)]         []
/// (1)         abandon contradicted
/// ```
#[test]
fn relevant_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(foo, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[a, b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let baz_exhaustive_space = NormalSpace::new([normal([(baz, &[a, b])])]);
    let bar_exhaustive_space = NormalSpace::new([normal([(bar, &[a, b])])]);
    let bar_a_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let bar_b_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let ontological = NormalSpace::new([normal([(baz, &[a, b])])]);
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
        expected: Some(Step::AdoptExhaustive(baz)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `baz`, as `baz` is relevant to the \
         valuation by (3) through `bar`, exists, and has no vacuous states, while `bar` does not yet \
         exist",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![Dynamic(&baz_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `baz` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&baz_exhaustive_space),
            candidates: vec![[(baz, a)].into(), [(baz, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `baz` has two satisfying candidates, \
         `baz.A` and `baz.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork extended by `baz.B`, the last candidate, to become the active branch, with \
         no obligations, as `baz.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }],
        found: inactive(&search),
        "expected the fork extended by `baz.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1) and (2), exists by (3) now that the valuation assigns a state of `baz`, and \
         has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b)].into(),
            obligations: vec![Dynamic(&bar_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&bar_exhaustive_space),
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, b), (baz, b)].into(),
            obligations: vec![Static(&ontological), Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         (3) and (2), the requirements incurred by `bar.B`, as its obligations",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: [(foo, b), (baz, a)].into(),
                obligations: vec![],
            },
            Branch {
                valuation: [(foo, b), (bar, a), (baz, b)].into(),
                obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
            },
        ],
        found: inactive(&search),
        "expected the forks extended by `bar.A` and `baz.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.B`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, b), (baz, b)].into(),
            obligations: vec![Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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
            valuation: [(foo, b), (bar, a), (baz, b)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }],
        found: inactive(&search),
        "expected the fork extended by `baz.A` to remain waiting on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.B`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, a), (baz, b)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&bar_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `foo.B`, contradicts \
         obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `baz.A`, the branch most recently added to \
         the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork extended by `baz.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork extended by `baz.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1) and (2), exists by (3) now that the valuation assigns a state of `baz`, and \
         has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![Dynamic(&bar_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&bar_exhaustive_space),
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, b), (baz, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         (3) and (2), the requirements incurred by `bar.B`, as its obligations",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (bar, a), (baz, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, b), (baz, a)].into(),
            obligations: vec![Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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
            valuation: [(foo, b), (bar, a), (baz, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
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
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (bar, a), (baz, a)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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

/// In this model, with three entitlements, the enclosing peripheral of `bar` exists only when the
/// valuation assigns a state of `baz`, so `baz` is relevant whenever `bar` is, demonstrating that the
/// search adopts the exhaustive spaces of the fields responsible for the existence of the enclosing peripheral
/// of a relevant field. (*See
/// [`relevant_peripheral_existence`](two_entitlements::coerced_by_schema::relevant_peripheral_existence) for coercion
/// by schema.*)
///
/// ```text
/// bar.A        --(1)--> foo.A
/// bar.B        --(2)--> foo.A
/// peripheral q --(3)--> baz.{A, B}
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation              obligations   branches
///             start                 {}                     [foo.B]       []
/// foo.B       extend                {foo.B}                []            []
///             adopt exhaustive      {foo.B}                [baz.{A, B}]  []
/// baz.{A, B}  fork                  {foo.B, baz.B}         []            [{foo.B, baz.A}]
///             adopt exhaustive      {foo.B, baz.B}         [bar.{A, B}]  [{foo.B, baz.A}]
/// bar.{A, B}  fork                  {foo.B, baz.B, bar.B}  [(3), (2)]    [{foo.B, baz.A}, {foo.B, baz.B, bar.A}]
/// (3)         dismiss               {foo.B, baz.B, bar.B}  [(2)]         [{foo.B, baz.A}, {foo.B, baz.B, bar.A}]
/// (2)         abandon contradicted                                       [{foo.B, baz.A}, {foo.B, baz.B, bar.A}]
///             resume                {foo.B, baz.B, bar.A}  [(3), (1)]    [{foo.B, baz.A}]
/// (3)         dismiss               {foo.B, baz.B, bar.A}  [(1)]         [{foo.B, baz.A}]
/// (1)         abandon contradicted                                       [{foo.B, baz.A}]
///             resume                {foo.B, baz.A}         []            []
///             adopt exhaustive      {foo.B, baz.A}         [bar.{A, B}]  []
/// bar.{A, B}  fork                  {foo.B, baz.A, bar.B}  [(3), (2)]    [{foo.B, baz.A, bar.A}]
/// (3)         dismiss               {foo.B, baz.A, bar.B}  [(2)]         [{foo.B, baz.A, bar.A}]
/// (2)         abandon contradicted                                       [{foo.B, baz.A, bar.A}]
///             resume                {foo.B, baz.A, bar.A}  [(3), (1)]    []
/// (3)         dismiss               {foo.B, baz.A, bar.A}  [(1)]         []
/// (1)         abandon contradicted
/// ```
#[test]
fn relevant_peripheral_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let q = model.add_peripheral(peripheral("q", 0x100));
    let s = model.add_register(q, register("s", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (bar, [bar_a, bar_b]) = enumerated_field(&mut model, s, "bar", ["A", "B"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_b, requires([[(foo, &[a])]]));
    model[q].ontological_entitlements = Some(requires([[(baz, &[a, b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let baz_exhaustive_space = NormalSpace::new([normal([(baz, &[a, b])])]);
    let bar_exhaustive_space = NormalSpace::new([normal([(bar, &[a, b])])]);
    let bar_a_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let bar_b_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let ontological = NormalSpace::new([normal([(baz, &[a, b])])]);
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
        expected: Some(Step::AdoptExhaustive(baz)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `baz`, as `baz` is relevant to the \
         valuation by (3) through `bar`, exists, and has no vacuous states, while `bar` does not yet \
         exist",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![Dynamic(&baz_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `baz` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&baz_exhaustive_space),
            candidates: vec![[(baz, a)].into(), [(baz, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `baz` has two satisfying candidates, \
         `baz.A` and `baz.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork extended by `baz.B`, the last candidate, to become the active branch, with \
         no obligations, as `baz.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }],
        found: inactive(&search),
        "expected the fork extended by `baz.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1) and (2), exists by (3) now that the valuation assigns a state of `baz`, and \
         has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b)].into(),
            obligations: vec![Dynamic(&bar_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&bar_exhaustive_space),
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b), (bar, b)].into(),
            obligations: vec![Static(&ontological), Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         (3) and (2), the requirements incurred by `bar.B`, as its obligations",
    );

    similar_asserts::assert_eq!(
        expected: vec![
            Branch {
                valuation: [(foo, b), (baz, a)].into(),
                obligations: vec![],
            },
            Branch {
                valuation: [(foo, b), (baz, b), (bar, a)].into(),
                obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
            },
        ],
        found: inactive(&search),
        "expected the forks extended by `bar.A` and `baz.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.B`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b), (bar, b)].into(),
            obligations: vec![Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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
            valuation: [(foo, b), (baz, b), (bar, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }],
        found: inactive(&search),
        "expected the fork extended by `baz.A` to remain waiting on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.B`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, b), (bar, a)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&bar_a_requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `foo.B`, contradicts \
         obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `baz.A`, the branch most recently added to \
         the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork extended by `baz.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork extended by `baz.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1) and (2), exists by (3) now that the valuation assigns a state of `baz`, and \
         has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![Dynamic(&bar_exhaustive_space)],
        }),
        found: active(&search),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&bar_exhaustive_space),
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a), (bar, b)].into(),
            obligations: vec![Static(&ontological), Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         (3) and (2), the requirements incurred by `bar.B`, as its obligations",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, b), (baz, a), (bar, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
        }],
        found: inactive(&search),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a), (bar, b)].into(),
            obligations: vec![Static(&bar_b_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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
            valuation: [(foo, b), (baz, a), (bar, a)].into(),
            obligations: vec![Static(&ontological), Static(&bar_a_requirement)],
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
        expected: Some(Step::Dismiss(Static(&ontological))),
        found: search.next(),
        "expected the branch to dismiss obligation (3), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b), (baz, a), (bar, a)].into(),
            obligations: vec![Static(&bar_a_requirement)],
        }),
        found: active(&search),
        "expected the dismissal to remove (3) from the branch, leaving the valuation unchanged",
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
