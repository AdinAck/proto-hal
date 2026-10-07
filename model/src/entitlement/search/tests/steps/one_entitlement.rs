mod coerced_by_entitlements;
mod coerced_by_schema;

use super::*;

/// In this model, with one entitlement, assigning `foo.A` within the valuation incurs its single
/// requirement as an obligation, demonstrating that the search extends the valuation to satisfy
/// requirements in addition to the original query.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step    valuation       obligations
///             start   {}              [foo.A]
/// foo.A       extend  {foo.A}         [(1)]
/// (1)         extend  {foo.A, bar.A}  []
///             finish  {foo.A, bar.A}
/// ```
#[test]
fn success() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let requirement = NormalSpace::new([normal([(bar, &[a])])]);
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
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation \
         `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![Static(&requirement)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&requirement),
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of obligation \
         (1)",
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
        expected: Some(Step::Finish([(foo, a), (bar, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, the valuation contradicts the requirement of a state it assigns,
/// demonstrating that the search abandons a branch with an obligation that has no satisfying candidates,
/// and gives up once no branches to pursue are remaining. (*See [`success`](no_entitlements::success) for the
/// counterexample.*)
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
///
/// The search for `foo.A & bar.B`:
///
/// ```text
/// obligation     step                  valuation       obligations
///                start                 {}              [foo.A & bar.B]
/// foo.A & bar.B  extend                {foo.A, bar.B}  [(1)]
/// (1)            abandon contradicted
/// ```
#[test]
fn contradiction() {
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
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[b])])]);
    let requirement = NormalSpace::new([normal([(bar, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.B` to start with the empty valuation, with `foo.A & bar.B` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.B`, the single satisfying candidate of \
         obligation `foo.A & bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, b)].into(),
            obligations: vec![Static(&requirement)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&requirement))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bar.B`, contradicts obligation \
         (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}

/// In this model, with one entitlement, `foo` exists only when the valuation assigns `bar.A`, so assigning `foo.A`
/// incurs (1) as a requirement, demonstrating that the search abandons a branch whose valuation contradicts the
/// existence of a field it assigns a state to.
///
/// ```text
/// field foo --(1)--> bar.A
/// ```
///
/// The search for `foo.A & bar.B`:
///
/// ```text
/// obligation     step                  valuation       obligations
///                start                 {}              [foo.A & bar.B]
/// foo.A & bar.B  extend                {foo.A, bar.B}  [(1)]
/// (1)            abandon contradicted
/// ```
#[test]
fn existence_contradiction() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[b])])]);
    let ontological = NormalSpace::new([normal([(bar, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.B` to start with the empty valuation, with `foo.A & bar.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.B`, the single satisfying candidate of obligation \
         `foo.A & bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, b)].into(),
            obligations: vec![Static(&ontological)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(Static(&ontological))),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bar.B`, contradicts obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}

/// In this model, with one entitlement, the valuation trivially contradicts one pattern of (1), meaning no candidates
/// can be drawn from (1), demonstrating that the search draws candidates only from the patterns of an obligation that
/// do not trivially contradict the valuation.
///
/// ```text
/// field foo --(1)--> bar.A | baz.A
/// ```
///
/// The search for `foo.A & bar.B`:
///
/// ```text
/// obligation     step    valuation              obligations
///                start   {}                     [foo.A & bar.B]
/// foo.A & bar.B  extend  {foo.A, bar.B}         [(1)]
/// (1)            extend  {foo.A, bar.B, baz.A}  []
///                finish  {foo.A, bar.B, baz.A}
/// ```
#[test]
fn contradicted_pattern() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])], [(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[b])])]);
    let ontological = NormalSpace::new([normal([(bar, &[a])]), normal([(baz, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.B` to start with the empty valuation, with `foo.A & bar.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.B`, the single satisfying candidate of obligation \
         `foo.A & bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, b)].into(),
            obligations: vec![Static(&ontological)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&ontological),
            candidate: [(baz, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `baz.A`, the single satisfying candidate of obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, b), (baz, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `baz.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (bar, b), (baz, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, assigning `foo.A` within the valuation incurs a requirement the
/// valuation already satisfies, demonstrating that the search dismisses obligations as soon as the
/// valuation satisfies them.
///
/// ```text
/// foo.A --(1)--> bar.A
/// ```
///
/// The search for `foo.A & bar.A`:
///
/// ```text
/// obligation     step     valuation       obligations
///                start    {}              [foo.A & bar.A]
/// foo.A & bar.A  extend   {foo.A, bar.A}  [(1)]
/// (1)            dismiss  {foo.A, bar.A}  []
///                finish   {foo.A, bar.A}
/// ```
#[test]
fn dismissal() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[a])])]);
    let requirement = NormalSpace::new([normal([(bar, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.A` to start with the empty valuation, with `foo.A & bar.A` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.A`, the single satisfying candidate of \
         obligation `foo.A & bar.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![Static(&requirement)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Static(&requirement))),
        found: search.next(),
        "expected the branch to dismiss obligation (1), as the valuation, assigning `bar.A`, satisfies it",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the dismissal to remove (1) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (bar, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, the requirement of `foo.A` has two satisfying candidates,
/// demonstrating that the search forks the branch, continuing with the last fork while the other waits on
/// the stack.
///
/// ```text
/// foo.A --(1)--> bar.A | baz.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step    valuation       obligations  branches
///             start   {}              [foo.A]      []
/// foo.A       extend  {foo.A}         [(1)]        []
/// (1)         fork    {foo.A, baz.A}  []           [{foo.A, bar.A}]
///             finish  {foo.A, baz.A}
/// ```
#[test]
fn fork() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])], [(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let requirement = NormalSpace::new([normal([(bar, &[a])]), normal([(baz, &[a])])]);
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
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation \
         `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![Static(&requirement)],
        }),
        found: active(&search),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Static(&requirement),
            candidates: vec![[(bar, a)].into(), [(baz, a)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as obligation (1) has two satisfying candidates, `bar.A` and `baz.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (baz, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork extended by `baz.A`, the last candidate, to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }],
        found: inactive(&search),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (baz, a)].into())),
        found: search.next(),
        "expected the active branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, field `foo` is volatile when the valuation assigns `bar.A`,
/// demonstrating that the search abandons a branch whose valuation assigns a state to a volatile field.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// ```
///
/// The search for `foo.A & bar.A`:
///
/// ```text
/// obligation     step              valuation       obligations
///                start             {}              [foo.A & bar.A]
/// foo.A & bar.A  extend            {foo.A, bar.A}  []
///                abandon dynamic
/// ```
#[test]
fn volatility() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[a])])]);
    let mut search = Search::from_query(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Static(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.A & bar.A` to start with the empty valuation, with `foo.A & bar.A` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: Static(&query),
            candidate: [(foo, a), (bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.A`, the single satisfying candidate of \
         obligation `foo.A & bar.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as `foo.A` and `bar.A` incur no additional \
         requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonDynamic(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.A` alongside `bar.A`, which \
         makes `foo` volatile by (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: active(&search),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}

/// In this model, with one entitlement, `bar` is relevant to a valuation assigning `foo.A`, but can
/// inhabit its vacuous state `bar.B`, demonstrating that the search does not adopt the exhaustive space
/// of a relevant field with a vacuous state.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step    valuation  obligations
///             start   {}         [foo.A]
/// foo.A       extend  {foo.A}    []
///             finish  {foo.A}
/// ```
#[test]
fn relevant_vacuous_field() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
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
        expected: Some(Step::Finish([(foo, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as `bar`, though relevant to the valuation by (1), can \
         inhabit its vacuous state `bar.B`, leaving `foo` not volatile",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with one entitlement, `foo` is volatile while it inhabits `foo.B`, so the branch assigning `foo.B` is
/// abandoned, demonstrating that a dynamic query is satisfied by the values of dynamic fields.
///
/// ```text
/// volatile foo --(1)--> foo.B
/// ```
///
/// The dynamic search for `foo.B`:
///
/// ```text
/// obligation  step              valuation  obligations  branches
///             start             {}         [foo.B]      []
/// foo.B       fork              {foo.B}    []           [{foo?}]
///             abandon dynamic                           [{foo?}]
///             resume            {foo?}     [(1)]        []
/// (1)         dismiss           {foo?}     []           []
///             finish            {foo?}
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

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let hardware_affordance = NormalSpace::new([normal([(foo, &[b])])]);
    let mut search = Search::new(&validation, [Dynamic(&query)]);

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [].into(),
            obligations: vec![Dynamic(&query)],
        }),
        found: active(&search),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: Dynamic(&query),
            candidates: vec![valuation([], [foo]), [(foo, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as `foo` may be either dynamic or static, so one candidate deems `foo` \
         dynamic, and the other assigns `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the fork assigning `foo.B`, the last candidate, to become the active branch, with no obligations, as \
         `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: vec![Branch {
            valuation: valuation([], [foo]),
            obligations: vec![Dynamic(&hardware_affordance)],
        }],
        found: inactive(&search),
        "expected the fork deeming `foo` dynamic to wait inactive on the stack, with (1) as its only obligation, as \
         `foo` is dynamic only while it may be volatile",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonDynamic(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.B`, but by (1) `foo` is volatile \
         while it inhabits `foo.B`, and so is dynamic",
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
            valuation: valuation([], [foo]),
            obligations: vec![Dynamic(&hardware_affordance)],
        }),
        found: active(&search),
        "expected the fork deeming `foo` dynamic to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new(),
        found: inactive(&search),
        "expected no branches to remain on the stack once the fork deeming `foo` dynamic is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(Dynamic(&hardware_affordance))),
        found: search.next(),
        "expected obligation (1) to be dismissed, as the valuation deems `foo` dynamic, and (1) is a \
         dynamic obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Branch {
            valuation: valuation([], [foo]),
            obligations: vec![],
        }),
        found: active(&search),
        "expected the branch to have no obligations, as (1) was dismissed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish(valuation([], [foo]))),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}
