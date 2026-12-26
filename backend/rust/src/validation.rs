//! Validating the [interface](crate#interface) of a device.

use std::collections::{BTreeMap, HashMap, hash_map::Entry};

use ::diagnostic::{Diagnostic, Diagnostics, Error, Warning};
use itertools::Itertools as _;
use model::{Identifier, Model, Node, field::FieldId};
use proc_macro2::Ident;
use quote::format_ident;
use source::Spanned;

use crate::{Interface, diagnostic, entitlement::Trait, gate, path, schema::Paths};

/// The maximum number of implementations a [trait](crate#entitlements) should have.
const IMPLEMENTATION_LIMIT: usize = 32;

impl Interface<'_> {
    /// Validate that the interface can feasibly be generated, producing the diagnostics to be emitted.
    pub fn validate(&self) -> Diagnostics {
        let mut diagnostics = Diagnostics::default();

        diagnostics.extend(conflicting_modules(&self.schema_paths, self.model));
        diagnostics.extend(conflicting_identifiers(self.model));
        diagnostics.extend(many_implementations(&self.traits, self.model));

        diagnostics
    }
}

/// Validate that the modules rendered from the provided model are *unique* (do not share a path with another module).
///
/// *Note: The names of siblings are unique in a validated model, so only the modules of schemas are checked.*
fn conflicting_modules(
    schema_paths: &Paths,
    model: &Model,
) -> impl Iterator<Item = Diagnostic<Error>> {
    let mut modules = items(model)
        .into_iter()
        .map(|item| (item.path, (item.node, item.name)))
        .collect::<HashMap<_, _>>();

    schema_paths.iter().filter_map(move |(&schema, path)| {
        let name = model[schema].name.as_ref()?;

        match modules.entry(path.clone()) {
            Entry::Occupied(entry) => {
                let (node, other) = *entry.get();
                let path = entry.key().iter().join("::");

                Some(diagnostic::conflicting_modules(name, node, other, &path))
            }
            Entry::Vacant(entry) => {
                entry.insert((Node::Schema, name));
                None
            }
        }
    })
}

/// Validate that the identifiers generated for items within [gates](crate#gates) are *unique* (do not conflict with
/// those of other items).
fn conflicting_identifiers(model: &Model) -> impl Iterator<Item = Diagnostic<Error>> {
    let mut identifiers = HashMap::new();

    items(model).into_iter().filter_map(move |item| {
        match identifiers.entry(gate::identifier(&item.path)) {
            Entry::Occupied(entry) => Some(diagnostic::conflicting_identifiers(
                &item,
                entry.get(),
                entry.key(),
            )),
            Entry::Vacant(entry) => {
                entry.insert(item);
                None
            }
        }
    })
}

/// Validate that the [traits](crate#entitlements) rendered from entitlements each have at most
/// [`IMPLEMENTATION_LIMIT`] implementations.
fn many_implementations(
    traits: &BTreeMap<FieldId, Vec<Trait>>,
    model: &Model,
) -> impl Iterator<Item = Diagnostic<Warning>> {
    traits.iter().flat_map(move |(&field, traits)| {
        traits
            .iter()
            .filter(|entitlement_trait| entitlement_trait.implementations() > IMPLEMENTATION_LIMIT)
            .map(move |entitlement_trait| {
                diagnostic::many_implementations(
                    entitlement_trait.kind,
                    &model[field],
                    entitlement_trait.implementations(),
                    IMPLEMENTATION_LIMIT,
                )
            })
    })
}

/// A peripheral, register, or field of a model.
pub struct Item<'a> {
    /// The kind of the item.
    pub node: Node,
    /// The name of the item.
    pub name: &'a Spanned<Identifier>,
    /// The path of the module of the item, relative to the root of the interface.
    pub path: Vec<Ident>,
}

/// The peripherals, registers, and fields of the provided model, each preceding the items it encloses.
fn items(model: &Model) -> Vec<Item<'_>> {
    let module = |name: &Spanned<Identifier>| format_ident!("{}", name.as_str());
    let mut items = Vec::new();

    for peripheral in model.peripherals() {
        let name = &model[peripheral].name;
        let peripheral_path = vec![module(name)];
        items.push(Item {
            node: Node::Peripheral,
            name,
            path: peripheral_path.clone(),
        });

        for register in model.registers(peripheral) {
            let name = &model[register].name;
            items.push(Item {
                node: Node::Register,
                name,
                path: [peripheral_path.as_slice(), &[module(name)]].concat(),
            });
            items.extend(model.fields(register).map(|field| Item {
                node: Node::Field,
                name: &model[field].name,
                path: path(field, model),
            }));
        }
    }

    items
}

#[cfg(test)]
mod tests {
    use model::{
        Model,
        field::{Domain, Field, access_modality::Store},
    };

    use crate::{
        Interface,
        tests::{field, peripheral, register, schema, space, spanned},
    };

    /// In this model, two fields of register `bar` assume a schema, so the module of the schema is nested beside those
    /// of the fields, demonstrating that an error is emitted when the schema has the name of a field of `bar`, but not
    /// when the schema has the name of another item.
    #[test]
    fn conflicting_modules() {
        for (name, expected) in [
            ("foo", vec![]),
            ("bar", vec![]),
            (
                "baz",
                vec![
                    "schema `baz` and field `baz` result in conflicting module name `foo::bar::baz`",
                ],
            ),
        ] {
            let mut model = Model::new(spanned(4));
            let schema = model.add_schema(schema(name));
            let foo = model.add_peripheral(peripheral("foo", 0));
            let bar = model.add_register(foo, register("bar", 0));
            for (bit, name) in [(0, "baz"), (1, "bang")] {
                model.add_field(
                    bar,
                    Field {
                        schema: Some(spanned(schema)),
                        ..field(name, bit, Store)
                    },
                );
            }

            similar_asserts::assert_eq!(
                expected: expected,
                found: super::conflicting_modules(&Interface::new(&model).schema_paths, &model)
                    .map(|diagnostic| diagnostic.message)
                    .collect::<Vec<_>>(),
                "expected an error to be emitted for schema `{name}` only if a field of `bar` has the same name",
            );
        }
    }

    /// In this model, each of two peripherals contains a register, demonstrating that an error is emitted when
    /// generated identifiers conflict.
    #[test]
    fn conflicting_identifiers() {
        for (items, expected) in [
            ([("foo", "baz"), ("bar", "baz")], vec![]),
            ([("foo_bar", "baz"), ("foo", "bar_baz")], vec![]),
            (
                [("foo_", "bar"), ("foo", "_bar")],
                vec![
                    "register `foo._bar` and register `foo_.bar` result in conflicting identifier `foo___bar`",
                ],
            ),
            (
                [("foo__bar", "baz"), ("foo", "bar")],
                vec![
                    "register `foo.bar` and peripheral `foo__bar` result in conflicting identifier `foo__bar`",
                ],
            ),
        ] {
            let mut model = Model::new(spanned(4));
            for (parent, name) in items {
                let parent = model.add_peripheral(peripheral(parent, 0));
                model.add_register(parent, register(name, 0));
            }

            similar_asserts::assert_eq!(
                expected: expected,
                found: super::conflicting_identifiers(&model)
                    .map(|diagnostic| diagnostic.message)
                    .collect::<Vec<_>>(),
                "expected an error to be emitted for registers {items:?} only if the generated identifiers conflict",
            );
        }
    }

    /// In this model, writing to field `foo` requires `foo` and `bar` to inhabit any of three states each, and `baz` to
    /// inhabit any of the provided number of states, demonstrating that a warning is emitted when more than 32
    /// combinations of states satisfy the entitlements.
    #[test]
    fn many_implementations() {
        let mut model = Model::new(spanned(4));
        let bang = model.add_peripheral(peripheral("bang", 0));
        let boom = model.add_register(bang, register("boom", 0));
        let [foo, bar, baz] = [("foo", 0), ("bar", 3), ("baz", 6)].map(|(name, lsb)| {
            let domain = Domain::new(lsb + 2, lsb).expect("expected the domain to be valid");

            model.add_field(
                boom,
                Field {
                    domain: spanned(domain),
                    ..field(name, lsb, Store)
                },
            )
        });

        for (count, expected) in [
            (3, vec![]),
            (
                4,
                vec!["affordance entitlements of field `foo` entail `36` implementations"],
            ),
        ] {
            model[foo].affordance_entitlements = Some(spanned(space([vec![
                (foo, vec![0, 1, 2]),
                (bar, vec![0, 1, 2]),
                (baz, (0..count).collect()),
            ]])));

            similar_asserts::assert_eq!(
                expected: expected,
                found: super::many_implementations(&Interface::new(&model).traits, &model)
                    .map(|diagnostic| diagnostic.message)
                    .collect::<Vec<_>>(),
                "expected a warning to be emitted only if more than 32 implementations are entailed, where `baz` may \
                 inhabit {count} states",
            );
        }
    }
}
