//! The input of gates.

use model::{Model, field::FieldId};
use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{
    Expr, Ident, Result, Token, braced, parenthesized,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    token::Brace,
};

use super::{collect, diagnostic};

/// The input of a gate, containing an entry for each field the gate interacts with.
#[derive(Debug, PartialEq, Eq)]
pub struct Input {
    /// The entries, in the order they were provided.
    entries: Vec<Entry>,
}

/// An entry of a gate, such as `foo::bar::baz(&mut foo.bar.baz)`, or `foo::bar::baz(foo.bar.baz) => A`.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// The path to the module of the field.
    pub path: Path,
    /// The expression producing the resource of the field.
    pub resource: Expr,
    /// The state or value written to the field, if any.
    pub destination: Option<Expr>,
}

/// The ownership a gate takes of the resource an entry provides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    /// The gate owns the resource, such as in `foo(foo)`.
    Owned,
    /// The gate borrows the resource, such as in `foo(&foo)`.
    Borrowed,
    /// The gate mutably borrows the resource, such as in `foo(&mut foo)`.
    MutablyBorrowed,
}

/// A path to a module, such as `foo::bar::baz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    /// The `::` preceding the path, if any.
    leading_colon: Option<Token![::]>,
    /// The segments, such as `foo`, `bar`, and `baz`.
    segments: Vec<Ident>,
}

impl Input {
    /// In the provided model, identify the field of each entry, in the order they were provided.
    pub fn resolve(self, model: &Model) -> Result<Vec<(FieldId, Entry)>> {
        collect(
            self.entries
                .into_iter()
                .map(|entry| Ok((entry.path.resolve(model)?, entry))),
        )
    }

    /// Parse comma-separated entries with paths relative to the provided path, adding each to the input.
    fn parse_entries(&mut self, parent: Option<&Path>, input: ParseStream) -> Result<()> {
        while !input.is_empty() {
            let path = Path::parse(parent, input)?;

            if input.peek(Brace) {
                let children;
                braced!(children in input);
                self.parse_entries(Some(&path), &children)?;
            } else {
                let resource;
                parenthesized!(resource in input);
                self.entries.push(Entry {
                    path,
                    resource: resource.parse()?,
                    destination: match input.parse::<Option<Token![=>]>>()? {
                        Some(..) => Some(input.parse()?),
                        None => None,
                    },
                });
            }

            if input.is_empty() {
                break;
            }

            input.parse::<Token![,]>()?;
        }

        Ok(())
    }
}

impl Parse for Input {
    fn parse(input: ParseStream) -> Result<Self> {
        let mut this = Self {
            entries: Vec::new(),
        };

        if input.is_empty() {
            Err(input.error("expected path to field"))?
        }

        this.parse_entries(None, input)?;

        Ok(this)
    }
}

impl Entry {
    /// Determine the ownership the gate takes of the resource.
    pub fn ownership(&self) -> Ownership {
        let mut resource = &self.resource;

        // note: an expression provided by a declarative macro is within a group
        while let Expr::Group(group) = resource {
            resource = &group.expr;
        }

        match resource {
            Expr::Reference(reference) if reference.mutability.is_some() => {
                Ownership::MutablyBorrowed
            }
            Expr::Reference(..) => Ownership::Borrowed,
            _ => Ownership::Owned,
        }
    }
}

impl Path {
    /// Parse a path relative to the provided path.
    fn parse(parent: Option<&Self>, input: ParseStream) -> Result<Self> {
        let mut path = match parent {
            Some(parent) => parent.clone(),
            None => Self {
                leading_colon: input.parse()?,
                segments: Vec::new(),
            },
        };

        path.segments
            .extend(Punctuated::<_, Token![::]>::parse_separated_nonempty_with(
                input,
                syn::ext::IdentExt::parse_any,
            )?);

        Ok(path)
    }

    /// The last segment, naming the module.
    pub fn name(&self) -> Option<&Ident> {
        self.segments.last()
    }

    /// In the provided model, find the field named by the last three segments of the path, which are the names of a
    /// peripheral, register, and field.
    fn resolve(&self, model: &Model) -> Result<FieldId> {
        let [.., peripheral_name, register_name, field_name] = self.segments.as_slice() else {
            Err(diagnostic::incomplete_path(self))?
        };

        let peripheral = model
            .peripherals()
            .find(|&peripheral| peripheral_name == model[peripheral].name.as_str())
            .ok_or_else(|| diagnostic::unresolved_peripheral(peripheral_name))?;
        let register = model
            .registers(peripheral)
            .find(|&register| register_name == model[register].name.as_str())
            .ok_or_else(|| diagnostic::unresolved_register(register_name, peripheral_name))?;

        model
            .fields(register)
            .find(|&field| field_name == model[field].name.as_str())
            .ok_or_else(|| diagnostic::unresolved_field(field_name, register_name))
    }
}

impl ToTokens for Path {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        let Self {
            leading_colon,
            segments,
        } = self;

        tokens.extend(quote::quote! { #leading_colon #(#segments)::* });
    }
}

#[cfg(test)]
mod tests {
    use model::{Model, field::access_modality::Read};
    use proc_macro2::TokenStream;
    use quote::quote;

    use super::Input;
    use crate::tests::{field, peripheral, register, spanned};

    /// In this model, fields `baz` and `qux` reside in register `bar` of peripheral `foo`, demonstrating that the
    /// segments preceding the name of the peripheral are arbitrary, and that nested paths are relative to the enclosing
    /// path.
    #[test]
    fn paths() {
        let mut model = Model::new(spanned(4));
        let foo = model.add_peripheral(peripheral("foo", 0));
        let bar = model.add_register(foo, register("bar", 0));
        let baz = model.add_field(bar, field("baz", 0, Read));
        let qux = model.add_field(bar, field("qux", 1, Read));

        for (input, expected) in [
            (
                quote! { ::bang::foo::bar::baz(a), foo::bar::qux(b) },
                [
                    (baz, quote! { ::bang::foo::bar::baz }, quote! { a }),
                    (qux, quote! { foo::bar::qux }, quote! { b }),
                ],
            ),
            (
                quote! { crate::foo { bar { qux(a), baz(b) } } },
                [
                    (qux, quote! { crate::foo::bar::qux }, quote! { a }),
                    (baz, quote! { crate::foo::bar::baz }, quote! { b }),
                ],
            ),
        ] {
            let entries = parse(input.clone())
                .resolve(&model)
                .expect("expected the paths to resolve");

            similar_asserts::assert_eq!(
                expected: expected
                    .map(|(field, path, resource)| (field, path.to_string(), resource.to_string()))
                    .to_vec(),
                found: entries
                    .into_iter()
                    .map(|(field, entry)| {
                        let path = &entry.path;
                        let resource = &entry.resource;

                        (field, quote! { #path }.to_string(), quote! { #resource }.to_string())
                    })
                    .collect::<Vec<_>>(),
                "expected the paths of `{input}` to resolve to `baz` and `qux`",
            );
        }
    }

    /// In this model, field `baz` is the only field, demonstrating the errors produced for paths that name no field.
    #[test]
    fn invalid_paths() {
        let mut model = Model::new(spanned(4));
        let foo = model.add_peripheral(peripheral("foo", 0));
        let bar = model.add_register(foo, register("bar", 0));
        model.add_field(bar, field("baz", 0, Read));

        for (input, expected) in [
            (
                quote! { bar::baz(a) },
                "expected path to field, naming its peripheral, register, and field",
            ),
            (
                quote! { bang::bar::baz(a) },
                "cannot find peripheral `bang`",
            ),
            (
                quote! { foo::bang::baz(a) },
                "cannot find register `bang` in peripheral `foo`",
            ),
            (
                quote! { foo::bar::bang(a) },
                "cannot find field `bang` in register `bar`",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: Some(expected.to_string()),
                found: parse(input.clone())
                    .resolve(&model)
                    .err()
                    .map(|error| error.to_string()),
                "expected an error to be produced for `{input}`",
            );
        }
    }

    fn parse(input: TokenStream) -> Input {
        syn::parse2(input).expect("expected the input to parse")
    }
}
