//! Validation that entitlement values are [states](crate::field#states) of the implicated fields, and that items impose
//! only the kinds of entitlement they can.

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use ::diagnostic::{Diagnostic, Diagnostics, Error, Warning};
use source::Spanned;

use super::duplicates;
use crate::{
    Model, Word, diagnostic,
    entitlement::{Entitlement, ImposedSpace, algebra::NormalSpace, graph::EntitlementGraph},
    field::{Field, FieldId, access_modality},
};

/// Validate the entitlements of the provided model, adding the diagnostics to be emitted to the provided diagnostics,
/// producing the entitlement graph without [tainted](crate::validation#tainting) fields.
pub fn validate(model: Model, diagnostics: &mut Diagnostics) -> EntitlementGraph {
    diagnostics.extend(model.unidentified_entitlements());
    diagnostics.extend(model.out_of_range_entitlements());
    diagnostics.extend(model.unresolvable_entitlements());
    diagnostics.extend(model.unpermitted_entitlement_spaces());
    diagnostics.extend(model.foreign_statewise_variants());
    diagnostics.extend(model.duplicate_states());

    let mut graph = EntitlementGraph::new(model);
    graph.remove_erroneous();
    graph
}

impl Model {
    /// Validate that the entitlement values of [enumerated](crate::field#numericity) fields identify a variant exposed
    /// by the implicated field.
    fn unidentified_entitlements(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_entitled_states()
            .filter(|(field, value)| {
                field.schema.is_some() && field.identified_variant(**value, self).is_none()
            })
            .map(|(field, value)| diagnostic::unidentified_entitlement(value, field))
    }

    /// Validate that the entitlement values of [numeric](crate::field#numericity) fields are representable by the
    /// [domain](crate#domain) of the implicated field.
    fn out_of_range_entitlements(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_entitled_states()
            .filter(|(field, value)| field.schema.is_none() && **value > field.domain.max_value())
            .map(|(field, value)| diagnostic::entitlement_out_of_range(value, field))
    }

    /// Validate that entitlements implicate [store fields](crate::field#resets), as fields with any other modality do
    /// not maintain state, and as such are not [resolvable](crate::field#resolvability).
    ///
    /// *Note: A store field inhabits a value rather than a state while the field is dynamic, so its states are not
    /// resolvable then either, which the [consistency layer](crate::validation#layers) validates.*
    fn unresolvable_entitlements(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_entitlements()
            .filter(|(_, field, _)| !field.access_modality.is_store())
            .map(|(imposed, field, entitlement)| {
                diagnostic::unresolvable_entitlement(self, imposed, field, entitlement)
            })
    }

    /// Validate that fields impose [affordance](crate::entitlement#affordance) entitlements only when the field
    /// [supports](crate::field#compatibility) write access, and [hardware
    /// affordance](crate::entitlement#hardware-affordance) entitlements only with modality `volatile store`.
    fn unpermitted_entitlement_spaces(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        use access_modality::*;

        let affordance = self
            .iter_fields()
            .filter(|field| {
                field.affordance_entitlements.is_some() && *field.access_modality == Read
            })
            .map(diagnostic::unpermitted_affordance);

        let hardware_affordance = self
            .iter_fields()
            .filter(|field| {
                field.hardware_affordance_entitlements.is_some()
                    && *field.access_modality != VolatileStore
            })
            .map(diagnostic::unpermitted_hardware_affordance);

        affordance.chain(hardware_affordance)
    }

    /// Validate that the variants imposing [statewise](crate::entitlement#statewise) entitlements within a field are
    /// exposed by the field, and so not *foreign* to the field.
    fn foreign_statewise_variants(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_fields().flat_map(move |field| {
            field
                .statewise_entitlements
                .iter()
                .filter(move |&(&variant, ..)| field.is_foreign(variant, self))
                .map(move |(&variant, space)| {
                    diagnostic::foreign_statewise_variant(&self[variant], space, field)
                })
        })
    }

    /// Validate that the states an entitlement entitles are *unique*.
    fn duplicate_states(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        self.iter_entitlements()
            .flat_map(move |(imposed, field, entitlement)| {
                duplicates(entitlement.provided_states(), |state| *state).map(
                    move |(state, first)| {
                        diagnostic::duplicate_state(self, imposed, field, state, first.span)
                    },
                )
            })
    }

    /// An iterator visiting all states entitled by the [entitlements](Self::iter_entitlements), each paired with the
    /// implicated field, in the same order.
    fn iter_entitled_states(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_entitlements()
            .flat_map(|(_, field, entitlement)| {
                entitlement.states().map(move |state| (field, state))
            })
    }

    /// An iterator visiting all entitlements contained by the patterns of the
    /// [entitlement spaces](Self::iter_entitlement_spaces), each with the imposed space containing the entitlement and
    /// the implicated field, in the same order.
    fn iter_entitlements(
        &self,
    ) -> impl Iterator<Item = (ImposedSpace, &Field, &Spanned<Entitlement>)> {
        self.iter_entitlement_spaces()
            .flat_map(|(imposed, space)| {
                space.patterns.iter().map(move |pattern| (imposed, pattern))
            })
            .flat_map(move |(imposed, pattern)| {
                pattern
                    .entitlements
                    .iter()
                    .map(move |(&field, entitlement)| (imposed, &self[field], entitlement))
            })
    }
}

impl EntitlementGraph {
    /// Remove the [tainted](crate::validation#tainting) fields, and the remaining spaces containing an erroneous
    /// entitlement or implicating a tainted field.
    fn remove_erroneous(&mut self) {
        let model = &self.model;
        let tainted = self.tainted_fields();
        let intact = |space: &NormalSpace| {
            !space.is_erroneous(model) && !space.fields().any(|field| tainted.contains(&field))
        };

        self.fields.retain(|field| !tainted.contains(field));

        self.field_ontological
            .retain(|field, _| !tainted.contains(&field));
        self.hardware_affordance
            .retain(|field, _| !tainted.contains(&field));
        self.statewise
            .retain(|(field, ..), _| !tainted.contains(&field));

        // affordance entitlements do not taint the field imposing them, and a peripheral may enclose no fields
        self.affordance
            .retain(|field, space| !tainted.contains(&field) && intact(space));
        self.peripheral_ontological.retain(|_, space| intact(space));

        self.exhaustive_spaces.clear();
        self.derive_exhaustive_spaces(self.fields.clone());
    }

    /// Find the [tainted](crate::validation#tainting) fields.
    fn tainted_fields(&self) -> BTreeSet<FieldId> {
        // 1. the fields an erroneous entitlement bears on, through the field, its states, or the enclosing peripheral
        let mut tainted = self
            .fields
            .iter()
            .copied()
            .filter(|&field| {
                self.consistency_spaces(field)
                    .any(|space| space.is_erroneous(self))
            })
            .collect::<BTreeSet<_>>();

        // 2. the fields entangled with them
        let mut unvisited = tainted.iter().copied().collect::<Vec<_>>();

        while let Some(field) = unvisited.pop() {
            let implicated = self.consistency_spaces(field).flat_map(NormalSpace::fields);

            for other in self.imposing_fields(field).chain(implicated) {
                if tainted.insert(other) {
                    unvisited.push(other);
                }
            }
        }

        tainted
    }

    /// An iterator visiting all entitlement spaces bearing on [consistency](crate::entitlement#consistency) that the
    /// provided field, its states, and the enclosing peripheral impose.
    fn consistency_spaces(&self, field: FieldId) -> impl Iterator<Item = &NormalSpace> {
        let statewise = self[field]
            .statewise_entitlements
            .keys()
            .filter_map(move |&variant| self.statewise.imposed((field, variant)));

        self.ontological_spaces(field)
            .chain(self.hardware_affordance.imposed(field))
            .chain(statewise)
    }
}
