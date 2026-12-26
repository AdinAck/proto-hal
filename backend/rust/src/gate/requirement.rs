//! The entitlements a gate requires to be satisfied.

use itertools::Itertools as _;
use model::{Model, entitlement::Space, field::FieldId};
use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::{Result, spanned::Spanned as _};

use super::{
    diagnostic,
    interaction::{Interaction, Kind},
    state::State,
};
use crate::entitlement::{
    AFFORDANCE, HARDWARE_AFFORDANCE, STATEWISE, hardware_affordance_fields, implicated_fields,
    resources_name, statewise_fields,
};

/// The entitlements of a field that must be satisfied at a point within the gate, as a
/// [trait](crate#entitlements) the resources of fields must implement.
#[derive(Debug, PartialEq, Eq)]
pub struct Requirement<'a> {
    /// The name of the trait.
    pub name: &'static str,
    /// The interaction with the field imposing the entitlements.
    pub interaction: &'a Interaction<'a>,
    /// The stasis of each field whose resource must implement the trait, in the order the fields were added to the
    /// model, or `None` for a field the gate doesn't contain.
    pub fields: Vec<(FieldId, Option<Stasis<'a>>)>,
}

/// What is statically known of a field at a point within a gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stasis<'a> {
    /// The field is dynamic.
    Dynamic,
    /// The field inhabits the state of the resource passed by the associated interaction, as the gate has not
    /// transitioned the field.
    Unchanged(&'a Interaction<'a>),
    /// The field inhabits the destination of the associated static transition, which the gate has performed.
    Transitioned(&'a Interaction<'a>),
}

impl<'a> Requirement<'a> {
    /// Require the affordance entitlements of the field that the provided interaction writes to, where the provided
    /// function determines the stasis of a field before the write. If the field doesn't impose such entitlements,
    /// returns `None`. If the gate contains too few fields to satisfy them, returns an error.
    pub fn affordance(
        interaction: &'a Interaction<'a>,
        stasis: impl Fn(FieldId) -> Option<Stasis<'a>>,
        model: &Model,
    ) -> Result<Option<Self>> {
        let field = &model[interaction.field];
        let Some(space) = &field.affordance_entitlements else {
            return Ok(None);
        };

        require_fields(interaction, space, &stasis, model)?;

        Ok(Some(Self {
            name: AFFORDANCE,
            interaction,
            fields: implicated_fields(space)
                .into_iter()
                .map(|field| (field, stasis(field)))
                .collect(),
        }))
    }

    /// Require the statewise entitlements of the field of the provided interaction, where the provided function
    /// determines the stasis of a field after a transition. If the field enters a state whose entitlements the gate
    /// contains too few fields to satisfy, returns an error.
    pub fn statewise(
        interaction: &'a Interaction<'a>,
        stasis: impl Fn(FieldId) -> Option<Stasis<'a>>,
        model: &Model,
    ) -> Result<Self> {
        let field = &model[interaction.field];

        if let Some(Stasis::Transitioned(Interaction {
            kind: Kind::Static(State::Variant { variant, .. }),
            ..
        })) = stasis(interaction.field)
            && let Some(space) = field.statewise_entitlements.get(variant)
        {
            require_fields(interaction, space, &stasis, model)?;
        }

        Ok(Self {
            name: STATEWISE,
            interaction,
            fields: statewise_fields(interaction.field, model)
                .into_iter()
                .map(|field| (field, stasis(field)))
                .collect(),
        })
    }

    /// Require that hardware cannot write to the field of the provided interaction unless the field is dynamic, where
    /// the provided function determines the stasis of a field after a transition. If the field doesn't impose
    /// hardware affordance entitlements, returns `None`.
    pub fn hardware_affordance(
        interaction: &'a Interaction<'a>,
        stasis: impl Fn(FieldId) -> Option<Stasis<'a>>,
        model: &Model,
    ) -> Option<Self> {
        let field = interaction.field;
        let space = model[field].hardware_affordance_entitlements.as_ref()?;

        Some(Self {
            name: HARDWARE_AFFORDANCE,
            interaction,
            fields: hardware_affordance_fields(field, space)
                .into_iter()
                .map(|field| (field, stasis(field)))
                .collect(),
        })
    }

    /// Determine whether the provided field affects the satisfaction of the requirement or not.
    pub fn contains(&self, field: FieldId) -> bool {
        self.fields
            .iter()
            .any(|&(contained, ..)| contained == field)
    }

    /// Render the predicate of the where clause of the gate, such as
    /// `foo::bar::baz::AffordanceResources<State__foo__bar__baz>: foo::bar::baz::Affordance`.
    pub fn render(&self, model: &Model) -> TokenStream {
        let path = &self.interaction.entry.path;
        let resources = resources_name(self.name);
        let name = format_ident!("{}", self.name);
        let states = self.fields.iter().map(|(.., stasis)| match stasis {
            None | Some(Stasis::Dynamic) => quote! { ::proto_hal::stasis::Dynamic },
            Some(Stasis::Unchanged(interaction)) => {
                let state = interaction.state(model);

                quote! { #state }
            }
            Some(Stasis::Transitioned(interaction)) => interaction
                .destination_ty(model)
                .expect("expected the interaction to be a static transition"),
        });

        // note: rustc displays unsatisfied requirements at the name of the field
        quote_spanned! { path.name().span()=> #path::#resources<#(#states),*>: #path::#name }
    }
}

/// Validate that the gate contains the fields implicated by at least one pattern of the provided space, which the
/// provided interaction requires to be satisfied. The provided function determines the stasis of a field.
fn require_fields<'a>(
    interaction: &Interaction,
    space: &Space,
    stasis: impl Fn(FieldId) -> Option<Stasis<'a>>,
    model: &Model,
) -> Result<()> {
    let omitted = space
        .patterns
        .iter()
        .map(|pattern| {
            pattern
                .entitlements
                .keys()
                .copied()
                .filter(|&field| stasis(field).is_none())
                .collect::<Vec<_>>()
        })
        .unique()
        .collect::<Vec<_>>();

    if omitted.iter().any(Vec::is_empty) {
        return Ok(());
    }

    Err(diagnostic::omitted_implicated_fields(
        interaction,
        omitted,
        space,
        model,
    ))
}
