mod coerced_by_entitlements;
mod coerced_by_schema;

use super::*;

/// In this model, with two entitlements, the extension made pursuant to one obligation also satisfies
/// another, which the active branch then dismisses, demonstrating that the search checks each obligation
/// against the valuation as the valuation grows. (*See
/// [`deferred_contradiction`](two_entitlements::deferred_contradiction) for the counterexample.*)
///
/// ```text
/// foo.A     --(1)--> bar.A
/// field foo --(2)--> bar.A | baz.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step     valuation       obligations
///             start    {}              [foo.A]
/// foo.A       extend   {foo.A}         [(2), (1)]
/// (1)         extend   {foo.A, bar.A}  [(2)]
/// (2)         dismiss  {foo.A, bar.A}  []
///             finish   {foo.A, bar.A}
/// ```
#[test]
fn deferred_dismissal() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[foo].ontological_entitlements = Some(requires([[(bar, &[a])], [(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let statewise = NormalSpace::new([normal([(bar, &[a])])]);
    let ontological = NormalSpace::new([normal([(bar, &[a])]), normal([(baz, &[a])])]);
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
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation \
         `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![&ontological, &statewise],
        }),
        found: search.active.as_ref(),
        "expected (2) and (1), the requirements incurred by `foo.A`, to become the obligations of the \
         branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &statewise,
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of obligation \
         (1), the most constrained obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![&ontological],
        }),
        found: search.active.as_ref(),
        "expected (2) to be the only remaining obligation of the branch, as `bar.A` incurs no additional \
         requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&ontological)),
        found: search.next(),
        "expected the branch to dismiss obligation (2), as the valuation, assigning `bar.A`, satisfies it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (2) from the branch, leaving the valuation unchanged",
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

/// In this model, with two entitlements, the extension made pursuant to one obligation contradicts another, so the
/// search abandons the branch, demonstrating that the search checks each obligation against the valuation as the
/// valuation grows. (*See [`deferred_dismissal`](two_entitlements::deferred_dismissal) for the counterexample.*)
///
/// ```text
/// foo.A     --(1)--> bar.A
/// field foo --(2)--> bar.B
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step                  valuation       obligations
///             start                 {}              [foo.A]
/// foo.A       extend                {foo.A}         [(2), (1)]
/// (2)         extend                {foo.A, bar.B}  [(1)]
/// (1)         abandon contradicted
/// ```
#[test]
fn deferred_contradiction() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let statewise = NormalSpace::new([normal([(bar, &[a])])]);
    let ontological = NormalSpace::new([normal([(bar, &[b])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![&ontological, &statewise],
        }),
        found: search.active.as_ref(),
        "expected (2) and (1), the requirements incurred by `foo.A`, to become the obligations of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &ontological,
            candidate: [(bar, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.B`, the single satisfying candidate of obligation (2)",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, b)].into(),
            obligations: vec![&statewise],
        }),
        found: search.active.as_ref(),
        "expected (1) to be the only remaining obligation of the branch, as `bar.B` incurs no additional requirements",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(&statewise)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `bar.B`, contradicts obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}

/// In this model, with two entitlements, the requirement of `bar.A` leads back to `foo.A`, which the valuation
/// already assigns, demonstrating that the search ends a cycle of requirements with a dismissal.
///
/// ```text
/// foo.A --(1)--> bar.A
/// bar.A --(2)--> foo.A
/// ```
///
/// The search for `foo.A`:
///
/// ```text
/// obligation  step     valuation       obligations
///             start    {}              [foo.A]
/// foo.A       extend   {foo.A}         [(1)]
/// (1)         extend   {foo.A, bar.A}  [(2)]
/// (2)         dismiss  {foo.A, bar.A}  []
///             finish   {foo.A, bar.A}
/// ```
#[test]
fn cycle() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));
    model[bar]
        .statewise_entitlements
        .insert(bar_a, requires([[(foo, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a])])]);
    let foo_requirement = NormalSpace::new([normal([(bar, &[a])])]);
    let bar_requirement = NormalSpace::new([normal([(foo, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A` to start with the empty valuation, with `foo.A` as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A`, the single satisfying candidate of obligation `foo.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a)].into(),
            obligations: vec![&foo_requirement],
        }),
        found: search.active.as_ref(),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &foo_requirement,
            candidate: [(bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `bar.A`, the single satisfying candidate of obligation (1)",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![&bar_requirement],
        }),
        found: search.active.as_ref(),
        "expected (2), the requirement incurred by `bar.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&bar_requirement)),
        found: search.next(),
        "expected the branch to dismiss obligation (2), as the valuation, assigning `foo.A`, satisfies it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (2) from the branch, leaving the valuation unchanged",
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

/// In this model, with two entitlements, the valuation of the last fork contradicts the requirement of a
/// state it assigns, demonstrating that the search resumes the fork waiting on the stack once the active
/// branch is abandoned.
///
/// ```text
///      foo.A
///        | (1)
///        v
/// bar.A | baz.A
///           | (2)
///           v
///         qux.A
/// ```
///
/// The search for `foo.A & qux.B`:
///
/// ```text
/// obligation     step                  valuation              obligations      branches
///                start                 {}                     [foo.A & qux.B]  []
/// foo.A & qux.B  extend                {foo.A, qux.B}         [(1)]            []
/// (1)            fork                  {foo.A, baz.A, qux.B}  [(2)]            [{foo.A, bar.A, qux.B}]
/// (2)            abandon contradicted                                          [{foo.A, bar.A, qux.B}]
///                resume                {foo.A, bar.A, qux.B}  []               []
///                finish                {foo.A, bar.A, qux.B}
/// ```
#[test]
fn resumption() {
    let mut model = Model::new(spanned(4));
    let [a, b] = [0, 1];

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, [baz_a, ..]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
    let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])], [(baz, &[a])]]));
    model[baz]
        .statewise_entitlements
        .insert(baz_a, requires([[(qux, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (qux, &[b])])]);
    let foo_a_requirement = NormalSpace::new([normal([(bar, &[a])]), normal([(baz, &[a])])]);
    let baz_a_requirement = NormalSpace::new([normal([(qux, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A & qux.B` to start with the empty valuation, with `foo.A & qux.B` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a), (qux, b)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & qux.B`, the single satisfying candidate of \
         obligation `foo.A & qux.B`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (qux, b)].into(),
            obligations: vec![&foo_a_requirement],
        }),
        found: search.active.as_ref(),
        "expected (1), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Fork {
            obligation: &foo_a_requirement,
            candidates: vec![[(bar, a)].into(), [(baz, a)].into()],
        }),
        found: search.next(),
        "expected the branch to fork, as obligation (1) has two satisfying candidates, `bar.A` and `baz.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (baz, a), (qux, b)].into(),
            obligations: vec![&baz_a_requirement],
        }),
        found: search.active.as_ref(),
        "expected the fork extended by `baz.A`, the last candidate, to become the active branch, with (2), \
         the requirement incurred by `baz.A`, as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: [Branch {
            valuation: [(foo, a), (bar, a), (qux, b)].into(),
            obligations: vec![],
        }]
        .as_slice(),
        found: search.stack.as_slice(),
        "expected the fork extended by `bar.A` to wait inactive on the stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonContradicted(&baz_a_requirement)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation, assigning `qux.B`, contradicts obligation \
         (2)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.active.as_ref(),
        "expected the abandonment to leave no branch active",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Resume),
        found: search.next(),
        "expected the search to resume the fork extended by `bar.A`, the branch most recently added to the \
         stack",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a), (qux, b)].into(),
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
        expected: Some(Step::Finish([(foo, a), (bar, a), (qux, b)].into())),
        found: search.next(),
        "expected the active branch to be satisfied, as it has no remaining obligations",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end once a branch is satisfied",
    );
}

/// In this model, with two entitlements, assigning `foo.A` alongside `bar.A` makes `foo` volatile while (2)
/// remains an obligation, demonstrating that the search abandons a branch assigning a state to a volatile
/// field before discharging its obligations.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// foo.A        --(2)--> baz.A
/// ```
///
/// The search for `foo.A & bar.A`:
///
/// ```text
/// obligation     step              valuation       obligations
///                start             {}              [foo.A & bar.A]
/// foo.A & bar.A  extend            {foo.A, bar.A}  [(2)]
///                abandon volatile
/// ```
#[test]
fn volatility_before_discharge() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
    let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(baz, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[a])])]);
    let requirement = NormalSpace::new([normal([(baz, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A & bar.A` to start with the empty valuation, with `foo.A & bar.A` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a), (bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.A`, the single satisfying candidate of \
         obligation `foo.A & bar.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![&requirement],
        }),
        found: search.active.as_ref(),
        "expected (2), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonVolatile(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.A` alongside `bar.A`, which \
         makes `foo` volatile by (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}

/// In this model, with two entitlements, assigning `foo.A` alongside `bar.A` makes `foo` volatile and
/// satisfies (2), demonstrating that the search dismisses obligations the valuation satisfies before
/// abandoning a branch assigning a state to a volatile field.
///
/// ```text
/// volatile foo --(1)--> bar.A
/// foo.A        --(2)--> bar.A
/// ```
///
/// The search for `foo.A & bar.A`:
///
/// ```text
/// obligation     step              valuation       obligations
///                start             {}              [foo.A & bar.A]
/// foo.A & bar.A  extend            {foo.A, bar.A}  [(2)]
/// (2)            dismiss           {foo.A, bar.A}  []
///                abandon volatile
/// ```
#[test]
fn dismissal_before_volatility() {
    let mut model = Model::new(spanned(4));
    let a = 0;

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));

    let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
    let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

    model[foo].access_modality = spanned(access_modality::VolatileStore);
    model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));
    model[foo]
        .statewise_entitlements
        .insert(foo_a, requires([[(bar, &[a])]]));

    let validation = Validation::new(&model);
    let query = NormalSpace::new([normal([(foo, &[a]), (bar, &[a])])]);
    let requirement = NormalSpace::new([normal([(bar, &[a])])]);
    let mut search = Search::new(&validation, &query);

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [].into(),
            obligations: vec![&query],
        }),
        found: search.active.as_ref(),
        "expected the search for `foo.A & bar.A` to start with the empty valuation, with `foo.A & bar.A` \
         as its only obligation",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Extend {
            obligation: &query,
            candidate: [(foo, a), (bar, a)].into(),
        }),
        found: search.next(),
        "expected the valuation to be extended by `foo.A & bar.A`, the single satisfying candidate of \
         obligation `foo.A & bar.A`",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![&requirement],
        }),
        found: search.active.as_ref(),
        "expected (2), the requirement incurred by `foo.A`, to become the only obligation of the branch",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::Dismiss(&requirement)),
        found: search.next(),
        "expected the branch to dismiss obligation (2), as the valuation, assigning `bar.A`, satisfies it",
    );

    similar_asserts::assert_eq!(
        expected: Some(&Branch {
            valuation: [(foo, a), (bar, a)].into(),
            obligations: vec![],
        }),
        found: search.active.as_ref(),
        "expected the dismissal to remove (2) from the branch, leaving the valuation unchanged",
    );

    similar_asserts::assert_eq!(
        expected: Some(Step::AbandonVolatile(foo)),
        found: search.next(),
        "expected the branch to be abandoned, as the valuation assigns `foo.A` alongside `bar.A`, which \
         makes `foo` volatile by (1)",
    );

    similar_asserts::assert_eq!(
        expected: None,
        found: search.next(),
        "expected the search to end, as no branch remains on the stack",
    );
}
