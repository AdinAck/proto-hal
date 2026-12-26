//! The [gates](crate#gates) of a device, rendered from the entries provided by the user.

mod diagnostic;
mod input;
mod interaction;
mod mutation;
mod output;
mod requirement;
mod state;
mod transaction;
mod validation;
mod values;

#[cfg(test)]
mod tests;

use std::{collections::HashSet, fmt::Display, num::NonZero};

use indexmap::IndexMap;
use itertools::Itertools as _;
use model::{
    Model, ValidatedModel, Word,
    field::{FieldId, access_modality},
    register::RegisterId,
    variant::VariantId,
};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::{Error, Result, spanned::Spanned as _};

use self::{
    input::{Input, Ownership},
    interaction::{Interaction, Kind},
    mutation::Mutation,
    output::Output,
    requirement::{Requirement, Stasis},
    transaction::{Transaction, mask},
    values::Values,
};
use crate::{fields, path, tuple};

/// Define the gate macros of a device within the root of a procedural macro crate. The provided function loads the
/// validated model of the device, and is called once by the first gate of each crate using the macros.
///
/// ```ignore
/// gates!(foo_model::load);
/// ```
#[macro_export]
macro_rules! gates {
    ($load:expr) => {
        static MODEL: ::std::sync::LazyLock<$crate::ValidatedModel> =
            ::std::sync::LazyLock::new($load);

        /// Read the registers hosting the provided fields once each, producing the value of each field.
        ///
        /// ```ignore
        /// let baz = read! {
        ///     foo::bar::baz(&mut foo.bar.baz)
        /// };
        /// ```
        #[proc_macro]
        pub fn read(input: ::proc_macro::TokenStream) -> ::proc_macro::TokenStream {
            $crate::read(input.into(), &MODEL).into()
        }

        /// Write to the registers hosting the provided fields once each, without reading them.
        ///
        /// ```ignore
        /// let baz = write! {
        ///     foo::bar::baz(foo.bar.baz) => A
        /// };
        /// ```
        #[proc_macro]
        pub fn write(input: ::proc_macro::TokenStream) -> ::proc_macro::TokenStream {
            $crate::write(input.into(), &MODEL).into()
        }

        /// Read then write to the registers hosting the provided fields, once each, preserving the other fields.
        ///
        /// ```ignore
        /// let baz = modify! {
        ///     foo::bar::baz(foo.bar.baz) => A
        /// };
        /// ```
        #[proc_macro]
        pub fn modify(input: ::proc_macro::TokenStream) -> ::proc_macro::TokenStream {
            $crate::modify(input.into(), &MODEL).into()
        }
    };
}

/// Render a `read` gate with the provided input.
///
/// The input contains only [reads](crate#entries). Each entry is the path to a field in the
/// [interface](crate#interface), followed by a reference to the resource of the field. Fields with a common path prefix
/// may be nested:
///
/// ```ignore
/// read! {
///     foo::bar {
///         baz(&mut foo.bar.baz),
///         qux(&foo.bar.qux),
///     }
/// }
/// ```
///
/// A single field produces its value. Several fields produce a structure containing the value of each, nested by
/// register and peripheral where the fields are of different ones.
///
/// If the input is invalid, a compile error is rendered instead.
pub fn read(input: TokenStream, model: &ValidatedModel) -> TokenStream {
    try_read(input, model).unwrap_or_else(Error::into_compile_error)
}

/// Render a `write` gate with the provided input.
///
/// The input contains writes, transitions, and views. Each entry is the path to a field in the
/// [interface](crate#interface), followed by the resource of the field, and by the state or value written unless the
/// entry is a view. Fields with a common path prefix may be nested:
///
/// ```ignore
/// write! {
///     foo::bar {
///         baz(foo.bar.baz) => A,
///         qux(&mut foo.bar.qux) => 42,
///         bang(&foo.bar.bang),
///     }
/// }
/// ```
///
/// The gate produces the resources of the statically transitioned fields.
///
/// Each write overwrites all of the bits it [accesses](crate#accesses), so the gate must contain the other fields
/// occupying the bits as well, apart from those with an [inert](model::variant#inert) variant and those that cannot be
/// written to. A view of a field writes the value of the state the field inhabits.
///
/// If the input is invalid, a compile error is rendered instead.
pub fn write(input: TokenStream, model: &ValidatedModel) -> TokenStream {
    try_write(input, model).unwrap_or_else(Error::into_compile_error)
}

/// Render a `modify` gate with the provided input.
///
/// The input contains writes, transitions, and views, as that of [`write`](fn@write) does, preceded by any reads.
/// Fields with a common path prefix may be nested:
///
/// ```ignore
/// modify! {
///     foo::bar {
///         baz(&mut foo.bar.baz),
///         qux(&mut foo.bar.qux) => baz + 1,
///         bang(foo.bar.bang) => A,
///     }
/// }
/// ```
///
/// A field may be both read and written to, or dynamically transitioned. An entry such as `foo(&foo)` is a read if the
/// gate dynamically transitions the field as well, and a view otherwise.
///
/// The gate produces the resources of the statically transitioned fields, followed by the values read.
///
/// Omitted fields with modality [`Store`](access_modality::Store) are [preserved](crate#preservation). The gate must
/// contain the other fields occupying the bits written to, apart from those with an [inert](model::variant#inert)
/// variant and those that cannot be written to.
///
/// If the input is invalid, a compile error is rendered instead.
pub fn modify(input: TokenStream, model: &ValidatedModel) -> TokenStream {
    try_modify(input, model).unwrap_or_else(Error::into_compile_error)
}

/// Render a [`read`] gate with the provided input, or the error describing why the input is invalid.
fn try_read(input: TokenStream, model: &Model) -> Result<TokenStream> {
    let entries = syn::parse2::<Input>(input)?.resolve(model)?;
    let interactions = collect(
        entries
            .iter()
            .map(|(field, entry)| match &entry.destination {
                Some(..) => Err(diagnostic::unexpected_write(entry)),
                None => Interaction::read(*field, entry, model),
            }),
    )?;

    Ok(GateBuilder::new(&interactions).build(model)?.render(model))
}

/// Render a [`write`](fn@write) gate with the provided input, or the error describing why the input is invalid.
fn try_write(input: TokenStream, model: &Model) -> Result<TokenStream> {
    let entries = syn::parse2::<Input>(input)?.resolve(model)?;
    let interactions = collect(entries.iter().map(|(field, entry)| {
        match (&entry.destination, entry.ownership()) {
            (Some(destination), ..) => Interaction::write(*field, entry, destination, model),
            (None, Ownership::MutablyBorrowed) => Err(diagnostic::unexpected_read(entry)),
            (None, ..) => Interaction::view(*field, entry, model),
        }
    }))?;

    Ok(GateBuilder::new(&interactions).build(model)?.render(model))
}

/// Render a [`modify`] gate with the provided input, or the error describing why the input is invalid.
fn try_modify(input: TokenStream, model: &Model) -> Result<TokenStream> {
    let entries = syn::parse2::<Input>(input)?.resolve(model)?;
    let dynamically_transitioned = entries
        .iter()
        .filter(|(.., entry)| {
            entry.destination.is_some() && matches!(entry.ownership(), Ownership::MutablyBorrowed)
        })
        .map(|&(field, ..)| field)
        .collect::<HashSet<_>>();
    let interactions = collect(entries.iter().map(|(field, entry)| {
        match (&entry.destination, entry.ownership()) {
            (Some(destination), ..) => Interaction::write(*field, entry, destination, model),
            (None, Ownership::MutablyBorrowed) => Interaction::read(*field, entry, model),
            (None, ..)
                if dynamically_transitioned.contains(field)
                    || !model[*field].access_modality.is_store() =>
            {
                Interaction::read(*field, entry, model)
            }
            (None, ..) => Interaction::view(*field, entry, model),
        }
    }))?;

    Ok(GateBuilder::new(&interactions)
        .preserve()
        .build(model)?
        .render(model))
}

/// Works out the operations of a [gate](Gate) from the interactions they perform.
struct GateBuilder<'a> {
    /// The interactions the gate performs.
    interactions: &'a [Interaction<'a>],
    /// Whether the gate [preserves](crate#preservation) bits.
    preserves: bool,
}

/// The operations a gate performs on registers.
#[derive(Debug, PartialEq, Eq)]
struct Gate<'a> {
    /// The interactions the operations perform.
    interactions: &'a [Interaction<'a>],
    /// The reads, performed before the writes.
    reads: Vec<Transaction>,
    /// The writes, performed in order.
    writes: Vec<Write<'a>>,
    /// The entitlements the gate requires to be satisfied.
    requirements: Vec<Requirement<'a>>,
}

/// The write to a register.
#[derive(Debug, PartialEq, Eq)]
struct Write<'a> {
    /// The transaction writing to the register.
    transaction: Transaction,
    /// The map corresponding each field written to by the gate to the value written.
    values: IndexMap<FieldId, Value<'a>>,
    /// The mask of the [preserved](crate#preservation) bits, if applicable.
    preserved: Option<NonZero<Word>>,
}

/// The value written to a field.
#[derive(Debug, PartialEq, Eq)]
enum Value<'a> {
    /// The value provided by the associated interaction.
    Provided(&'a Interaction<'a>),
    /// The gate does not contain the field, so the associated inert variant is written.
    Inert(VariantId),
}

impl<'a> GateBuilder<'a> {
    /// Create a builder for the gate performing the provided interactions.
    fn new(interactions: &'a [Interaction<'a>]) -> Self {
        Self {
            interactions,
            preserves: false,
        }
    }

    /// [Preserve](crate#preservation) bits of each register written to, which requires reading the register.
    fn preserve(self) -> Self {
        Self {
            preserves: true,
            ..self
        }
    }

    /// Build the gate. If the gate cannot perform the interactions, returns an error.
    fn build(self, model: &Model) -> Result<Gate<'a>> {
        self.validate(model)?;

        let writes = collect(
            self.interactions
                .iter()
                .filter(|interaction| interaction.entails_write())
                .map(|interaction| model.parent(interaction.field))
                .dedup()
                .map(|register| self.write(register, model)),
        )?;
        let gate = Gate {
            interactions: self.interactions,
            reads: self.reads(&writes, model)?,
            requirements: self.requirements(&writes, model)?,
            writes,
        };

        gate.validate(model)?;

        Ok(gate)
    }

    /// The write to the provided register, which at least one of the interactions writes to. If a field accessed is not
    /// [preserved](crate#preservation), and has no [value](Value::new) to write, returns an error.
    fn write(&self, register: RegisterId, model: &Model) -> Result<Write<'a>> {
        let written = self
            .interactions
            .iter()
            .filter(|interaction| {
                interaction.entails_write() && model.parent(interaction.field) == register
            })
            .collect::<Vec<_>>();
        let transaction = Transaction::new(&written, model)?;
        let preserved = self
            .preserves
            .then(|| preservable(&transaction, self.interactions, model))
            .flatten();

        let (values, omitted) = transaction
            .fields(model)
            .filter(|&field| {
                let is_preserved =
                    preserved.is_some_and(|bits| bits.get() & mask(*model[field].domain) != 0);

                !is_preserved && !matches!(*model[field].access_modality, access_modality::Read)
            })
            .map(|field| {
                Value::new(field, self.interactions, model)
                    .map(|value| (field, value))
                    .ok_or(&model[field])
            })
            .partition_result::<IndexMap<_, _>, Vec<_>, _, _>();

        if !omitted.is_empty() {
            Err(diagnostic::omitted_values(
                written[0].entry,
                &model[register],
                transaction.domain,
                omitted,
            ))?
        }

        Ok(Write {
            transaction,
            values,
            preserved,
        })
    }

    /// The reads performed before the provided writes, each covering the fields of a register that the interactions
    /// read, and the fields written to by a write that [preserves](crate#preservation) bits. If the read of a register
    /// cannot cover both, returns an error.
    fn reads(&self, writes: &[Write], model: &Model) -> Result<Vec<Transaction>> {
        let read = self
            .interactions
            .iter()
            .filter(|interaction| matches!(interaction.kind, Kind::Read));
        let preserving = writes.iter().filter(|write| write.preserved.is_some());

        let mut covered = IndexMap::<_, Vec<_>>::new();
        for interaction in read.chain(preserving.clone().flat_map(Write::performed)) {
            covered
                .entry(model.parent(interaction.field))
                .or_default()
                .push(interaction);
        }

        let reads = collect(
            covered
                .values()
                .map(|interactions| Transaction::new(interactions, model)),
        )?;

        for Write { transaction, .. } in preserving {
            let is_read = reads.iter().any(|read| {
                read.register == transaction.register && read.domain.contains(transaction.domain)
            });

            assert!(
                is_read,
                "violated invariant: expected the gate to read the bits preserved by its writes"
            );
        }

        Ok(reads)
    }

    /// The entitlements required to be satisfied before and after each of the provided writes:
    /// 1. immediately before the write, the affordance entitlements of each field written to or transitioned, and
    /// 2. immediately after the write, the statewise entitlements that a [mutation](Mutation) may leave unsatisfied,
    ///    and the hardware affordance entitlements that a mutation may satisfy, unless the imposing field is dynamic
    ///
    /// If the gate doesn't contain the fields needed to satisfy the entitlements, returns an error.
    fn requirements(&self, writes: &[Write<'a>], model: &Model) -> Result<Vec<Requirement<'a>>> {
        let mut requirements = Vec::new();

        for (index, write) in writes.iter().enumerate() {
            let before = |field| stasis(field, self.interactions, &writes[..index]);
            let after = |field| stasis(field, self.interactions, &writes[..=index]);
            let mutations = Mutation::entailed_by(write.performed(), model);

            for interaction in write.performed() {
                requirements
                    .extend(Requirement::affordance(interaction, before, model).transpose());
            }

            for field in fields(model) {
                let interaction = interaction(field, self.interactions);
                let unsatisfying_ses = mutations
                    .iter()
                    .find(|mutation| mutation.may_leave_ses_unsatisfied(field, model));
                let satisfying_haes = mutations
                    .iter()
                    .find(|mutation| mutation.may_satisfy_haes(field, model));

                match (unsatisfying_ses, interaction) {
                    (None, ..) => {}
                    (Some(..), Some(interaction)) => {
                        requirements.push(Requirement::statewise(interaction, after, model))
                    }
                    (Some(mutation), None) => requirements.push(Err(
                        diagnostic::omitted_imposing_field(mutation.cause, &model[field], model),
                    )),
                }

                match (satisfying_haes, interaction) {
                    (None, ..) => {}
                    (Some(..), Some(interaction)) => requirements.extend(
                        Requirement::hardware_affordance(interaction, after, model).map(Ok),
                    ),
                    (Some(mutation), None) => requirements.push(Err(
                        diagnostic::omitted_volatile_field(mutation.cause, &model[field], model),
                    )),
                }
            }
        }

        collect(requirements)
    }
}

impl<'a> Gate<'a> {
    /// Render the gate.
    ///
    /// For example, the following gate reads field `baz`, statically transitions field `bang`, and dynamically
    /// transitions field `boom`:
    ///
    /// ```ignore
    /// modify! {
    ///     foo {
    ///         bar::baz(&mut a),
    ///         qux::bang(b) => A,
    ///         qux::boom(&mut c) => baz + 1,
    ///     }
    /// }
    /// ```
    ///
    /// The following is rendered from the gate:
    ///
    /// ```ignore
    /// {
    ///     fn gate<State__foo__qux__bang>(
    ///         _: &mut foo::bar::baz::Baz,
    ///         _: foo::qux::bang::Bang<State__foo__qux__bang>,
    ///         _: &mut foo::qux::boom::Boom<::proto_hal::stasis::Dynamic>,
    ///         values: impl ::core::ops::FnOnce(u32) -> u32,
    ///     ) -> (foo::qux::bang::Bang<foo::qux::bang::A>, u32) {
    ///         ::proto_hal::critical_section::with(|_| {
    ///             // the reads
    ///             let foo__bar = ..;
    ///             let foo__qux = ..;
    ///
    ///             let output = (foo__bar >> 0u8) & 15;
    ///             let foo__qux__boom = values(output);
    ///
    ///             // the writes
    ///             unsafe { ::core::ptr::write_volatile(..) };
    ///
    ///             (unsafe { ::proto_hal::stasis::Conjure::conjure() }, output)
    ///         })
    ///     }
    ///
    ///     gate(&mut a, b, &mut c, |output| {
    ///         let baz = output;
    ///
    ///         baz + 1
    ///     })
    /// }
    /// ```
    fn render(&self, model: &Model) -> TokenStream {
        // a field that is read and written to is accepted by the gate once, as the resource of the write
        let (accepted, checked) = self
            .interactions
            .iter()
            .partition::<Vec<_>, _>(|interaction| {
                interaction.entails_write() || !writes_to(interaction.field, self.interactions)
            });

        let output = Output::new(self.interactions, model);
        let values = Values::new(self.interactions, output.as_ref());

        let definitions = output.as_ref().map(Output::definitions);
        let checks = checked.iter().map(|interaction| {
            let ty = interaction.resource_ty(model);
            let resource = &interaction.entry.resource;

            quote! { let _: #ty = #resource; }
        });
        let unsafe_ = self
            .interactions
            .iter()
            .any(|interaction| is_leaky(interaction.field, model))
            .then_some(quote! { unsafe });
        let generics = accepted
            .iter()
            .flat_map(|interaction| interaction.generics(model));
        let parameters = accepted
            .iter()
            .map(|interaction| {
                let ty = interaction.resource_ty(model);

                quote! { _: #ty }
            })
            .chain(values.as_ref().map(|values| values.parameter(model)));
        let arguments = accepted
            .iter()
            .map(|interaction| {
                let resource = &interaction.entry.resource;

                quote! { #resource }
            })
            .chain(values.as_ref().map(|values| values.argument(model)));
        // the value of a generic parameter can only be written if the parameter represents a state
        let predicates = self
            .writes
            .iter()
            .flat_map(Write::interactions)
            .filter_map(|interaction| {
                let state = interaction.written_generic(model)?;
                let path = &interaction.entry.path;

                // note: rustc displays unsatisfied bounds at the name of the field
                Some(quote_spanned! { path.name().span()=> #state: #path::State })
            })
            .chain(
                self.requirements
                    .iter()
                    .map(|requirement| requirement.render(model)),
            )
            .collect::<Vec<_>>();
        let predicates = (!predicates.is_empty()).then(|| quote! { where #(#predicates),* });

        let resources = accepted
            .iter()
            .filter_map(|interaction| interaction.produced_ty(model))
            .map(|ty| {
                (
                    ty,
                    quote! { unsafe { ::proto_hal::stasis::Conjure::conjure() } },
                )
            });
        let (types, produced) = resources
            .chain(
                output
                    .as_ref()
                    .map(|output| (output.ty(), quote! { output })),
            )
            .unzip::<_, _, Vec<_>, Vec<_>>();
        let return_ty = (!types.is_empty()).then(|| {
            let ty = tuple(types);

            quote! { -> #ty }
        });
        let produced = (!produced.is_empty()).then(|| tuple(produced));

        let reads = self.reads.iter().map(|read| read.read(model));
        let output = output
            .as_ref()
            .map(|output| quote! { let output = #output; });
        let values = values.as_ref().map(|values| values.render(model));
        let writes = self.writes.iter().map(|write| write.render(model));
        let operations = quote! {
            #(#reads)*
            #output
            #values
            #(#writes)*

            #produced
        };
        let body = if self.writes.iter().any(|write| write.preserved.is_some()) {
            quote! { ::proto_hal::critical_section::with(|_| { #operations }) }
        } else {
            operations
        };

        quote! {
            {
                #definitions
                #(#checks)*

                #[inline(always)]
                #[allow(clippy::too_many_arguments)]
                #unsafe_ fn gate<#(#generics),*>(#(#parameters),*) #return_ty #predicates {
                    #body
                }

                gate(#(#arguments),*)
            }
        }
    }
}

impl<'a> Write<'a> {
    /// An iterator visiting all interactions providing the values written.
    fn interactions(&self) -> impl Iterator<Item = &'a Interaction<'a>> {
        self.values.values().filter_map(|value| match value {
            Value::Provided(interaction) => Some(*interaction),
            Value::Inert(..) => None,
        })
    }

    /// An iterator visiting the writes and transitions performed.
    fn performed(&self) -> impl Iterator<Item = &'a Interaction<'a>> {
        self.interactions()
            .filter(|interaction| interaction.entails_write())
    }

    /// Render the statement writing to the register.
    ///
    /// For example, the following is rendered when fields `baz` and `bang` of register `foo::bar` are written to, and
    /// the other bits of the register are preserved:
    ///
    /// ```ignore
    /// unsafe {
    ///     ::core::ptr::write_volatile(
    ///         4 as *mut u32,
    ///         (((foo__bar & 4294967232) | ((foo__bar__baz & 15) << 0u8) | ((foo__bar__bang & 3) << 4u8)) >> 0u8)
    ///             as u32,
    ///     )
    /// };
    /// ```
    fn render(&self, model: &Model) -> TokenStream {
        let preserved = self.preserved.map(|bits| {
            let register = register_identifier(self.transaction.register, model);
            let mask = Literal::u64_unsuffixed(bits.get());

            quote! { (#register & #mask) }
        });
        let values = self.values.iter().map(|(&field, value)| {
            let bits = value.bits(model);
            let lsb = model[field].domain.lsb();

            quote! { ((#bits) << #lsb) }
        });
        let terms = preserved.into_iter().chain(values);

        self.transaction.write(quote! { #(#terms)|* }, model)
    }
}

impl<'a> Value<'a> {
    /// Create the value to write to the provided field, provided by:
    /// 1. the write, transition, or view of the field, or
    /// 2. the [inert](model::variant#inert) variant of the field
    ///
    /// If neither is available, returns `None`.
    fn new(field: FieldId, interactions: &'a [Interaction<'a>], model: &Model) -> Option<Self> {
        interactions
            .iter()
            .find(|interaction| {
                interaction.field == field && !matches!(interaction.kind, Kind::Read)
            })
            .map(Self::Provided)
            .or_else(|| inert_variant(field, model).map(Self::Inert))
    }

    /// The bits of the value, as a word.
    fn bits(&self, model: &Model) -> TokenStream {
        match self {
            Self::Provided(interaction) => interaction.write_bits(model),
            Self::Inert(variant) => {
                let discriminant = Literal::u64_unsuffixed(*model[*variant].discriminant);

                quote! { #discriminant }
            }
        }
    }
}

/// The stasis of the provided field once the provided writes are performed, given the interactions of the gate. If the
/// gate doesn't contain the field, returns `None`.
fn stasis<'a>(
    field: FieldId,
    interactions: &'a [Interaction<'a>],
    performed: &[Write<'a>],
) -> Option<Stasis<'a>> {
    let Some(interaction) = interaction(field, interactions) else {
        return None;
    };
    let is_performed = performed
        .iter()
        .any(|write| write.values.contains_key(&field));

    match interaction.kind {
        Kind::Read | Kind::Dynamic(..) => Some(Stasis::Dynamic),
        Kind::Static(..) if is_performed => Some(Stasis::Transitioned(interaction)),
        Kind::View | Kind::Static(..) => Some(Stasis::Unchanged(interaction)),
    }
}

/// Determine whether the provided interactions contain a write to, or transition of, the provided field or not.
fn writes_to(field: FieldId, interactions: &[Interaction]) -> bool {
    interactions
        .iter()
        .any(|interaction| interaction.field == field && interaction.entails_write())
}

/// The first of the provided interactions with the provided field. If the gate doesn't contain the
/// field, returns `None`.
fn interaction<'a>(
    field: FieldId,
    interactions: &'a [Interaction<'a>],
) -> Option<&'a Interaction<'a>> {
    interactions
        .iter()
        .find(|interaction| interaction.field == field)
}

/// The mask of the bits the provided transaction can [preserve](crate#preservation), where the provided interactions
/// are those of the gate. If there are none, returns `None`.
fn preservable(
    transaction: &Transaction,
    interactions: &[Interaction],
    model: &Model,
) -> Option<NonZero<Word>> {
    if transaction
        .fields(model)
        .all(|field| !model[field].access_modality.is_store())
    {
        return None;
    }

    let bits = transaction
        .fields(model)
        .filter(|&field| {
            writes_to(field, interactions)
                || !matches!(*model[field].access_modality, access_modality::Store)
        })
        .fold(mask(transaction.domain), |bits, field| {
            bits & !mask(*model[field].domain)
        });

    NonZero::new(bits)
}

/// The [inert](model::variant#inert) variant written to the provided field when a gate does not contain the field. If
/// the field exposes no inert variant, returns `None`.
fn inert_variant(field: FieldId, model: &Model) -> Option<VariantId> {
    model
        .writable_variants(*model[field].schema?)
        .find(|&variant| model[variant].inert.is_some())
}

/// Collect the values of the provided results. If any of the results are errors, returns all of them combined.
fn collect<T>(results: impl IntoIterator<Item = Result<T>>) -> Result<Vec<T>> {
    let (values, errors) = results
        .into_iter()
        .partition_result::<Vec<_>, Vec<_>, _, _>();

    combine(errors)?;

    Ok(values)
}

/// Combine the provided errors into one. If there are none, returns `Ok`.
fn combine(errors: impl IntoIterator<Item = Error>) -> Result<()> {
    let combined = errors.into_iter().reduce(|mut combined, error| {
        combined.combine(error);
        combined
    });

    match combined {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The identifier generated for the provided field within a gate, such as `foo__bar__baz`.
fn field_identifier(field: FieldId, model: &Model) -> Ident {
    identifier(path(field, model))
}

/// The identifier generated for the provided register within a gate, such as `foo__bar`.
fn register_identifier(register: RegisterId, model: &Model) -> Ident {
    let peripheral = model.parent(register);

    identifier([&*model[peripheral].name, &*model[register].name])
}

/// The identifier generated for the item with the provided path within a gate, such as `foo__bar`. The names within the
/// path are separated by two underscores, as the names themselves may contain single ones.
pub fn identifier(path: impl IntoIterator<Item: Display>) -> Ident {
    format_ident!("{}", path.into_iter().join("__"))
}

/// Determine whether the provided field, or an item enclosing it, is [leaky](model#leaky) or not.
fn is_leaky(field: FieldId, model: &Model) -> bool {
    let register = model.parent(field);
    let peripheral = model.parent(register);

    model[field].leaky.is_some()
        || model[register].leaky.is_some()
        || model[peripheral].leaky.is_some()
}
