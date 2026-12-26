//! Rendering entitlement spaces.
//!
//! An entitlement space is rendered as a [trait](crate#entitlements), implemented for the resources of the fields the
//! space implicates.
//!
//! # Cases
//!
//! Several patterns of a space may be satisfied simultaneously, but Rust doesn't permit implementations to overlap. The
//! patterns are thus split into *cases*, where exactly one case applies to any resources satisfying the space. For
//! example, where `foo` has the states `A` and `B`, the space `foo.A | bar.A` is satisfied in exactly the following
//! cases:
//! 1. `foo` inhabits `A`, irrespective of `bar`
//! 2. `foo` inhabits `B`, and `bar` inhabits `A`
//! 3. `foo` is dynamic, and `bar` inhabits `A`
//!
//! The [statewise](model::entitlement#statewise) entitlements of a field are rendered as a single trait, although each
//! state of the field may impose a space of its own. Which space must be satisfied depends on the state the field
//! inhabits, and if the field is dynamic, it could inhabit the value of any state, so all of the spaces must be
//! satisfied. For example, where `foo.A` requires `bar.A`, and `foo.B` requires `baz.A`, the trait of `foo` is
//! satisfied in exactly the following cases:
//! 1. `foo` inhabits `A`, and `bar` inhabits `A`, irrespective of `baz`
//! 2. `foo` inhabits `B`, and `baz` inhabits `A`, irrespective of `bar`
//! 3. `foo` is dynamic, and both `bar` and `baz` inhabit `A`

use std::{
    collections::{BTreeMap, BTreeSet},
    slice,
};

use itertools::Itertools as _;
use model::{
    Model, Word,
    entitlement::{Entitlement, Space},
    field::FieldId,
    variant::VariantId,
};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::{ToTokens as _, format_ident, quote};

use crate::{
    field::{self, numeric_state},
    path, tuple, variant,
};

/// The name of the trait rendered from an [affordance](model::entitlement#affordance) entitlement space.
pub const AFFORDANCE: &str = "Affordance";

/// The name of the trait rendered from the [statewise](model::entitlement#statewise) entitlement spaces of a field.
pub const STATEWISE: &str = "Statewise";

/// The name of the trait rendered from a [hardware affordance](model::entitlement#hardware-affordance) entitlement
/// space, implemented when hardware *cannot* invalidate the type-state of the field.
pub const HARDWARE_AFFORDANCE: &str = "HardwareAffordance";

/// A [trait](crate#entitlements) rendered from the entitlements of a field.
#[derive(Debug)]
pub struct Trait {
    /// The kind of the entitlements, such as "hardware affordance".
    pub kind: &'static str,
    /// The name of the trait.
    name: &'static str,
    /// The message of the error rustc emits for resources the trait is not implemented for.
    message: String,
    /// What the entitlements require, given as the notes of the error.
    requirements: Vec<String>,
    /// The fields whose resources the trait is implemented for, in the order they were added to the model.
    fields: BTreeSet<FieldId>,
    /// The cases in which the trait is implemented.
    cases: Vec<Case>,
}

/// The entitlements of a pattern, as the map corresponding each implicated field to its entitled states.
type Pattern = BTreeMap<FieldId, BTreeSet<Word>>;

/// A [case](self#cases), as the map corresponding fields to their inhabitance. The case applies irrespective of the
/// inhabitance of any other field.
type Case = BTreeMap<FieldId, Inhabitance>;

/// The type-state of a field, used to construct the implementations of [entitlement traits](crate#entitlements).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inhabitance {
    /// The field inhabits the associated state.
    State(Word),
    /// The field is numeric, and inhabits any one of its states.
    Static,
    /// The field is dynamic.
    Dynamic,
}

/// The traits rendered from the entitlements of the provided field.
///
/// # Panics
///
/// If an entitlement space cannot be split into [cases](self#cases), as rendering such spaces is not yet implemented.
pub fn traits(field: FieldId, model: &Model) -> Vec<Trait> {
    [
        Trait::affordance(field, model),
        Trait::statewise(field, model),
        Trait::hardware_affordance(field, model),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl Trait {
    /// The trait of the affordance entitlement space of the provided field. If the field doesn't impose such a space,
    /// returns `None`.
    fn affordance(field: FieldId, model: &Model) -> Option<Self> {
        let name = &*model[field].name;
        let space = model[field].affordance_entitlements.as_deref()?;

        Some(Self {
            kind: "affordance",
            name: AFFORDANCE,
            message: format!("affordance entitlements imposed by field `{name}` are not satisfied"),
            requirements: vec![format!(
                "writing to `{name}` requires `{}`",
                format_space(space, model)
            )],
            fields: implicated_fields(space),
            cases: cases(&[patterns(space)], model),
        })
    }

    /// The trait of the statewise entitlement spaces of the provided field. If the states of the field don't impose
    /// such spaces, returns `None`.
    fn statewise(field: FieldId, model: &Model) -> Option<Self> {
        let name = &*model[field].name;
        let requirements = model[field]
            .statewise_entitlements
            .iter()
            .map(|(&variant, space)| {
                format!(
                    "`{name}.{}` requires `{}`",
                    variant::type_name(&model[variant]),
                    format_space(space, model)
                )
            })
            .collect::<Vec<_>>();

        if requirements.is_empty() {
            None?
        }

        Some(Self {
            kind: "statewise",
            name: STATEWISE,
            message: format!("statewise entitlements imposed by field `{name}` are not satisfied"),
            requirements,
            fields: statewise_fields(field, model),
            cases: statewise_cases(field, model),
        })
    }

    /// The trait of the hardware affordance entitlement space of the provided field. If the field doesn't impose such a
    /// space, returns `None`.
    fn hardware_affordance(field: FieldId, model: &Model) -> Option<Self> {
        let name = &*model[field].name;
        let space = model[field].hardware_affordance_entitlements.as_deref()?;

        Some(Self {
            kind: "hardware affordance",
            name: HARDWARE_AFFORDANCE,
            message: format!("field `{name}` cannot statically inhabit this state"),
            requirements: vec![format!(
                "`{name}` can be static only if `{}` cannot be satisfied, as hardware may otherwise write to `{name}`",
                format_space(space, model)
            )],
            fields: hardware_affordance_fields(field, space),
            cases: hardware_affordance_cases(field, space, model),
        })
    }

    /// The number of implementations of the trait.
    pub fn implementations(&self) -> usize {
        self.cases.len()
    }

    /// Render the trait, implemented for the resources of its fields in each of its cases.
    ///
    /// For example, the following is rendered from affordance entitlement space `bar.A | baz.A`, where `bar` and `baz`
    /// have states `A` and `B`, with the paths to the modules of the fields shortened:
    ///
    /// ```ignore
    /// pub trait Affordance {}
    /// pub type AffordanceResources<S0, S1> = (bar::Bar<S0>, baz::Baz<S1>);
    ///
    /// impl<S1> Affordance for AffordanceResources<bar::A, S1> {}
    /// impl Affordance for AffordanceResources<bar::B, baz::A> {}
    /// impl Affordance for AffordanceResources<::proto_hal::stasis::Dynamic, baz::A> {}
    /// ```
    pub fn render(&self, model: &Model) -> TokenStream {
        let parameters = self
            .fields
            .iter()
            .map(|&field| (field, format_ident!("S{}", usize::from(field))))
            .collect::<BTreeMap<_, _>>();

        let resources = resources_name(self.name);
        let name = format_ident!("{}", self.name);
        let message = &self.message;
        let ty = tuple(parameters.iter().map(|(&field, state)| {
            let module = module(field, model);
            let ty = field::type_name(&model[field]);

            quote! { #module::#ty<#state> }
        }));
        let implementations = self.cases.iter().map(|case| {
            let generics = parameters
                .iter()
                .filter_map(|(field, state)| match case.get(field) {
                    None => Some(state.to_token_stream()),
                    Some(Inhabitance::Static) => {
                        let (.., ty) = numeric_state(&model[*field]);

                        Some(quote! { const #state: #ty })
                    }
                    Some(Inhabitance::State(..) | Inhabitance::Dynamic) => None,
                });
            let arguments = parameters
                .iter()
                .map(|(&field, state)| match case.get(&field) {
                    Some(inhabitance) => inhabitance.ty(field, state, model),
                    None => state.to_token_stream(),
                });

            quote! { impl<#(#generics),*> #name for #resources<#(#arguments),*> {} }
        });

        let resources_docs = format!(
            " Implemented for resources of type `{}`, according to the following entitlements:",
            format_resources(parameters.keys().copied(), model)
        );
        let states = parameters.values();
        let docs = self
            .requirements
            .iter()
            .map(|requirement| format!(" - {requirement}"));
        // note: braces delimit the parameters of the attribute
        let notes = self
            .requirements
            .iter()
            .map(|requirement| requirement.replace('{', "{{").replace('}', "}}"));

        quote! {
            #[doc = #resources_docs]
            #(#[doc = #docs])*
            ///
            /// (*See [generated traits](proto_hal::stasis#generated-traits)*)
            #[diagnostic::on_unimplemented(
                message = #message,
                label = "found `{Self}`",
                #(note = #notes),*
            )]
            pub trait #name {}

            #[doc(hidden)]
            pub type #resources<#(#states),*> = #ty;

            #(#implementations)*
        }
    }
}

/// Format the type of the resources of the provided fields, such as `foo::bar::baz::Baz<_>`, or a tuple of such types
/// if several fields are provided.
fn format_resources(fields: impl IntoIterator<Item = FieldId>, model: &Model) -> String {
    let resources = fields
        .into_iter()
        .map(|field| {
            format!(
                "{}::{}<_>",
                path(field, model).iter().format("::"),
                field::type_name(&model[field])
            )
        })
        .collect::<Vec<_>>();

    match &*resources {
        [resource] => resource.clone(),
        resources => format!("({})", resources.join(", ")),
    }
}

/// The name of the type of the resources that the trait with the provided name is implemented for, generic over the
/// states of the [implicated fields](implicated_fields).
pub fn resources_name(name: &str) -> Ident {
    format_ident!("{name}Resources")
}

/// The fields whose states determine whether the [trait](crate#entitlements) of the statewise entitlements of the
/// provided field is implemented, namely the field and those the entitlements implicate, in the order they were added
/// to the model.
pub fn statewise_fields(field: FieldId, model: &Model) -> BTreeSet<FieldId> {
    model[field]
        .statewise_entitlements
        .values()
        .flat_map(|space| implicated_fields(space))
        .chain([field])
        .collect()
}

/// The fields whose states determine whether the [trait](crate#entitlements) of the provided hardware affordance
/// entitlement space of the provided field is implemented, namely the field and those the space implicates, in the
/// order they were added to the model.
pub fn hardware_affordance_fields(field: FieldId, space: &Space) -> BTreeSet<FieldId> {
    implicated_fields(space)
        .into_iter()
        .chain([field])
        .collect()
}

/// The fields implicated by the provided space, in the order they were added to the model.
pub fn implicated_fields(space: &Space) -> BTreeSet<FieldId> {
    space
        .patterns
        .iter()
        .flat_map(|pattern| pattern.entitlements.keys().copied())
        .collect()
}

/// The [cases](self#cases) in which the statewise entitlements of the provided field are satisfied. In each state, the
/// field requires the space the state imposes to be satisfied, if applicable. A dynamic field may inhabit a value
/// corresponding to any of its states, so the field requires the space of each to be satisfied.
///
/// # Panics
///
/// If the spaces cannot be split, as described by [`cases`].
fn statewise_cases(field: FieldId, model: &Model) -> Vec<Case> {
    let spaces = model[field]
        .statewise_entitlements
        .iter()
        .map(|(&variant, space)| {
            let state = *model[variant].discriminant;

            (
                state,
                assume(&patterns(space), field, Inhabitance::State(state)),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let states = states(field, model)
        .expect("expected a field imposing statewise entitlements to be enumerated")
        .into_iter()
        .flat_map(|state| {
            let imposed = spaces.get(&state).map(slice::from_ref).unwrap_or_default();

            assuming(field, Inhabitance::State(state), cases(imposed, model))
        });
    let spaces = spaces.values().cloned().collect::<Vec<_>>();
    let dynamic = assuming(field, Inhabitance::Dynamic, cases(&spaces, model));

    states.chain(dynamic).collect()
}

/// The [cases](self#cases) in which the provided field can have the state its resource claims, where the provided space
/// is the hardware affordance entitlement space of the field. A dynamic field has no state, so the case applies
/// irrespective of the implicated fields. A static field requires that hardware cannot write to the field, meaning that
/// each pattern of the space implicates a static field inhabiting a state the pattern doesn't entitle.
///
/// # Panics
///
/// If what each pattern requires cannot be split, as described by [`cases`].
fn hardware_affordance_cases(field: FieldId, space: &Space, model: &Model) -> Vec<Case> {
    // a numeric field has too many states that are not entitled to consider
    let unsatisfied = patterns(space)
        .into_iter()
        .map(|pattern| {
            pattern
                .into_iter()
                .filter_map(|(implicated, entitled)| {
                    let states = states(implicated, model)?
                        .into_iter()
                        .collect::<BTreeSet<_>>();

                    Some(Pattern::from([(implicated, &states - &entitled)]))
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let inhabitances = match states(field, model) {
        Some(states) => states.into_iter().map(Inhabitance::State).collect(),
        None => vec![Inhabitance::Static],
    };

    inhabitances
        .into_iter()
        .flat_map(|inhabitance| {
            let remaining = unsatisfied
                .iter()
                .map(|patterns| assume(patterns, field, inhabitance))
                .collect::<Vec<_>>();

            assuming(field, inhabitance, cases(&remaining, model))
        })
        .chain([Case::from([(field, Inhabitance::Dynamic)])])
        .collect()
}

/// Split the provided spaces, each provided as its patterns, into the [cases](self#cases) in which all of them are
/// satisfied.
///
/// # Panics
///
/// If the spaces cannot be split, as each implicated field is numeric, and is not implicated by each pattern of any
/// space.
fn cases(spaces: &[Vec<Pattern>], model: &Model) -> Vec<Case> {
    // a space containing the empty pattern is satisfied irrespective of the remaining fields
    let spaces = spaces
        .iter()
        .filter(|patterns| !patterns.iter().any(BTreeMap::is_empty))
        .collect::<Vec<_>>();

    if spaces.is_empty() {
        return vec![Case::new()];
    }

    if spaces.iter().any(|patterns| patterns.is_empty()) {
        return Vec::new();
    }

    // 1. choose the field to split by, as the one with the fewest inhabitances to consider
    let (field, inhabitances) = spaces
        .iter()
        .flat_map(|patterns| patterns.iter().flat_map(BTreeMap::keys))
        .filter_map(|&field| Some((field, inhabitances(field, &spaces, model)?)))
        .min_by_key(|(.., inhabitances)| inhabitances.len())
        .unwrap_or_else(|| {
            unimplemented!("entitlement spaces with patterns implicating different numeric fields")
        });

    // 2. for each inhabitance, split what remains of the spaces
    inhabitances
        .into_iter()
        .flat_map(|inhabitance| {
            let remaining = spaces
                .iter()
                .map(|patterns| assume(patterns, field, inhabitance))
                .collect::<Vec<_>>();

            assuming(field, inhabitance, cases(&remaining, model))
        })
        .collect()
}

/// What remains of the provided patterns once the provided field has the provided inhabitance, namely the patterns that
/// can still be satisfied, without the entitlements implicating the field.
fn assume(patterns: &[Pattern], field: FieldId, inhabitance: Inhabitance) -> Vec<Pattern> {
    patterns
        .iter()
        .filter(|pattern| match (pattern.get(&field), inhabitance) {
            (Some(states), Inhabitance::State(state)) => states.contains(&state),
            (Some(..), Inhabitance::Static | Inhabitance::Dynamic) => false,
            (None, ..) => true,
        })
        .map(|pattern| {
            let mut pattern = pattern.clone();
            pattern.remove(&field);

            pattern
        })
        .collect()
}

/// Constrain each of the provided cases to the provided field having the provided inhabitance.
fn assuming(field: FieldId, inhabitance: Inhabitance, mut cases: Vec<Case>) -> Vec<Case> {
    for case in &mut cases {
        case.insert(field, inhabitance);
    }

    cases
}

/// What the provided field may inhabit while all of the provided spaces are satisfied. If no space implicates the field
/// in each of its patterns, and the field has too many states to consider, returns `None`.
fn inhabitances(
    field: FieldId,
    spaces: &[&Vec<Pattern>],
    model: &Model,
) -> Option<Vec<Inhabitance>> {
    let required = spaces
        .iter()
        .filter_map(|patterns| {
            let entitled = patterns
                .iter()
                .map(|pattern| pattern.get(&field))
                .collect::<Option<Vec<_>>>()?;

            Some(entitled.into_iter().flatten().copied().collect())
        })
        .reduce(|required: BTreeSet<_>, entitled| &required & &entitled);

    Some(match required {
        Some(states) => states.into_iter().map(Inhabitance::State).collect(),
        None => states(field, model)?
            .into_iter()
            .map(Inhabitance::State)
            .chain([Inhabitance::Dynamic])
            .collect(),
    })
}

/// The states of the provided field. If the field has too many states to consider, returns `None`.
fn states(field: FieldId, model: &Model) -> Option<Vec<Word>> {
    let properties = &model[field];

    match properties.schema {
        Some(schema) => Some(
            model
                .agnostic_variants(*schema)
                .map(|variant| *model[variant].discriminant)
                .collect(),
        ),
        None if properties.domain.width() == 1 => Some(vec![0, 1]),
        None => None,
    }
}

impl Inhabitance {
    /// The type corresponding to the inhabitance of the provided field, as the parameter of its resource, where the
    /// provided generic parameter represents the value of a field that inhabits any one of its states. For example, the
    /// type corresponding to state `4` of a numeric field is `::proto_hal::stasis::UInt8<4>`.
    fn ty(self, field: FieldId, parameter: &Ident, model: &Model) -> TokenStream {
        let value = match self {
            Self::Dynamic => return quote! { ::proto_hal::stasis::Dynamic },
            Self::Static => parameter.to_token_stream(),
            Self::State(state) => {
                if let Some(variant) = identified_variant(field, state, model) {
                    let module = module(field, model);
                    let ty = variant::type_name(&model[variant]);

                    return quote! { #module::#ty };
                }

                match model[field].domain.width() {
                    1 => (state != 0).to_token_stream(),
                    _ => Literal::u64_unsuffixed(state).to_token_stream(),
                }
            }
        };
        let (constructor, ..) = numeric_state(&model[field]);

        quote! { ::proto_hal::stasis::#constructor<#value> }
    }
}

/// The path to the module of the provided field, relative to the module of any field, such as
/// `super::super::super::foo::bar::baz`.
fn module(field: FieldId, model: &Model) -> TokenStream {
    let path = path(field, model);

    quote! { super::super::super::#(#path)::* }
}

/// The patterns of the provided space.
fn patterns(space: &Space) -> Vec<Pattern> {
    space
        .patterns
        .iter()
        .map(|pattern| {
            pattern
                .entitlements
                .iter()
                .map(|(&field, entitlement)| {
                    (field, entitlement.states().map(|state| *state).collect())
                })
                .collect()
        })
        .collect()
}

/// Display the provided space for use in documentation and error messages, naming the states of enumerated fields by
/// their types, such as "foo.A & bar.{A, B} | baz.3".
pub fn format_space(space: &Space, model: &Model) -> String {
    space
        .patterns
        .iter()
        .map(|pattern| {
            pattern
                .entitlements
                .iter()
                .map(|(&field, entitlement)| format_entitlement(field, entitlement, model))
                .join(" & ")
        })
        .join(" | ")
}

/// Display the provided entitlement implicating the provided field, naming the states of an enumerated field by their
/// types, such as "foo.{A, B}".
fn format_entitlement(field: FieldId, entitlement: &Entitlement, model: &Model) -> String {
    let name = &*model[field].name;
    let states = entitlement
        .states()
        .map(|state| match identified_variant(field, *state, model) {
            Some(variant) => variant::type_name(&model[variant]).to_string(),
            None => state.to_string(),
        })
        .collect::<Vec<_>>();

    match states.as_slice() {
        [state] => format!("{name}.{state}"),
        states => format!("{name}.{{{}}}", states.join(", ")),
    }
}

/// The variant corresponding to the provided state of the provided field. If the field is numeric, returns `None`.
///
/// # Panics
///
/// If the field is enumerated, and the provided value is not one of its states.
fn identified_variant(field: FieldId, state: Word, model: &Model) -> Option<VariantId> {
    let variant = model
        .agnostic_variants(*model[field].schema?)
        .find(|&variant| *model[variant].discriminant == state)
        .expect("expected the state to have a corresponding variant");

    Some(variant)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use model::{
        Model,
        field::{Domain, Field, FieldId, access_modality::Store},
        schema::Schema,
    };
    use quote::{format_ident, quote};

    use super::Inhabitance::{self, Dynamic, State, Static};
    use crate::tests::{SPAN, field, peripheral, register, space, spanned, variant};

    /// In this model, enumerated fields `foo` and `bar` have the states `A`, `B`, and `C`, and field `baz` is numeric,
    /// demonstrating that at most one case of a space applies to any resources, and that a case constrains only the
    /// fields determining whether it applies.
    #[test]
    fn cases() {
        let (model, [foo, bar, baz]) = model();
        let [a, b, c] = [0, 1, 2];

        for (patterns, expected, reason) in [
            (
                vec![],
                vec![],
                "a space without patterns cannot be satisfied",
            ),
            (
                vec![vec![]],
                vec![vec![]],
                "the empty pattern is satisfied irrespective of any field",
            ),
            (
                vec![vec![(foo, vec![a, b]), (baz, vec![3])]],
                vec![
                    vec![(foo, State(a)), (baz, State(3))],
                    vec![(foo, State(b)), (baz, State(3))],
                ],
                "each entitled state of `foo` satisfies the pattern along with `baz.3`",
            ),
            (
                vec![vec![(foo, vec![a])], vec![(foo, vec![b]), (bar, vec![c])]],
                vec![
                    vec![(foo, State(a))],
                    vec![(foo, State(b)), (bar, State(c))],
                ],
                "`foo` determines which pattern may be satisfied",
            ),
            (
                vec![vec![(foo, vec![a])], vec![(baz, vec![3])]],
                vec![
                    vec![(foo, State(a))],
                    vec![(foo, State(b)), (baz, State(3))],
                    vec![(foo, State(c)), (baz, State(3))],
                    vec![(foo, Dynamic), (baz, State(3))],
                ],
                "`foo.A` satisfies the space irrespective of `baz`, and otherwise `baz.3` does",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: expected
                    .into_iter()
                    .map(|case| case.into_iter().collect())
                    .collect::<Vec<BTreeMap<FieldId, Inhabitance>>>(),
                found: super::cases(&[super::patterns(&space(patterns))], &model),
                "expected the cases to be as such, as {reason}",
            );
        }
    }

    /// In this model, two states of field `foo` impose statewise entitlements implicating enumerated field `bar` and
    /// numeric field `baz`, demonstrating that a static field requires the space of its state to be satisfied, and that
    /// a dynamic field requires the spaces of all states to be satisfied simultaneously:
    ///
    /// ```text
    /// foo.A --(1)--> bar.{A, B}
    /// foo.B --(2)--> bar.A | baz.3
    /// ```
    #[test]
    fn statewise_cases() {
        let (mut model, [foo, bar, baz]) = model();
        let [a, b, c] = [0, 1, 2];
        let schema = model[foo].schema.expect("expected `foo` to be enumerated");
        let variants = model.variants(*schema).collect::<Vec<_>>();

        model[foo].statewise_entitlements = [
            (variants[0], spanned(space([vec![(bar, vec![a, b])]]))),
            (
                variants[1],
                spanned(space([vec![(bar, vec![a])], vec![(baz, vec![3])]])),
            ),
        ]
        .into();

        let cases = super::statewise_cases(foo, &model);

        for (inhabitance, expected, reason) in [
            (
                State(a),
                vec![vec![(bar, State(a))], vec![(bar, State(b))]],
                "`foo.A` requires (1)",
            ),
            (
                State(b),
                vec![
                    vec![(bar, State(a))],
                    vec![(bar, State(b)), (baz, State(3))],
                    vec![(bar, State(c)), (baz, State(3))],
                    vec![(bar, Dynamic), (baz, State(3))],
                ],
                "`foo.B` requires (2)",
            ),
            (State(c), vec![vec![]], "`foo.C` has no requirements"),
            (
                Dynamic,
                vec![
                    vec![(bar, State(a))],
                    vec![(bar, State(b)), (baz, State(3))],
                ],
                "`foo` may inhabit `A` or `B`, requiring both (1) and (2)",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: expected
                    .into_iter()
                    .map(|case| case.into_iter().chain([(foo, inhabitance)]).collect())
                    .collect::<Vec<BTreeMap<FieldId, Inhabitance>>>(),
                found: cases
                    .iter()
                    .filter(|case| case[&foo] == inhabitance)
                    .cloned()
                    .collect::<Vec<_>>(),
                "expected the cases where the inhabitance of `foo` is `{inhabitance:?}` to be as such, as {reason}",
            );
        }
    }

    /// In this model, hardware may write to enumerated field `foo` as described by (1) and (2), and to numeric field
    /// `baz` as described by (3), demonstrating that a static field requires each pattern to implicate a static field
    /// in a state the pattern doesn't entitle, and that a dynamic field requires nothing:
    ///
    /// ```text
    /// foo --(1)--> foo.B & bar.{A, B}
    /// foo --(2)--> bar.C & baz.3
    /// baz --(3)--> bar.A
    /// ```
    #[test]
    fn hardware_affordance_cases() {
        let (model, [foo, bar, baz]) = model();
        let [a, b, c] = [0, 1, 2];

        for (field, patterns, expected, reason) in [
            (
                foo,
                vec![
                    vec![(foo, vec![b]), (bar, vec![a, b])],
                    vec![(bar, vec![c]), (baz, vec![3])],
                ],
                vec![
                    vec![(foo, State(a)), (bar, State(a))],
                    vec![(foo, State(a)), (bar, State(b))],
                    vec![(foo, State(c)), (bar, State(a))],
                    vec![(foo, State(c)), (bar, State(b))],
                    vec![(foo, Dynamic)],
                ],
                "`foo` cannot statically inhabit `B` as (1) requires `bar.C`, which (2) excludes, irrespective of \
                 numeric field `baz`",
            ),
            (
                baz,
                vec![vec![(bar, vec![a])]],
                vec![
                    vec![(baz, Static), (bar, State(b))],
                    vec![(baz, Static), (bar, State(c))],
                    vec![(baz, Dynamic)],
                ],
                "each state of `baz` requires `bar` not to inhabit `A` by (3)",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: expected
                    .into_iter()
                    .map(|case| case.into_iter().collect())
                    .collect::<Vec<BTreeMap<FieldId, Inhabitance>>>(),
                found: super::hardware_affordance_cases(field, &space(patterns), &model),
                "expected the cases of field `{}` to be as such, as {reason}",
                *model[field].name,
            );
        }
    }

    /// In this model, field `foo` is enumerated, and field `baz` is numeric, demonstrating the type of the state
    /// inhabited by each kind of field.
    #[test]
    fn types() {
        let (model, [foo, _, baz]) = model();

        for (inhabitance, field, expected) in [
            (
                State(1),
                foo,
                quote! { super::super::super::bang::boom::foo::B },
            ),
            (State(3), baz, quote! { ::proto_hal::stasis::UInt8<3> }),
            (Static, baz, quote! { ::proto_hal::stasis::UInt8<S2> }),
            (Dynamic, foo, quote! { ::proto_hal::stasis::Dynamic }),
        ] {
            similar_asserts::assert_eq!(
                expected: expected.to_string(),
                found: inhabitance.ty(field, &format_ident!("S2"), &model).to_string(),
                "expected the type of a state to be named after its variant, or to be generic over its value",
            );
        }
    }

    /// In this model, enumerated field `foo` has the states `A` and `B`, and field `baz` is numeric, demonstrating that
    /// the states of a space are described by variant or by value.
    #[test]
    fn descriptions() {
        let (model, [foo, bar, baz]) = model();

        for (space, expected) in [
            (space([vec![(foo, vec![0, 1])]]), "foo.{A, B}"),
            (
                space([vec![(foo, vec![0]), (baz, vec![3])], vec![(bar, vec![2])]]),
                "foo.A & baz.3 | bar.C",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: super::format_space(&space, &model),
                "expected the space to be described as it would be written",
            );
        }
    }

    /// Create a model with store fields `foo`, `bar`, and `baz`. The first two expose the variants `A`, `B`, and `C`,
    /// in the order of their discriminants, and `baz` is numeric.
    fn model() -> (Model, [FieldId; 3]) {
        let mut model = Model::new(spanned(4));
        let schema = model.add_schema(Schema {
            name: None,
            docs: Vec::new(),
            span: SPAN,
        });

        for (name, discriminant) in [("A", 0), ("B", 1), ("C", 2)] {
            model.add_variant(schema, variant(name, discriminant));
        }

        let bang = model.add_peripheral(peripheral("bang", 0));
        let boom = model.add_register(bang, register("boom", 0));
        let fields = [
            ("foo", Some(spanned(schema))),
            ("bar", Some(spanned(schema))),
            ("baz", None),
        ]
        .map(|(name, schema)| {
            model.add_field(
                boom,
                Field {
                    schema,
                    domain: spanned(
                        Domain::new(2, 0).expect("expected `2:0` to be a valid domain"),
                    ),
                    ..field(name, 0, Store)
                },
            )
        });

        (model, fields)
    }
}
