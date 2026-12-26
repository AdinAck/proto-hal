//! The transactions a gate performs on registers.

use model::{
    Model, Word,
    field::{Domain, FieldId},
    register::RegisterId,
};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;
use syn::Result;

use super::{diagnostic, interaction::Interaction, register_identifier};
use crate::{integer, word};

/// A read of, or write to, bits of a register, all of which are accessed simultaneously.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transaction {
    /// The register.
    pub register: RegisterId,
    /// The bits accessed.
    pub domain: Domain,
}

impl Transaction {
    /// Create a transaction performing the narrowest [permitted access](crate#accesses) that covers the fields of the
    /// provided interactions, all residing within the same register. If the fields cannot be covered, returns an error.
    ///
    /// # Panics
    ///
    /// If no interactions are provided.
    pub fn new(interactions: &[&Interaction], model: &Model) -> Result<Self> {
        let register = model.parent(interactions[0].field);
        let covered = interactions
            .iter()
            .map(|interaction| *model[interaction.field].domain)
            .reduce(span)
            .expect("expected at least one interaction");
        let domain = model
            .access_domains(register)
            .filter(|domain| domain.contains(covered))
            .min_by_key(|domain| domain.width());

        match domain {
            Some(domain) => Ok(Self { register, domain }),
            None => Err(diagnostic::inaccessible_fields(interactions, model)),
        }
    }

    /// An iterator visiting all fields occupying bits the transaction accesses, in the order they were added.
    pub fn fields(&self, model: &Model) -> impl Iterator<Item = FieldId> {
        let accessed = mask(self.domain);

        model
            .fields(self.register)
            .filter(move |&field| accessed & mask(*model[field].domain) != 0)
    }

    /// Render the statement reading the bits, bound at their position within the register.
    pub fn read(&self, model: &Model) -> TokenStream {
        let name = register_identifier(self.register, model);
        let address = self.address(model);
        let ty = self.ty();
        let word = word(model);
        let lsb = self.domain.lsb();

        quote! {
            let #name = (unsafe { ::core::ptr::read_volatile(#address as *const #ty) } as #word) << #lsb;
        }
    }

    /// Render the statement writing the bits, provided at their position within the register.
    pub fn write(&self, bits: TokenStream, model: &Model) -> TokenStream {
        let address = self.address(model);
        let ty = self.ty();
        let lsb = self.domain.lsb();

        quote! {
            unsafe { ::core::ptr::write_volatile(#address as *mut #ty, ((#bits) >> #lsb) as #ty) };
        }
    }

    /// The address of the first byte accessed.
    fn address(&self, model: &Model) -> Literal {
        let peripheral = model.parent(self.register);
        let byte = Word::from(self.domain.lsb() / 8);

        Literal::u64_unsuffixed(*model[peripheral].address + *model[self.register].offset + byte)
    }

    /// The integer type of the size of the transaction.
    fn ty(&self) -> Ident {
        integer(Word::from(self.domain.width() / 8))
    }
}

/// The mask of the bits the provided domain occupies.
pub fn mask(domain: Domain) -> Word {
    domain.max_value() << domain.lsb()
}

/// The narrowest domain containing both of the provided domains.
pub fn span(a: Domain, b: Domain) -> Domain {
    Domain::new(a.msb().max(b.msb()), a.lsb().min(b.lsb()))
        .expect("expected the bits of a valid domain to be in order")
}
