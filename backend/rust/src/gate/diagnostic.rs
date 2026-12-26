//! The errors emitted in place of invalid [gates](crate#gates).

use ::diagnostic::{conjunction, disjunction};
use itertools::Itertools as _;
use model::{
    Model,
    entitlement::Space,
    field::{Domain, Field, FieldId},
    register::Register,
};
use syn::{Error, Expr, Ident};

use super::{
    input::{Entry, Path},
    interaction::Interaction,
    transaction::span,
};
use crate::entitlement::format_space;

/// "expected path to field, naming its peripheral, register, and field".
pub fn incomplete_path(path: &Path) -> Error {
    Error::new_spanned(
        path,
        "expected path to field, naming its peripheral, register, and field",
    )
}

/// "cannot find peripheral `{peripheral}`".
pub fn unresolved_peripheral(peripheral: &Ident) -> Error {
    Error::new_spanned(peripheral, format!("cannot find peripheral `{peripheral}`"))
}

/// "cannot find register `{register}` in peripheral `{peripheral}`".
pub fn unresolved_register(register: &Ident, peripheral: &Ident) -> Error {
    Error::new_spanned(
        register,
        format!("cannot find register `{register}` in peripheral `{peripheral}`"),
    )
}

/// "cannot find field `{field}` in register `{register}`".
pub fn unresolved_field(field: &Ident, register: &Ident) -> Error {
    Error::new_spanned(
        field,
        format!("cannot find field `{field}` in register `{register}`"),
    )
}

/// "unexpected write in `read` gate".
pub fn unexpected_write(entry: &Entry) -> Error {
    field_error(entry, "unexpected write in `read` gate".to_string())
}

/// "unexpected read in `write` gate".
pub fn unexpected_read(entry: &Entry) -> Error {
    field_error(entry, "unexpected read in `write` gate".to_string())
}

/// "cannot read field `{field}` with modality `{modality}`".
pub fn unreadable_field(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!(
            "cannot read field `{}` with modality `{}`",
            *field.name, *field.access_modality
        ),
    )
}

/// "field `{field}` exposes no readable variants".
pub fn no_readable_variants(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!("field `{}` exposes no readable variants", *field.name),
    )
}

/// "expected `&`, as only software can change the value of field `{field}` with modality `{modality}`".
pub fn unshared_read(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!(
            "expected `&`, as only software can change the value of field `{}` with modality `{}`",
            *field.name, *field.access_modality
        ),
    )
}

/// "expected `&mut`, as hardware may change the value of field `{field}` with modality `{modality}`".
pub fn immutable_read(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!(
            "expected `&mut`, as hardware may change the value of field `{}` with modality `{}`",
            *field.name, *field.access_modality
        ),
    )
}

/// "cannot view field `{field}` with modality `{modality}`, which has no state".
pub fn stateless_view(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!(
            "cannot view field `{}` with modality `{}`, which has no state",
            *field.name, *field.access_modality
        ),
    )
}

/// "expected `&`, as the gate views field `{field}`".
pub fn owned_view(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!("expected `&`, as the gate views field `{}`", *field.name),
    )
}

/// "cannot write to field `{field}` with modality `{modality}`".
pub fn unwritable_field(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!(
            "cannot write to field `{}` with modality `{}`",
            *field.name, *field.access_modality
        ),
    )
}

/// "field `{field}` exposes no writable variants".
pub fn no_writable_variants(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!("field `{}` exposes no writable variants", *field.name),
    )
}

/// "expected `&mut`, as the gate writes to field `{field}`".
pub fn immutable_write(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!(
            "expected `&mut`, as the gate writes to field `{}`",
            *field.name
        ),
    )
}

/// "expected `&mut`, as hardware may write to field `{field}` with modality `{modality}`".
pub fn volatile_transition(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!(
            "expected `&mut`, as hardware may write to field `{}` with modality `{}`",
            *field.name, *field.access_modality
        ),
    )
}

/// "expected `&mut`, as field `{field}` with modality `{modality}` has no state".
pub fn stateless_transition(entry: &Entry, field: &Field) -> Error {
    resource_error(
        entry,
        format!(
            "expected `&mut`, as field `{}` with modality `{}` has no state",
            *field.name, *field.access_modality
        ),
    )
}

/// "expected name of variant exposed by field `{field}`".
pub fn unnamed_variant(destination: &Expr, field: &Field) -> Error {
    Error::new_spanned(
        destination,
        format!(
            "expected name of variant exposed by field `{}`",
            *field.name
        ),
    )
}

/// "cannot find variant `{variant}` exposed by field `{field}`".
pub fn unresolved_variant(variant: &Ident, field: &Field) -> Error {
    Error::new_spanned(
        variant,
        format!(
            "cannot find variant `{variant}` exposed by field `{}`",
            *field.name
        ),
    )
}

/// "duplicate entry for field `{field}`".
pub fn duplicate_entry(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!("duplicate entry for field `{}`", *field.name),
    )
}

/// "expected read of field `{field}` to precede writes and transitions".
pub fn misordered_read(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!(
            "expected read of field `{}` to precede writes and transitions",
            *field.name
        ),
    )
}

/// "expected entries of register `{register}` to be contiguous, as its fields are {operation} simultaneously".
pub fn discontiguous_entry(entry: &Entry, register: &Register, operation: &str) -> Error {
    field_error(
        entry,
        format!(
            "expected entries of register `{}` to be contiguous, as its fields are {operation} simultaneously",
            *register.name
        ),
    )
}

/// "{fields}, occupying bits {regions} of register `{register}` with access `{{widths}}`, cannot be covered by a single
/// access", where the fields are those of the provided interactions, all residing within the register.
///
/// # Panics
///
/// If no interactions are provided.
pub fn inaccessible_fields(interactions: &[&Interaction], model: &Model) -> Error {
    let fields = interactions
        .iter()
        .map(|interaction| interaction.field)
        .unique()
        .collect::<Vec<_>>();
    let register = model.parent(fields[0]);
    let regions = regions(fields.iter().map(|&field| *model[field].domain));
    let regions = conjunction(regions.map(|region| format!("`{region}`")));
    let widths = model[model.parent(register)]
        .access
        .iter()
        .chain(&model[register].access)
        .format(", ");

    field_error(
        interactions[0].entry,
        format!(
            "{}, occupying bits {regions} of register `{}` with access `{{{widths}}}`, cannot be covered by a \
             single access",
            format_fields(&fields, model),
            *model[register].name
        ),
    )
}

/// "expected gate to contain {fields}, as the gate writes to bits `{written}` of register `{register}`".
pub fn omitted_values<'a>(
    entry: &Entry,
    register: &Register,
    written: Domain,
    fields: impl IntoIterator<Item = &'a Field>,
) -> Error {
    let fields = fields.into_iter().map(|field| format!("`{}`", *field.name));

    field_error(
        entry,
        format!(
            "expected gate to contain {}, as the gate writes to bits `{written}` of register `{}`",
            conjunction(fields),
            *register.name
        ),
    )
}

/// "{interaction} implicates {fields}, which must be provided to satisfy `{space}`", where the fields are those omitted
/// from each pattern of the space, such as "field `foo` or fields `bar` and `baz`".
pub fn omitted_implicated_fields(
    interaction: &Interaction,
    omitted: impl IntoIterator<Item = Vec<FieldId>>,
    space: &Space,
    model: &Model,
) -> Error {
    let fields = disjunction(
        omitted
            .into_iter()
            .map(|fields| format_fields(&fields, model)),
    );

    field_error(
        interaction.entry,
        format!(
            "{} implicates {fields}, which must be provided to satisfy `{}`",
            interaction.descriptor(model),
            format_space(space, model)
        ),
    )
}

/// "{transition} implicates field `{field}`, which must be provided, as its statewise entitlements may become
/// unsatisfied".
pub fn omitted_imposing_field(transition: &Interaction, field: &Field, model: &Model) -> Error {
    omitted_field(
        transition,
        field,
        "its statewise entitlements may become unsatisfied",
        model,
    )
}

/// "{transition} implicates field `{field}`, which must be provided, as it may become volatile".
pub fn omitted_volatile_field(transition: &Interaction, field: &Field, model: &Model) -> Error {
    omitted_field(transition, field, "it may become volatile", model)
}

/// "unexpected view of unincumbent field `{field}`".
pub fn unincumbent_view(entry: &Entry, field: &Field) -> Error {
    field_error(
        entry,
        format!("unexpected view of unincumbent field `{}`", *field.name),
    )
}

/// Create an error for a field that the provided transition implicates, but the gate omits.
fn omitted_field(transition: &Interaction, field: &Field, reason: &str, model: &Model) -> Error {
    field_error(
        transition.entry,
        format!(
            "{} implicates field `{}`, which must be provided, as {reason}",
            transition.descriptor(model),
            *field.name
        ),
    )
}

/// An iterator visiting the contiguous regions the provided domains occupy, in ascending order.
fn regions(domains: impl IntoIterator<Item = Domain>) -> impl Iterator<Item = Domain> {
    domains
        .into_iter()
        .sorted_by_key(|domain| domain.lsb())
        .coalesce(|region, domain| {
            if domain.lsb() <= region.msb() + 1 {
                Ok(span(region, domain))
            } else {
                Err((region, domain))
            }
        })
}

/// Render the provided fields as text, such as "field `foo`" or "fields `foo` and `bar`".
fn format_fields(fields: &[FieldId], model: &Model) -> String {
    let noun = if fields.len() == 1 { "field" } else { "fields" };
    let names = fields
        .iter()
        .map(|&field| format!("`{}`", *model[field].name));

    format!("{noun} {}", conjunction(names))
}

/// Create an error labelling the name of the field of the provided entry.
fn field_error(entry: &Entry, message: String) -> Error {
    Error::new_spanned(entry.path.name(), message)
}

/// Create an error labelling the resource of the provided entry.
fn resource_error(entry: &Entry, message: String) -> Error {
    Error::new_spanned(&entry.resource, message)
}
