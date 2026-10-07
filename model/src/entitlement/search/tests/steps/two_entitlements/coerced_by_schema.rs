use super::*;

/// In this model, with two entitlements, `bar` exists only when the valuation assigns `baz.A`, so `baz`
/// is relevant whenever `bar` is, demonstrating that the search adopts the exhaustive spaces of the
/// fields responsible for the existence of a relevant field. (*See
/// [`relevant_existence`](three_entitlements::coerced_by_entitlements::relevant_existence) for coercion by
/// entitlements.*)
///
/// ```text
/// bar.A     --(1)--> foo.A
/// field bar --(2)--> baz.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation              obligations
///             start                 {}                     [foo.B]
/// foo.B       extend                {foo.B}                []
///             adopt exhaustive      {foo.B}                [baz.A]
/// baz.A       extend                {foo.B, baz.A}         []
///             adopt exhaustive      {foo.B, baz.A}         [bar.A]
/// bar.A       extend                {foo.B, bar.A, baz.A}  [(2), (1)]
/// (2)         dismiss               {foo.B, bar.A, baz.A}  [(1)]
/// (1)         abandon contradicted
/// ```
#[test]
fn relevant_existence() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a]) = enumerated_field(&mut model, r, "bar", ["A"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));
    model[bar].ontological_entitlements = Some(requires([[(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let baz_exhaustive_space = NormalSpace::new([normal([(baz, &[a])])]);
    let bar_exhaustive_space = NormalSpace::new([normal([(bar, &[a])])]);
    let statewise = NormalSpace::new([normal([(foo, &[a])])]);
    let ontological = NormalSpace::new([normal([(baz, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of \
         obligation `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(baz)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `baz`, as `baz` is relevant to the \
         valuation by (2) through `bar`, exists, and has no vacuous states, while `bar` does not yet \
         exist",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![&baz_exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `baz` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &baz_exhaustive_space,
            candidate: [(baz, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `baz.A`, the single satisfying candidate of the \
         exhaustive space of `baz`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `baz.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1), exists by (2) now that the valuation assigns `baz.A`, and has no vacuous \
         states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![&bar_exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &bar_exhaustive_space,
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of the \
         exhaustive space of `bar`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (bar, a), (baz, a)].into(),
            obligations: vec![&ontological, &statewise],
        }),
        found: search.active.as_ref(),
        "expected (2) and (1), the requirements incurred by `bar.A`, to become the obligations of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&ontological)),
        found: search.next(),
        "expected the branch to dismiss obligation (2), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (bar, a), (baz, a)].into(),
            obligations: vec![&statewise],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (2) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(&statewise)),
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

/// In this model, with two entitlements, the enclosing peripheral of `bar` exists only when the valuation
/// assigns `baz.A`, so `baz` is relevant whenever `bar` is, demonstrating that the search adopts the
/// exhaustive spaces of the fields determining whether the enclosing peripheral of a relevant field
/// exists. (*See
/// [`relevant_peripheral_existence`](three_entitlements::coerced_by_entitlements::relevant_peripheral_existence) for
/// coercion by entitlements.*)
///
/// ```text
/// bar.A        --(1)--> foo.A
/// peripheral q --(2)--> baz.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation  step                  valuation              obligations
///             start                 {}                     [foo.B]
/// foo.B       extend                {foo.B}                []
///             adopt exhaustive      {foo.B}                [baz.A]
/// baz.A       extend                {foo.B, baz.A}         []
///             adopt exhaustive      {foo.B, baz.A}         [bar.A]
/// bar.A       extend                {foo.B, baz.A, bar.A}  [(2), (1)]
/// (2)         dismiss               {foo.B, baz.A, bar.A}  [(1)]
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
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A"]);
    let (bar, [bar_a]) = enumerated_field(&mut model, s, "bar", ["A"]);

    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));
    model[q].ontological_entitlements = Some(requires([[(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let baz_exhaustive_space = NormalSpace::new([normal([(baz, &[a])])]);
    let bar_exhaustive_space = NormalSpace::new([normal([(bar, &[a])])]);
    let statewise = NormalSpace::new([normal([(foo, &[a])])]);
    let ontological = NormalSpace::new([normal([(baz, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of \
         obligation `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(baz)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `baz`, as `baz` is relevant to the \
         valuation by (2) through `bar`, exists, and has no vacuous states, while `bar` does not yet \
         exist",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![&baz_exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `baz` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &baz_exhaustive_space,
            candidate: [(baz, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `baz.A`, the single satisfying candidate of the \
         exhaustive space of `baz`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `baz.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1), exists by (2) now that the valuation assigns `baz.A`, and has no vacuous \
         states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a)].into(),
            obligations: vec![&bar_exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &bar_exhaustive_space,
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of the \
         exhaustive space of `bar`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a), (bar, a)].into(),
            obligations: vec![&ontological, &statewise],
        }),
        found: search.active.as_ref(),
        "expected (2) and (1), the requirements incurred by `bar.A`, to become the obligations of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&ontological)),
        found: search.next(),
        "expected the branch to dismiss obligation (2), as the valuation, assigning `baz.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (baz, a), (bar, a)].into(),
            obligations: vec![&statewise],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (2) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(&statewise)),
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

/// In this model, with two entitlements, `qux` exists only when the valuation assigns `foo.A`, so by
/// (1) `qux` is relevant to a valuation assigning `foo.A`, demonstrating that a field whose existence
/// depends on a relevant field is relevant. (*See
/// [`relevant_conditional_field`](three_entitlements::coerced_by_entitlements::relevant_conditional_field) for coercion
/// by entitlements.*)
///
/// ```text
/// field qux --(1)--> foo.A
/// qux.A     --(2)--> bang.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step              valuation               obligations
///             start             {}                      [foo.A]
/// foo.A       extend            {foo.A}                 []
///             adopt exhaustive  {foo.A}                 [qux.A]
/// qux.A       extend            {foo.A, qux.A}          [(1), (2)]
/// (1)         dismiss           {foo.A, qux.A}          [(2)]
/// (2)         extend            {foo.A, bang.A, qux.A}  []
///             finish            {foo.A, bang.A, qux.A}
/// ```
#[test]
fn relevant_conditional_field() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a]) = enumerated_field(&mut model, r, "qux", ["A"]);

    model[qux].ontological_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a])])]);
    let ontological = NormalSpace::new([normal([(foo, &[a])])]);
    let statewise = NormalSpace::new([normal([(bang, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of \
         obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `foo.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the \
         valuation by (1), exists by (1), and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![&exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &exhaustive_space,
            candidate: [(qux, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `qux.A`, the single satisfying candidate of the \
         exhaustive space of `qux`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![&ontological, &statewise],
        }),
        found: search.active.as_ref(),
        "expected (1) and (2), the requirements incurred by `qux.A`, to become the obligations of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&ontological)),
        found: search.next(),
        "expected the branch to dismiss obligation (1), as the valuation, assigning `foo.A`, satisfies \
         it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (qux, a)].into(),
            obligations: vec![&statewise],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (1) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &statewise,
            candidate: [(bang, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.A`, the single satisfying candidate of \
         obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bang, a), (qux, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `bang.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (bang, a), (qux, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with two entitlements, `qux` is volatile only when the valuation assigns `foo.A`, so
/// by (1) `qux` is relevant to a valuation assigning `foo.B`, demonstrating that a field whose
/// volatility depends on a relevant field is relevant. (*See
/// [`relevant_volatile_field`](three_entitlements::coerced_by_entitlements::relevant_volatile_field) for coercion by
/// entitlements.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// ```
///
/// The search for `foo.B`:
///
/// ```text
/// obligation     step              valuation               obligations
///                start             {}                      [foo.B]
/// foo.B          extend            {foo.B}                 []
///                adopt exhaustive  {foo.B}                 [qux.A | foo.A]
/// qux.A | foo.A  extend            {foo.B, qux.A}          [(2)]
/// (2)            extend            {foo.B, bang.A, qux.A}  []
///                finish            {foo.B, bang.A, qux.A}
/// ```
#[test]
fn relevant_volatile_field() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a]) = enumerated_field(&mut model, r, "qux", ["A"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a])]), normal([(foo, &[a])])]);
    let statewise = NormalSpace::new([normal([(bang, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.B` to start with the empty valuation, with `foo.B` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.B`, the single satisfying candidate of \
         obligation `foo.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `foo.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the \
         valuation by (1), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b)].into(),
            obligations: vec![&exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &exhaustive_space,
            candidate: [(qux, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `qux.A`, the single satisfying candidate of the \
         exhaustive space of `qux`, as the valuation, assigning `foo.B`, contradicts the pattern of \
         (1)",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (qux, a)].into(),
            obligations: vec![&statewise],
        }),
        found: search.active.as_ref(),
        "expected (2), the requirement incurred by `qux.A`, to become the only obligation of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &statewise,
            candidate: [(bang, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.A`, the single satisfying candidate of \
         obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, b), (bang, a), (qux, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `bang.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, b), (bang, a), (qux, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with two entitlements, `qux` is volatile when the valuation assigns `foo.A`, so its
/// exhaustive space is satisfied without `qux` inhabiting a state, demonstrating that the search does
/// not assign a state to a volatile field. (*See
/// [`volatile_exhaustive_space`](three_entitlements::coerced_by_entitlements::volatile_exhaustive_space) for coercion
/// by entitlements.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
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
fn volatile_exhaustive_space() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a]) = enumerated_field(&mut model, r, "qux", ["A"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only \
         obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of \
         obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `foo.A` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as `qux`, though relevant to the valuation by (1), is \
         volatile by (1), satisfying its exhaustive space without inhabiting a state",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with two entitlements, the only state of `qux` contradicts the query, so the branch assigning it
/// is abandoned, demonstrating that the search may satisfy the exhaustive space of a field with modality
/// `VolatileStore` by extending the valuation to make the field volatile. (*See
/// [`volatility_candidate`](three_entitlements::coerced_by_entitlements::volatility_candidate) for coercion by
/// entitlements.*)
///
/// ```text
/// volatile qux --(1)--> foo.A
/// qux.A        --(2)--> bang.A
/// ```
///
/// The search for `bang.B`:
///
/// ```text
/// obligation     step                  valuation        obligations      branches
///                start                 {}               [bang.B]         []
/// bang.B         extend                {bang.B}         []               []
///                adopt exhaustive      {bang.B}         [qux.A | foo.A]  []
/// qux.A | foo.A  fork                  {bang.B, qux.A}  [(2)]            [{foo.A, bang.B}]
/// (2)            abandon contradicted                                    [{foo.A, bang.B}]
///                resume                {foo.A, bang.B}  []               []
///                finish                {foo.A, bang.B}
/// ```
#[test]
fn volatility_candidate() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
    let (qux, [qux_a]) = enumerated_field(&mut model, r, "qux", ["A"]);

    model[qux].access_modality = spanned(access_modality::VolatileStore);
    model[qux].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
    model[qux]
        .statewise_entitlements
        .insert(qux_a, requires([[(bang, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(bang, &[b])])]);
    let exhaustive_space = NormalSpace::new([normal([(qux, &[a])]), normal([(foo, &[a])])]);
    let qux_a_requirement = NormalSpace::new([normal([(bang, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `bang.B` to start with the empty valuation, with `bang.B` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(bang, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bang.B`, the single satisfying candidate of obligation `bang.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(bang, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the branch to have no obligations, as `bang.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AdoptExhaustive(qux)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `qux`, as `qux` is relevant to the valuation by (2), \
         exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(bang, b)].into(),
            obligations: vec![&exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `qux` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: &exhaustive_space,
            candidates: vec![[(foo, a)].into(), [(qux, a)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `qux` has two satisfying candidates, `foo.A` and \
         `qux.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(bang, b), (qux, a)].into(),
            obligations: vec![&qux_a_requirement],
        }),
        found: search.active.as_ref(),
        "expected the fork extended by `qux.A`, the last candidate, to become the active branch, with (2), the \
         requirement incurred by `qux.A`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: [Branch {
            valuation: [(foo, a), (bang, b)].into(),
            obligations: vec![],
        }]
        .as_slice(),
        found: search.stack.as_slice(),
        "expected the fork extended by `foo.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(&qux_a_requirement)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bang.B`, contradicts obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.active.as_ref(),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `foo.A`, the branch most recently added to the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bang, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the fork extended by `foo.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new().as_slice(),
        found: search.stack.as_slice(),
        "expected no branches to remain on the stack once the fork extended by `foo.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Finish([(foo, a), (bang, b)].into())),
        found: search.next(),
        "expected the branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}
