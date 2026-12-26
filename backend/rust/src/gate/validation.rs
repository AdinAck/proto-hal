//! Validating the interactions a [gate](Gate) performs, and the gate built from them.

use itertools::Itertools as _;
use model::Model;
use syn::{Error, Result};

use super::{Gate, GateBuilder, Interaction, Kind, combine, diagnostic, writes_to};
use crate::entitlement::{implicated_fields, statewise_fields};

impl GateBuilder<'_> {
    /// Validate that a gate can perform the interactions. If it cannot, returns an error.
    pub fn validate(&self, model: &Model) -> Result<()> {
        combine(
            duplicates(self.interactions, model)
                .chain(misordered_reads(self.interactions, model))
                .chain(discontiguous(self.interactions, model)),
        )
    }
}

impl Gate<'_> {
    /// Validate that the gate contains only *incumbent* fields. If it contains others, returns an error.
    pub fn validate(&self, model: &Model) -> Result<()> {
        combine(unincumbents(self, model))
    }
}

/// Validate that each field has at most one interaction, apart from fields that are both read and dynamically
/// transitioned.
fn duplicates(interactions: &[Interaction], model: &Model) -> impl Iterator<Item = Error> {
    let is_duplicate = |previous: &Interaction, interaction: &Interaction| {
        previous.field == interaction.field
            && !matches!(
                (&previous.kind, &interaction.kind),
                (Kind::Read, Kind::Dynamic(..)) | (Kind::Dynamic(..), Kind::Read)
            )
    };

    interactions
        .iter()
        .enumerate()
        .filter(move |&(index, interaction)| {
            interactions[..index]
                .iter()
                .any(|previous| is_duplicate(previous, interaction))
        })
        .map(|(.., interaction)| {
            diagnostic::duplicate_entry(interaction.entry, &model[interaction.field])
        })
}

/// Validate that reads precede writes and transitions, as the gate performs them in that order.
fn misordered_reads(interactions: &[Interaction], model: &Model) -> impl Iterator<Item = Error> {
    interactions
        .iter()
        .skip_while(|interaction| !interaction.entails_write())
        .filter(|interaction| matches!(interaction.kind, Kind::Read))
        .map(|read| diagnostic::misordered_read(read.entry, &model[read.field]))
}

/// Validate that the reads of each register are *contiguous*, as are its writes and transitions, since the fields of a
/// register are read or written to simultaneously.
fn discontiguous(interactions: &[Interaction], model: &Model) -> impl Iterator<Item = Error> {
    let operation =
        |interaction: &&Interaction| (model.parent(interaction.field), interaction.entails_write());

    interactions
        .iter()
        .filter(|interaction| !matches!(interaction.kind, Kind::View))
        .sorted_by_key(|interaction| interaction.entails_write())
        .dedup_by(move |a, b| operation(a) == operation(b))
        .duplicates_by(operation)
        .map(move |interaction| {
            let (register, is_written) = operation(&interaction);
            let operation = if is_written { "written to" } else { "read" };

            diagnostic::discontiguous_entry(interaction.entry, &model[register], operation)
        })
}

/// Validate that viewed fields are *incumbent* (affect something the gate writes or requires).
fn unincumbents(gate: &Gate, model: &Model) -> impl Iterator<Item = Error> {
    let is_incumbent = |field| {
        let is_written = gate
            .writes
            .iter()
            .any(|write| write.values.contains_key(&field));
        let is_required = gate
            .requirements
            .iter()
            .any(|requirement| requirement.contains(field));
        let is_imposing = statewise_fields(field, model)
            .into_iter()
            .chain(
                model[field]
                    .hardware_affordance_entitlements
                    .iter()
                    .flat_map(|space| implicated_fields(space)),
            )
            .any(|implicated| writes_to(implicated, gate.interactions));

        is_written || is_required || is_imposing
    };

    gate.interactions
        .iter()
        .filter(move |interaction| {
            matches!(interaction.kind, Kind::View) && !is_incumbent(interaction.field)
        })
        .map(|view| diagnostic::unincumbent_view(view.entry, &model[view.field]))
}
