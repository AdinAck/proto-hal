//! The composition of a [model](Model) from an [elaborated](crate#elaboration) device.

use std::collections::{BTreeMap, HashMap};

use model::{
    Model,
    entitlement::{ImposedSpace, Space},
    peripheral::PeripheralId,
    register::RegisterId,
    schema::SchemaId,
};
use source::Spanned;
use syntax::{
    ast::EntitlementSpace,
    token::{Doc, Ident},
};

use crate::{
    device::{Device, Field, FieldSchema, Peripheral, Register, Schema},
    diagnostic::Diagnostics,
    resolution::Resolution,
};

/// Create a model containing the items the provided device encloses, producing the diagnostics to be emitted. An
/// entitlement space with a path that cannot be resolved is left out of the model.
pub fn compose_device(device: Device) -> (Model, Diagnostics) {
    let mut composition = Composition {
        model: Model::new(device.word_size),
        schemas: HashMap::new(),
        spaces: Vec::new(),
    };

    for (name, schema) in device.schemas {
        let schema = composition.add_schema(schema);

        composition.schemas.insert(name, schema);
    }

    for peripheral in device.peripherals {
        composition.add_peripheral(peripheral);
    }

    composition.impose_spaces()
}

/// A model being composed from an elaborated device.
struct Composition<'src> {
    model: Model,
    /// The map corresponding names to the handles of the assumed schemas they define.
    schemas: HashMap<Ident<'src>, SchemaId>,
    /// The entitlement spaces to be imposed. Their paths may refer to any item, so they are resolved once the model
    /// contains all of them.
    spaces: Vec<(ImposedSpace, Spanned<EntitlementSpace<'src>>)>,
}

impl<'src> Composition<'src> {
    /// Resolve the entitlement spaces and impose them within the model, producing the model and the diagnostics to be
    /// emitted.
    fn impose_spaces(mut self) -> (Model, Diagnostics) {
        let mut resolution = Resolution::new(&self.model);
        let spaces = self
            .spaces
            .iter()
            .filter_map(|(imposed, space)| Some((*imposed, resolution.space(*imposed, space)?)))
            .collect::<Vec<_>>();
        let diagnostics = resolution.diagnostics;

        for (imposed, space) in spaces {
            impose(&mut self.model, imposed, space);
        }

        (self.model, diagnostics)
    }

    /// Add the provided peripheral, and the items it encloses, to the composition.
    fn add_peripheral(&mut self, peripheral: Peripheral<'src>) {
        let id = self.model.add_peripheral(model::peripheral::Peripheral {
            name: owned(peripheral.name),
            address: peripheral.address,
            ontological_entitlements: None,
            docs: owned_docs(peripheral.docs),
            leaky: peripheral.leaky,
            span: peripheral.span,
        });

        self.add_space(
            ImposedSpace::PeripheralOntological(id),
            peripheral.ontological_entitlements,
        );

        for register in peripheral.registers {
            self.add_register(id, register);
        }
    }

    /// Add the provided register, and the fields it contains, to the provided peripheral.
    fn add_register(&mut self, peripheral: PeripheralId, register: Register<'src>) {
        let id = self.model.add_register(
            peripheral,
            model::register::Register {
                name: owned(register.name),
                offset: register.offset,
                access: register.access,
                docs: owned_docs(register.docs),
                leaky: register.leaky,
                span: register.span,
            },
        );

        for field in register.fields {
            self.add_field(id, field);
        }
    }

    /// Add the provided field to the provided register.
    fn add_field(&mut self, register: RegisterId, field: Field<'src>) {
        let schema = field.schema.map(|schema| match schema {
            FieldSchema::Assumed(name) => Spanned {
                inner: self.schemas[&*name],
                span: name.span,
            },
            FieldSchema::Inherent(schema) => Spanned {
                span: schema.span,
                inner: self.add_schema(schema),
            },
        });

        let id = self.model.add_field(
            register,
            model::field::Field {
                name: owned(field.name),
                domain: field.domain,
                access_modality: field.access_modality,
                schema,
                reset: field.reset,
                ontological_entitlements: None,
                affordance_entitlements: None,
                hardware_affordance_entitlements: None,
                statewise_entitlements: BTreeMap::new(),
                docs: owned_docs(field.docs),
                leaky: field.leaky,
                span: field.span,
            },
        );

        self.add_space(
            ImposedSpace::FieldOntological(id),
            field.ontological_entitlements,
        );
        self.add_space(ImposedSpace::Affordance(id), field.affordance_entitlements);
        self.add_space(
            ImposedSpace::HardwareAffordance(id),
            field.hardware_affordance_entitlements,
        );

        for (name, space) in field.statewise_entitlements {
            let variant = schema
                .iter()
                .flat_map(|schema| self.model.variants(**schema))
                .find(|&variant| *self.model[variant].name == *name)
                .expect(
                    "expected the schema to define each variant imposing statewise entitlements",
                );

            self.add_space(ImposedSpace::Statewise(id, variant), Some(space));
        }
    }

    /// Add the provided entitlement space, if any, to the spaces to be imposed.
    fn add_space(&mut self, imposed: ImposedSpace, space: Option<Spanned<EntitlementSpace<'src>>>) {
        self.spaces.extend(space.map(|space| (imposed, space)));
    }

    /// Add the provided schema, and the variants it defines, to the composition, producing its handle.
    fn add_schema(&mut self, schema: Schema) -> SchemaId {
        let id = self.model.add_schema(model::schema::Schema {
            name: schema.name.map(owned),
            docs: owned_docs(schema.docs),
            span: schema.span,
        });

        for variant in schema.variants {
            self.model.add_variant(
                id,
                model::variant::Variant {
                    name: owned(variant.name),
                    discriminant: variant.discriminant,
                    inert: variant.inert,
                    access: variant.access,
                    docs: owned_docs(variant.docs),
                    span: variant.span,
                },
            );
        }

        id
    }
}

/// Impose the provided resolved space within the provided model.
fn impose(model: &mut Model, imposed: ImposedSpace, space: Spanned<Space>) {
    match imposed {
        ImposedSpace::PeripheralOntological(peripheral) => {
            model[peripheral].ontological_entitlements = Some(space)
        }
        ImposedSpace::FieldOntological(field) => {
            model[field].ontological_entitlements = Some(space)
        }
        ImposedSpace::Affordance(field) => model[field].affordance_entitlements = Some(space),
        ImposedSpace::HardwareAffordance(field) => {
            model[field].hardware_affordance_entitlements = Some(space)
        }
        ImposedSpace::Statewise(field, variant) => {
            model[field].statewise_entitlements.insert(variant, space);
        }
    }
}

/// The provided name, as the model stores it.
fn owned(name: Spanned<Ident>) -> Spanned<String> {
    Spanned {
        inner: name.to_string(),
        span: name.span,
    }
}

/// The provided doc comments, as the model stores them.
fn owned_docs(docs: Vec<Doc>) -> Vec<String> {
    docs.iter().map(Doc::to_string).collect()
}

#[cfg(test)]
mod tests {
    use model::{Word, entitlement::Space};
    use source::{Sources, Spanned};

    use crate::{composition::compose_device, elaboration::elaborate};

    /// In this source, peripheral `foo` and field `baz` impose an entitlement space of each kind, demonstrating that
    /// each is imposed by the item it is written on, including the statewise space of a variant of an assumed schema.
    #[test]
    fn imposed_spaces() {
        let text = "schema bar { variant A ~ 0 variant B ~ 1 }

            device foo wordsize 4 {
                peripheral foo @ 0 requires bar.bar.bar.0 {
                    register foo @ 0 {
                        volatile store field baz @ 0 assumes bar
                            requires bar.bar.bar.1
                            write requires bar.bar.bar.2
                            hardware write requires bar.bar.bar.3
                        {
                            variant B requires bar.bar.bar.4
                        }
                    }
                }
                peripheral bar @ 0x100 {
                    register bar @ 0 {
                        store field bar @ 2:0
                    }
                }
            }";
        let sources = Sources::default();
        let (source, ..) = sources.add("foo.mio".into(), text.to_string());
        let (file, ..) = syntax::parse(text, source);
        let (device, ..) = elaborate(&file);
        let (model, diagnostics) =
            compose_device(device.expect("expected the device to be elaborated"));

        similar_asserts::assert_eq!(
            expected: 0,
            found: diagnostics.len(),
            "expected no diagnostics to be emitted by composing device `foo`",
        );

        let peripheral = model
            .peripherals()
            .next()
            .expect("expected the model to contain peripheral `foo`");
        let field = model
            .registers(peripheral)
            .flat_map(|register| model.fields(register))
            .next()
            .expect("expected peripheral `foo` to enclose field `baz`");
        let field = &model[field];
        let statewise = field
            .statewise_entitlements
            .iter()
            .map(|(&variant, space)| (model[variant].name.as_str(), state(Some(space))))
            .collect::<Vec<_>>();

        similar_asserts::assert_eq!(
            expected: Some(0),
            found: state(model[peripheral].ontological_entitlements.as_ref()),
            "expected peripheral `foo` to impose its ontological entitlements",
        );
        similar_asserts::assert_eq!(
            expected: Some(1),
            found: state(field.ontological_entitlements.as_ref()),
            "expected field `baz` to impose its ontological entitlements",
        );
        similar_asserts::assert_eq!(
            expected: Some(2),
            found: state(field.affordance_entitlements.as_ref()),
            "expected field `baz` to impose its affordance entitlements",
        );
        similar_asserts::assert_eq!(
            expected: Some(3),
            found: state(field.hardware_affordance_entitlements.as_ref()),
            "expected field `baz` to impose its hardware affordance entitlements",
        );
        similar_asserts::assert_eq!(
            expected: vec![("B", Some(4))],
            found: statewise,
            "expected variant `B` of field `baz` to impose its statewise entitlements",
        );
    }

    /// The first state the provided space entitles, if any.
    fn state(space: Option<&Spanned<Space>>) -> Option<Word> {
        let (.., entitlement) = space?.patterns.first()?.entitlements.first()?;

        entitlement.states().next().map(|state| *state)
    }
}
