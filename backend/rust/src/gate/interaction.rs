//! Interactions between a gate and fields.

use model::{
    Model,
    field::{FieldId, access_modality::*},
};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::{ToTokens as _, format_ident, quote};
use syn::{Expr, Result};

use super::{
    diagnostic, field_identifier,
    input::{Entry, Ownership},
    register_identifier,
    state::State,
};
use crate::{
    field,
    variant::{READ_VARIANT, WRITE_VARIANT},
    word,
};

/// The interaction of a gate with a field, as described by an [entry](Entry) of the gate.
#[derive(Debug, PartialEq, Eq)]
pub struct Interaction<'a> {
    /// The field.
    pub field: FieldId,
    /// The entry describing the interaction.
    pub entry: &'a Entry,
    /// What the gate does with the field.
    pub kind: Kind<'a>,
}

/// What a gate does with a field.
#[derive(Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    /// Produce the value of the field, such as in `foo(&mut foo)`.
    Read,
    /// Make the state of the field known to the gate, without accessing the field, such as in `foo(&foo)`.
    View,
    /// Write to, or dynamically transition, the field, such as in `foo(&mut foo) => bar`. The value of the associated
    /// expression is only known at run time.
    Dynamic(&'a Expr),
    /// Statically transition the field to the associated state, such as in `foo(foo) => A`.
    Static(State<'a>),
}

impl<'a> Interaction<'a> {
    /// Create the read of the provided field.
    pub fn read(field: FieldId, entry: &'a Entry, model: &Model) -> Result<Self> {
        let properties = &model[field];
        let modality = *properties.access_modality;

        if let Write = modality {
            Err(diagnostic::unreadable_field(entry, properties))?
        }

        if properties
            .schema
            .is_some_and(|schema| model.readable_variants(*schema).next().is_none())
        {
            Err(diagnostic::no_readable_variants(entry, properties))?
        }

        match (modality, entry.ownership()) {
            (Store, Ownership::Borrowed)
            | (Read | ReadWrite | VolatileStore, Ownership::MutablyBorrowed) => {}
            (Store, ..) => Err(diagnostic::unshared_read(entry, properties))?,
            (Read | Write | ReadWrite | VolatileStore, ..) => {
                Err(diagnostic::immutable_read(entry, properties))?
            }
        }

        Ok(Self {
            field,
            entry,
            kind: Kind::Read,
        })
    }

    /// Create the view of the provided field.
    pub fn view(field: FieldId, entry: &'a Entry, model: &Model) -> Result<Self> {
        let properties = &model[field];
        let modality = *properties.access_modality;

        if !modality.is_store() {
            Err(diagnostic::stateless_view(entry, properties))?
        }

        if let Ownership::Owned = entry.ownership() {
            Err(diagnostic::owned_view(entry, properties))?
        }

        Ok(Self {
            field,
            entry,
            kind: Kind::View,
        })
    }

    /// Create the write to, or transition of, the provided field with the provided destination. The interaction is
    /// static when the entry moves the resource, and dynamic when the entry mutably borrows the resource.
    pub fn write(
        field: FieldId,
        entry: &'a Entry,
        destination: &'a Expr,
        model: &Model,
    ) -> Result<Self> {
        let properties = &model[field];
        let modality = *properties.access_modality;

        if let Read = modality {
            Err(diagnostic::unwritable_field(entry, properties))?
        }

        if properties
            .schema
            .is_some_and(|schema| model.writable_variants(*schema).next().is_none())
        {
            Err(diagnostic::no_writable_variants(entry, properties))?
        }

        let kind = match (entry.ownership(), modality) {
            (Ownership::MutablyBorrowed, ..) => Kind::Dynamic(destination),
            (Ownership::Borrowed, ..) => Err(diagnostic::immutable_write(entry, properties))?,
            (Ownership::Owned, VolatileStore)
                if properties.hardware_affordance_entitlements.is_none() =>
            {
                Err(diagnostic::volatile_transition(entry, properties))?
            }
            (Ownership::Owned, Store | VolatileStore) => {
                Kind::Static(State::new(field, destination, model)?)
            }
            (Ownership::Owned, Read | Write | ReadWrite) => {
                Err(diagnostic::stateless_transition(entry, properties))?
            }
        };

        Ok(Self { field, entry, kind })
    }

    /// Whether the interaction entails a write to the field or not.
    pub fn entails_write(&self) -> bool {
        match self.kind {
            Kind::Read | Kind::View => false,
            Kind::Dynamic(..) | Kind::Static(..) => true,
        }
    }

    /// An iterator visiting the generic parameters of the gate that represent states of the field, namely the state the
    /// field inhabits before the gate, and the inferred destination of its transition, if applicable. If the field must
    /// be dynamic, or has no state, the iterator is empty.
    pub fn generics(&self, model: &Model) -> impl Iterator<Item = Ident> {
        let (inhabited, destination) = match &self.kind {
            Kind::Read | Kind::Dynamic(..) => (None, None),
            Kind::Static(State::Inferred(state)) => (Some(self.state(model)), Some(state.clone())),
            Kind::View | Kind::Static(..) => (Some(self.state(model)), None),
        };

        inhabited.into_iter().chain(destination)
    }

    /// The generic parameter representing the state whose value the gate writes to the field. If the value is provided
    /// by the entry, returns `None`.
    ///
    /// # Panics
    ///
    /// If the interaction is a read, as a read writes nothing.
    pub fn written_generic(&self, model: &Model) -> Option<Ident> {
        match &self.kind {
            Kind::Read => {
                unreachable!("violated invariant: expected the interaction not to be a read")
            }
            Kind::View => Some(self.state(model)),
            Kind::Static(State::Inferred(state)) => Some(state.clone()),
            Kind::Dynamic(..) | Kind::Static(..) => None,
        }
    }

    /// The type through which the gate accepts the resource of the field, such as
    /// `foo::bar::baz::Baz<State__foo__bar__baz>` for a static transition, or
    /// `&mut foo::bar::baz::Baz<::proto_hal::stasis::Dynamic>` for a dynamic one.
    pub fn resource_ty(&self, model: &Model) -> TokenStream {
        let path = &self.entry.path;
        let properties = &model[self.field];
        let ty = field::type_name(properties);
        let dynamic = field::dynamic(properties);
        let state = self.state(model);

        match (&self.kind, *properties.access_modality) {
            (Kind::Read, Store) => quote! { &#path::#dynamic },
            (Kind::Read | Kind::Dynamic(..), ..) => quote! { &mut #path::#dynamic },
            (Kind::View, ..) => quote! { &#path::#ty<#state> },
            (Kind::Static(..), ..) => quote! { #path::#ty<#state> },
        }
    }

    /// The type of the resource the gate produces, such as `foo::bar::baz::Baz<foo::bar::baz::A>`. If the interaction
    /// is not a static transition, returns `None`, as the resource is only borrowed by the gate.
    pub fn produced_ty(&self, model: &Model) -> Option<TokenStream> {
        let path = &self.entry.path;
        let ty = field::type_name(&model[self.field]);
        let state = self.destination_ty(model)?;

        Some(quote! { #path::#ty<#state> })
    }

    /// The type of the state the interaction transitions the field to. If the interaction is not a static transition,
    /// returns `None`.
    pub fn destination_ty(&self, model: &Model) -> Option<TokenStream> {
        match &self.kind {
            Kind::Static(state) => Some(state.ty(&self.entry.path, &model[self.field])),
            Kind::Read | Kind::View | Kind::Dynamic(..) => None,
        }
    }

    /// The type of the value read from the field. If the field is enumerated, the type is the enumeration of the
    /// variants read from it, such as `foo::bar::baz::ReadVariant`. If the field is numeric, the type is that of a
    /// word, such as `u32`.
    pub fn read_ty(&self, model: &Model) -> TokenStream {
        match model[self.field].schema {
            Some(..) => {
                let path = &self.entry.path;

                quote! { #path::#READ_VARIANT }
            }
            None => word(model).into_token_stream(),
        }
    }

    /// The value of the field within the value read from its register, such as `(foo__bar >> 2u8) & 15`.
    pub fn read_value(&self, model: &Model) -> TokenStream {
        let register = register_identifier(model.parent(self.field), model);
        let properties = &model[self.field];
        let lsb = properties.domain.lsb();
        let max = Literal::u64_unsuffixed(properties.domain.max_value());
        let bits = quote! { (#register >> #lsb) & #max };

        match properties.schema {
            Some(..) => {
                let ty = self.read_ty(model);

                quote! { unsafe { #ty::from_bits(#bits) } }
            }
            None => bits,
        }
    }

    /// The type of the value written to the field, when the value is only known at run time. If the field is
    /// enumerated, the type is the enumeration of the variants written to it, such as `foo::bar::baz::WriteVariant`. If
    /// the field is numeric, the type is that of a word, such as `u32`.
    pub fn write_ty(&self, model: &Model) -> TokenStream {
        match model[self.field].schema {
            Some(..) => {
                let path = &self.entry.path;

                quote! { #path::#WRITE_VARIANT }
            }
            None => word(model).into_token_stream(),
        }
    }

    /// The bits written to the field, as a word, such as `<foo::bar::baz::A as foo::bar::baz::State>::VALUE as u32`.
    ///
    /// # Panics
    ///
    /// If the interaction is a read, as a read writes nothing.
    pub fn write_bits(&self, model: &Model) -> TokenStream {
        let word = word(model);
        let properties = &model[self.field];
        let path = &self.entry.path;

        match &self.kind {
            Kind::Read => {
                unreachable!("violated invariant: expected the interaction not to be a read")
            }
            Kind::View => {
                let state = self.state(model);

                quote! { <#state as #path::State>::VALUE as #word }
            }
            Kind::Dynamic(..) => {
                let value = field_identifier(self.field, model);

                match properties.schema {
                    Some(..) => quote! { #value as #word },
                    None => {
                        let max = Literal::u64_unsuffixed(properties.domain.max_value());

                        quote! { #value & #max }
                    }
                }
            }
            Kind::Static(state) => {
                let state = state.ty(path, properties);
                let value = quote! { <#state as #path::State>::VALUE as #word };

                match properties.schema {
                    Some(..) => value,
                    None => {
                        let max = Literal::u64_unsuffixed(properties.domain.max_value());
                        let message = format!("value exceeds field `{}`", *properties.name);

                        quote! {
                            const {
                                let value = #value;
                                assert!(value <= #max, #message);
                                value
                            }
                        }
                    }
                }
            }
        }
    }

    /// The descriptor of a write or transition, namely "transition to `foo.A`" for a static transition to a variant,
    /// "transition of field `foo`" for any other transition, or "write to field `foo`" for a write.
    pub fn descriptor(&self, model: &Model) -> String {
        let field = &model[self.field];
        let name = &*field.name;

        match &self.kind {
            Kind::Static(State::Variant { name: state, .. }) => {
                format!("transition to `{name}.{state}`")
            }
            _ if field.access_modality.is_store() => format!("transition of field `{name}`"),
            _ => format!("write to field `{name}`"),
        }
    }

    /// The name of the generic parameter representing the state the field inhabits before the gate, such as
    /// `State__foo__bar__baz`.
    pub fn state(&self, model: &Model) -> Ident {
        format_ident!("State__{}", field_identifier(self.field, model))
    }
}
