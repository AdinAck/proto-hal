use super::*;

/// In this model, with one entitlement, either state of `bar` makes `foo` volatile, so `bar` is
/// relevant to a valuation assigning `foo.A`, demonstrating that the search adopts the exhaustive
/// spaces of the fields determining whether a relevant field is volatile. (*See
/// [`relevant_volatility`](one_entitlement::coerced_by_schema::relevant_volatility) for coercion by schema.*)
///
/// ```text
/// volatile foo --(1)--> bar.{A, B}
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step              valuation       obligations   branches
///             start             {}              [foo.A]       []
/// foo.A       extend            {foo.A}         []            []
///             adopt exhaustive  {foo.A}         [bar.{A, B}]  []
/// bar.{A, B}  fork              {foo.A, bar.B}  []            [{foo.A, bar.A}]
///             abandon volatile                                [{foo.A, bar.A}]
///             resume            {foo.A, bar.A}  []            []
///             abandon volatile
/// ```
#[test]
fn relevant_volatility() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a, b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let exhaustive_space = NormalSpace::new([normal([(bar, &[a, b])])]);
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
        expected: Some(Step::AdoptExhaustive(bar)),
        found: search.next(),
        "expected the branch to adopt the exhaustive space of `bar`, as `bar` is relevant to the \
         valuation by (1), exists, and has no vacuous states",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![&exhaustive_space],
        }),
        found: search.active.as_ref(),
        "expected the exhaustive space of `bar` to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: &exhaustive_space,
            candidates: vec![[(bar, a)].into(), [(bar, b)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as the exhaustive space of `bar` has two satisfying candidates, \
         `bar.A` and `bar.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, b)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the fork extended by `bar.B`, the last candidate, to become the active branch, with \
         no obligations, as `bar.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: [Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }]
        .as_slice(),
        found: search.stack.as_slice(),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonVolatile(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.A` alongside `bar.B`, \
         which makes `foo` volatile by (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.active.as_ref(),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `bar.A`, the branch most recently added to \
         the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the fork extended by `bar.A` to become the active branch",
    );

    similar_asserts::assert_eq!(
        expected: Vec::<Branch>::new().as_slice(),
        found: search.stack.as_slice(),
        "expected no branches to remain on the stack once the fork extended by `bar.A` is resumed",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonVolatile(foo)),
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
