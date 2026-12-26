//! The [elaboration](crate#elaboration) of a device.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use model::{
    Leaky, Word,
    field::{
        Domain,
        access_modality::{self, AccessModality},
    },
    variant::{AccessQualifier, Inert},
};
use source::{Span, Spanned};
use syntax::{
    ast::{
        self, Argument, Child, Declaration, DeclarationKind, EntitlementSpace, File, Fragment,
        Item, ModulePath, Name, Property, PropertyKind, Qualifier, RequirementQualifiers, Set,
        Value, set,
    },
    token::{Doc, Ident, Literal},
    util::Parsed,
};

use crate::{
    device::{Device, Field, FieldSchema, Peripheral, Register, Schema, Variant},
    diagnostic::{self, Diagnostics},
};

/// Elaborate the device the provided file contains, producing the diagnostics to be emitted. If the file does
/// not contain a device, or an item it encloses cannot be elaborated, the device is `None`.
///
/// *Note: Nodes that failed to parse are left out, as parsing already emitted a diagnostic for each.*
pub fn elaborate<'src>(file: &File<'src>) -> (Option<Device<'src>>, Diagnostics) {
    let mut elaboration = Elaboration::default();
    let device = elaboration.file(file);

    (device, elaboration.diagnostics)
}

/// An ongoing elaboration of a device, collecting the diagnostics to be emitted.
#[derive(Default)]
struct Elaboration<'src> {
    /// The map corresponding names to the schemas they define, each spanning the name in the definition. A schema with
    /// an error is `None`.
    schemas: IndexMap<Ident<'src>, Spanned<Option<Schema<'src>>>>,
    diagnostics: Diagnostics,
}

impl<'src> Elaboration<'src> {
    /// Elaborate the device the provided file contains, if any.
    fn file(&mut self, file: &File<'src>) -> Option<Device<'src>> {
        let mut devices = Vec::new();

        for item in nodes(&file.items) {
            match *item {
                Item::Import(..) => self.unsupported("imports", item.span),
                Item::Declaration(declaration) if *declaration.kind == DeclarationKind::Device => {
                    devices.push(declaration)
                }
                Item::Declaration(inner) if *inner.kind == DeclarationKind::Schema => {
                    self.schema(Spanned {
                        inner,
                        span: item.span,
                    })
                }
                Item::Declaration(..) => {}
            }
        }

        // TODO: a device may refine another, so the device to elaborate has to be chosen
        for device in devices.iter().skip(1) {
            self.unsupported("multiple devices", device.name.span);
        }

        self.device(devices.first()?)
    }

    fn device(&mut self, declaration: &Declaration<'src>) -> Option<Device<'src>> {
        self.name(declaration);

        let word_size = self
            .required(declaration, PropertyKind::WordSize)
            .and_then(|word_size| self.literal(word_size));
        let peripherals = self.children(declaration, Self::peripheral)?;

        Some(Device {
            word_size: word_size?,
            schemas: self.assumed_schemas(&peripherals),
            peripherals,
        })
    }

    /// The schemas assumed by the fields the provided peripherals enclose, in the order they were written.
    fn assumed_schemas(
        &self,
        peripherals: &[Peripheral<'src>],
    ) -> IndexMap<Ident<'src>, Schema<'src>> {
        let assumed = peripherals
            .iter()
            .flat_map(|peripheral| &peripheral.registers)
            .flat_map(|register| &register.fields)
            .filter_map(|field| match &field.schema {
                Some(FieldSchema::Assumed(name)) => Some(**name),
                _ => None,
            })
            .collect::<HashSet<_>>();

        self.schemas
            .iter()
            .filter(|(name, ..)| assumed.contains(*name))
            .filter_map(|(&name, schema)| Some((name, (**schema).clone()?)))
            .collect()
    }

    /// Elaborate the provided schema, adding it to the schemas the file defines.
    // TODO: definitions of different kinds cannot share a name either
    fn schema(&mut self, declaration: Spanned<&Declaration<'src>>) {
        let name = self.name(&declaration);
        let variants = self.children(&declaration, Self::variant);

        for property in nodes(&declaration.properties) {
            if let Property::Refines(..) = *property {
                self.unsupported("templates", property.span);
            }
        }

        let Some(name) = name else { return };

        if let Some(first) = self.schemas.get(&*name) {
            self.diagnostics.push(diagnostic::duplicate_definition(
                *declaration.kind,
                name,
                first.span,
            ));
            return;
        }

        self.schemas.insert(
            *name,
            Spanned {
                inner: variants.map(|variants| Schema {
                    name: Some(name),
                    variants,
                    docs: docs(&declaration),
                    span: declaration.span,
                }),
                span: name.span,
            },
        );
    }

    fn variant(&mut self, declaration: Spanned<&Declaration<'src>>) -> Option<Variant<'src>> {
        let name = self.name(&declaration);
        let discriminant = self
            .required(&declaration, PropertyKind::Discriminant)
            .and_then(|discriminant| self.literal(discriminant));

        Some(Variant {
            name: name?,
            discriminant: discriminant?,
            inert: inert(&declaration),
            access: access(&declaration),
            docs: docs(&declaration),
            span: declaration.span,
        })
    }

    fn peripheral(&mut self, declaration: Spanned<&Declaration<'src>>) -> Option<Peripheral<'src>> {
        let name = self.name(&declaration);
        let address = self
            .required(&declaration, PropertyKind::Placement)
            .and_then(|address| self.literal(address));
        let registers = self.children(&declaration, Self::register);

        for property in nodes(&declaration.properties) {
            match *property {
                // TODO: the access widths of a peripheral apply to each of its registers, unified with their own
                Property::Access(..) => {
                    self.unsupported("access widths of peripherals", property.span)
                }
                Property::Refines(..) => self.unsupported("templates", property.span),
                _ => {}
            }
        }

        Some(Peripheral {
            name: name?,
            address: address?,
            registers: registers?,
            ontological_entitlements: entitlements(&declaration, None),
            docs: docs(&declaration),
            leaky: leaky(&declaration),
            span: declaration.span,
        })
    }

    fn register(&mut self, declaration: Spanned<&Declaration<'src>>) -> Option<Register<'src>> {
        let name = self.name(&declaration);
        let offset = self
            .required(&declaration, PropertyKind::Placement)
            .and_then(|offset| self.literal(offset));
        let mut fields = self.children(&declaration, Self::field);
        let mut access = Vec::new();

        for property in nodes(&declaration.properties) {
            match *property {
                Property::Access(widths) => access = self.literals(widths),
                Property::Refines(..) => self.unsupported("templates", property.span),
                Property::Reset(reset) => {
                    if let Some(reset) = self.value(reset).and_then(|reset| self.literal(reset))
                        && let Some((register, fields)) = name.zip(fields.as_mut())
                    {
                        self.derive_field_resets(*register, reset, fields);
                    }
                }
                _ => {}
            }
        }

        Some(Register {
            name: name?,
            offset: offset?,
            access,
            fields: fields?,
            docs: docs(&declaration),
            leaky: leaky(&declaration),
            span: declaration.span,
        })
    }

    fn field(&mut self, declaration: Spanned<&Declaration<'src>>) -> Option<Field<'src>> {
        let name = self.name(&declaration);
        let domain = self
            .required(&declaration, PropertyKind::Placement)
            .and_then(|domain| self.domain(domain));
        let access_modality = self.access_modality(&declaration);

        let assumed = nodes(&declaration.properties).find_map(|property| match *property {
            Property::Assumes(path) => Some(path),
            _ => None,
        });
        let schema = match assumed {
            Some(path) => self.assumed_schema(&declaration, path).map(Some),
            None => self
                .children(&declaration, Self::variant)
                .map(inherent_schema),
        };

        for property in nodes(&declaration.properties) {
            if let Property::Refines(..) = *property {
                self.unsupported("templates", property.span);
            }
        }

        Some(Field {
            name: name?,
            domain: domain?,
            access_modality: access_modality?,
            reset: self.reset(&declaration, schema.as_ref()?.as_ref()),
            schema: schema?,
            ontological_entitlements: entitlements(&declaration, None),
            affordance_entitlements: entitlements(&declaration, Some(RequirementQualifiers::Write)),
            hardware_affordance_entitlements: entitlements(
                &declaration,
                Some(RequirementQualifiers::HardwareWrite),
            ),
            statewise_entitlements: statewise_entitlements(&declaration),
            docs: docs(&declaration),
            leaky: leaky(&declaration),
            span: declaration.span,
        })
    }

    /// The schema the provided field assumes, named by the provided path.
    fn assumed_schema(
        &mut self,
        field: &Declaration<'src>,
        path: &Spanned<ModulePath<'src>>,
    ) -> Option<FieldSchema<'src>> {
        let &[name] = path.segments.as_slice() else {
            self.unsupported("module paths", path.span);
            return None;
        };

        let Some(schema) = self.schemas.get(&*name) else {
            self.diagnostics.push(diagnostic::unresolved_schema(
                name,
                self.schemas.keys().copied(),
            ));
            return None;
        };

        // a schema with an error does not say which variants it would define
        if let Some(schema) = (**schema).clone() {
            self.assumed_variants(field, &schema)?;
        }

        Some(FieldSchema::Assumed(name))
    }

    /// Elaborate the variants written within the provided field, which name variants of the provided schema to impose
    /// statewise entitlements. If any has an error, returns `None`.
    fn assumed_variants(&mut self, field: &Declaration<'src>, schema: &Schema<'src>) -> Option<()> {
        let mut named = HashMap::new();

        self.children(field, |elaboration, variant| {
            let name = elaboration.name(&variant)?;

            // TODO: a variant may restate what the schema defines
            let restated = nodes(&variant.properties)
                .filter(|property| property.kind() == PropertyKind::Discriminant)
                .map(|property| property.span)
                .chain(variant.qualifiers.iter().map(|qualifier| qualifier.span));

            for span in restated {
                elaboration.unsupported("restated properties of variants", span);
            }

            if let Some(first) = named.insert(*name, name.span) {
                elaboration
                    .diagnostics
                    .push(diagnostic::duplicate_definition(*variant.kind, name, first));
            } else if !schema.variants.iter().any(|defined| *defined.name == *name) {
                elaboration.diagnostics.push(diagnostic::unresolved_variant(
                    name,
                    field,
                    schema.variants.iter().map(|defined| *defined.name),
                ));
            }

            Some(())
        })
        .map(drop)
    }

    /// The reset the provided field specifies, if any, as a value or as the name of a variant the provided schema
    /// defines.
    fn reset(
        &mut self,
        field: &Declaration<'src>,
        schema: Option<&FieldSchema<'src>>,
    ) -> Option<Spanned<Word>> {
        let argument = nodes(&field.properties).find_map(|property| match *property {
            Property::Reset(argument) => Some(argument),
            _ => None,
        })?;
        let value = self.value(argument)?;
        let (Value::Ident(inner), Some(schema)) = (*value, schema) else {
            return self.literal(value);
        };

        let name = Spanned {
            inner,
            span: value.span,
        };
        let variants = match schema {
            FieldSchema::Inherent(schema) => &schema.variants,
            FieldSchema::Assumed(name) => &self.schemas.get(&**name)?.as_ref()?.variants,
        };

        match variants.iter().find(|variant| *variant.name == *name) {
            Some(variant) => Some(Spanned {
                inner: *variant.discriminant,
                span: name.span,
            }),
            None => {
                self.diagnostics.push(diagnostic::unresolved_variant(
                    name,
                    field,
                    variants.iter().map(|variant| *variant.name),
                ));
                None
            }
        }
    }

    /// From the provided register reset, derive the resets of the store fields the register contains. A field that
    /// specifies its own reset must agree with the register.
    // TODO: a store field that is not initially static cannot define a reset, but only the model knows which are
    fn derive_field_resets(
        &mut self,
        register: Ident<'src>,
        reset: Spanned<Word>,
        fields: &mut [Field<'src>],
    ) {
        for field in fields
            .iter_mut()
            .filter(|field| field.access_modality.is_store())
        {
            let derived = Spanned {
                inner: (*reset >> field.domain.lsb()) & field.domain.max_value(),
                span: reset.span,
            };

            match field.reset {
                Some(own) if *own != *derived => self
                    .diagnostics
                    .push(diagnostic::conflicting_reset(field, own, register, derived)),
                Some(..) => {}
                None => field.reset = Some(derived),
            }
        }
    }

    /// Elaborate the declarations the provided parent contains, each with the provided function. If any has an error,
    /// returns `None`.
    fn children<T>(
        &mut self,
        parent: &Declaration<'src>,
        mut elaborate: impl FnMut(&mut Self, Spanned<&Declaration<'src>>) -> Option<T>,
    ) -> Option<Vec<T>> {
        let items = nodes(&parent.children)
            .map(|child| match *child {
                Child::Interrupts(..) => {
                    self.unsupported("interrupts", child.span);
                    None
                }
                Child::Declaration(group) if *group.kind == DeclarationKind::Group => {
                    self.unsupported("groups", group.name.span);
                    None
                }
                Child::Declaration(inner) => elaborate(
                    self,
                    Spanned {
                        inner,
                        span: child.span,
                    },
                ),
            })
            .collect::<Vec<_>>();

        items.into_iter().collect()
    }

    /// The name of the provided declaration.
    fn name(&mut self, declaration: &Declaration<'src>) -> Option<Spanned<Ident<'src>>> {
        let name = text(&declaration.name);

        if name.is_none() {
            self.unsupported("arrays", declaration.name.span);
        } else if let Some(variable) = &declaration.variable {
            self.unsupported("iteration variables", variable.span);
        }

        name
    }

    /// The access modality of the provided field.
    fn access_modality(&mut self, field: &Declaration) -> Option<Spanned<AccessModality>> {
        let access_modality = nodes(&field.qualifiers).find_map(|qualifier| match *qualifier {
            Qualifier::AccessModality(access_modality) => Some(Spanned {
                inner: match access_modality {
                    ast::AccessModality::Read => access_modality::Read,
                    ast::AccessModality::Write => access_modality::Write,
                    ast::AccessModality::ReadWrite => access_modality::ReadWrite,
                    ast::AccessModality::Store => access_modality::Store,
                    ast::AccessModality::VolatileStore => access_modality::VolatileStore,
                },
                span: qualifier.span,
            }),
            _ => None,
        });

        if access_modality.is_none() {
            self.diagnostics
                .push(diagnostic::missing_access_modality(field));
        }

        access_modality
    }

    /// The value of the property of the provided kind, which declarations of this kind require.
    fn required(
        &mut self,
        declaration: &Declaration<'src>,
        kind: PropertyKind,
    ) -> Option<Spanned<Value<'src>>> {
        let argument = nodes(&declaration.properties)
            .filter(|property| property.kind() == kind)
            .find_map(|property| match *property {
                Property::Placement(argument)
                | Property::Discriminant(argument)
                | Property::Reset(argument)
                | Property::WordSize(argument) => Some(argument),
                _ => None,
            });

        match argument {
            Some(argument) => self.value(argument),
            None => {
                self.diagnostics
                    .push(diagnostic::missing_property(declaration, kind));
                None
            }
        }
    }

    /// The single value of the provided argument.
    fn value(&mut self, argument: &Spanned<Argument<'src>>) -> Option<Spanned<Value<'src>>> {
        match **argument {
            Argument::Value(inner) => Some(Spanned {
                inner,
                span: argument.span,
            }),
            Argument::List(..) => {
                self.unsupported("lists", argument.span);
                None
            }
        }
    }

    /// The literals the provided set contains.
    // TODO: warn of repeated entries
    fn literals(&mut self, set: &Set) -> Vec<Spanned<Word>> {
        nodes(&set.entries)
            .filter_map(|entry| match *entry {
                &set::Entry::Value(inner) => self.literal(Spanned {
                    inner,
                    span: entry.span,
                }),
                set::Entry::Range(..) => {
                    self.unsupported("ranges", entry.span);
                    None
                }
            })
            .collect()
    }

    /// The integer the provided value denotes, which is expected to be a literal.
    fn literal(&mut self, value: Spanned<Value>) -> Option<Spanned<Word>> {
        match *value {
            Value::Literal(literal) => Some(Spanned {
                inner: *literal,
                span: value.span,
            }),
            _ => {
                self.diagnostics
                    .push(diagnostic::unexpected_value(value, "literal"));
                None
            }
        }
    }

    /// The domain the provided value denotes, where a literal denotes the domain of a single bit.
    fn domain(&mut self, value: Spanned<Value>) -> Option<Spanned<Domain>> {
        let (msb, lsb) = match *value {
            Value::Literal(bit) => (bit, bit),
            Value::Domain { msb, lsb } => (msb, lsb),
            Value::Ident(..) => {
                self.diagnostics
                    .push(diagnostic::unexpected_value(value, "literal or domain"));
                return None;
            }
        };

        let domain = bit(msb)
            .zip(bit(lsb))
            .and_then(|(msb, lsb)| Domain::new(msb, lsb));

        if domain.is_none() {
            self.diagnostics.push(diagnostic::invalid_domain(value));
        }

        Some(Spanned {
            inner: domain?,
            span: value.span,
        })
    }

    /// Report that the provided feature, which the provided span uses, is yet to be implemented.
    fn unsupported(&mut self, feature: &str, span: Span) {
        self.diagnostics
            .push(diagnostic::unsupported(feature, span));
    }
}

/// The text of the provided name. If the name contains an expansion, returns `None`.
fn text<'src>(name: &Name<'src>) -> Option<Spanned<Ident<'src>>> {
    match name.fragments.as_slice() {
        [fragment] => match **fragment {
            Fragment::Text(inner) => Some(Spanned {
                inner,
                span: fragment.span,
            }),
            _ => None,
        },
        _ => None,
    }
}

/// The schema inherent to a field, defining the provided variants. If no variants are provided, returns `None`.
fn inherent_schema<'src>(variants: Vec<Variant<'src>>) -> Option<FieldSchema<'src>> {
    let (first, last) = (variants.first()?.span, variants.last()?.span);

    Some(FieldSchema::Inherent(Schema {
        name: None,
        docs: Vec::new(),
        span: Span {
            end: last.end,
            ..first
        },
        variants,
    }))
}

/// The entitlement space the provided declaration specifies with the provided qualifiers, if applicable.
fn entitlements<'src>(
    declaration: &Declaration<'src>,
    qualifiers: Option<RequirementQualifiers>,
) -> Option<Spanned<EntitlementSpace<'src>>> {
    nodes(&declaration.properties).find_map(|property| match *property {
        Property::Requires {
            qualifiers: found,
            space,
        } if *found == qualifiers => Some(space.clone()),
        _ => None,
    })
}

/// The statewise entitlement spaces the variants written within the provided field specify, each paired with the name
/// of the variant.
fn statewise_entitlements<'src>(
    field: &Declaration<'src>,
) -> Vec<(Ident<'src>, Spanned<EntitlementSpace<'src>>)> {
    nodes(&field.children)
        .filter_map(|child| match *child {
            Child::Declaration(variant) => {
                Some((*text(&variant.name)?, entitlements(variant, None)?))
            }
            Child::Interrupts(..) => None,
        })
        .collect()
}

/// The leaky qualifier of the provided declaration, if applicable.
fn leaky(declaration: &Declaration) -> Option<Spanned<Leaky>> {
    nodes(&declaration.qualifiers)
        .find(|qualifier| **qualifier == &Qualifier::Leaky)
        .map(|qualifier| Spanned {
            inner: Leaky,
            span: qualifier.span,
        })
}

/// The inert qualifier of the provided variant, if applicable.
fn inert(variant: &Declaration) -> Option<Spanned<Inert>> {
    nodes(&variant.qualifiers)
        .find(|qualifier| **qualifier == &Qualifier::Inert)
        .map(|qualifier| Spanned {
            inner: Inert,
            span: qualifier.span,
        })
}

/// The access qualifier of the provided variant, if applicable.
fn access(variant: &Declaration) -> Option<Spanned<AccessQualifier>> {
    nodes(&variant.qualifiers).find_map(|qualifier| {
        let inner = match *qualifier {
            Qualifier::AccessModality(ast::AccessModality::Read) => AccessQualifier::Read,
            Qualifier::AccessModality(ast::AccessModality::Write) => AccessQualifier::Write,
            _ => return None,
        };

        Some(Spanned {
            inner,
            span: qualifier.span,
        })
    })
}

/// The doc comments preceding the provided declaration.
fn docs<'src>(declaration: &Declaration<'src>) -> Vec<Doc<'src>> {
    declaration.docs.iter().map(|doc| **doc).collect()
}

/// The position of the bit the provided literal denotes. If no register has such a bit, returns `None`.
fn bit(literal: Literal) -> Option<u8> {
    u8::try_from(*literal)
        .ok()
        .filter(|&bit| u32::from(bit) < Word::BITS)
}

/// An iterator visiting the provided nodes that parsed.
pub fn nodes<T>(nodes: &[Spanned<Parsed<T>>]) -> impl Iterator<Item = Spanned<&T>> {
    nodes.iter().filter_map(|node| match &**node {
        Parsed::Node(inner) => Some(Spanned {
            inner,
            span: node.span,
        }),
        Parsed::Error => None,
    })
}

#[cfg(test)]
mod tests {
    use model::{
        Word,
        field::{Domain, access_modality},
        variant::AccessQualifier,
    };

    use crate::{
        device::{Device, FieldSchema, Schema},
        diagnostic::{Diagnostics, Kind},
        elaboration::elaborate,
    };

    /// In this source, a device encloses one item of each kind, demonstrating that each is elaborated with the value of
    /// its properties.
    #[test]
    fn items() {
        let (device, diagnostics) = elaborate_mio(include_str!("../tests/elaboration/items.mio"));
        let device = device.expect("expected the device to be elaborated");
        let [bar] = device.peripherals.as_slice() else {
            panic!("expected device `foo` to contain only peripheral `bar`")
        };
        let [baz] = bar.registers.as_slice() else {
            panic!("expected peripheral `bar` to contain only register `baz`")
        };
        let [bang, boom] = baz.fields.as_slice() else {
            panic!("expected register `baz` to contain only fields `bang` and `boom`")
        };

        similar_asserts::assert_eq!(
            expected: Diagnostics::default(),
            found: diagnostics,
            "expected no diagnostics to be emitted by elaborating device `foo`",
        );
        similar_asserts::assert_eq!(
            expected: 4,
            found: *device.word_size,
            "expected the word size of device `foo` to be elaborated",
        );
        similar_asserts::assert_eq!(
            expected: ("bar".to_string(), 0x4000_0000, false),
            found: (bar.name.to_string(), *bar.address, bar.leaky.is_some()),
            "expected the name, address, and leakiness of peripheral `bar` to be elaborated",
        );
        similar_asserts::assert_eq!(
            expected: ("baz".to_string(), 0x4, vec![2, 4], true),
            found: (
                baz.name.to_string(),
                *baz.offset,
                baz.access.iter().map(|width| **width).collect::<Vec<_>>(),
                baz.leaky.is_some(),
            ),
            "expected the name, offset, access widths, and leakiness of register `baz` to be elaborated",
        );
        similar_asserts::assert_eq!(
            expected: ("bang".to_string(), Domain::new(3, 1), access_modality::ReadWrite),
            found: (bang.name.to_string(), Some(*bang.domain), *bang.access_modality),
            "expected the name, domain, and access modality of field `bang` to be elaborated",
        );
        similar_asserts::assert_eq!(
            expected: vec!["first".to_string(), "second".to_string()],
            found: bang.docs.iter().map(|doc| doc.to_string()).collect::<Vec<_>>(),
            "expected the doc comments preceding field `bang` to be elaborated",
        );
        similar_asserts::assert_eq!(
            expected: Domain::new(7, 7),
            found: Some(*boom.domain),
            "expected the literal placing field `boom` to denote the domain of a single bit",
        );
    }

    /// In this source, the device is preceded by definitions, demonstrating that only the items the device encloses are
    /// elaborated.
    #[test]
    fn definitions() {
        let (device, diagnostics) =
            elaborate_mio(include_str!("../tests/elaboration/definitions.mio"));

        similar_asserts::assert_eq!(
            expected: (Some(0), Diagnostics::default()),
            found: (device.map(|device| device.peripherals.len()), diagnostics),
            "expected peripheral `foo` to be left out of device `baz`, with no diagnostics emitted",
        );
    }

    /// In this source, field `boom` assumes schema `foo` and field `qux` defines variants of its own, demonstrating
    /// that a field exposes the variants of either, and that a schema no field assumes is left out of the device.
    #[test]
    fn schemas() {
        let (device, diagnostics) = elaborate_mio(include_str!("../tests/elaboration/schemas.mio"));
        let device = device.expect("expected the device to be elaborated");
        let [boom, qux] = device.peripherals[0].registers[0].fields.as_slice() else {
            panic!("expected register `boom` to contain only fields `boom` and `qux`")
        };

        similar_asserts::assert_eq!(
            expected: Diagnostics::default(),
            found: diagnostics,
            "expected no diagnostics to be emitted by elaborating device `baz`",
        );
        similar_asserts::assert_eq!(
            expected: vec![(
                "foo".to_string(),
                vec![
                    ("A".to_string(), 0, false, Some(AccessQualifier::Read)),
                    ("B".to_string(), 1, true, Some(AccessQualifier::Write)),
                ],
            )],
            found: device
                .schemas
                .iter()
                .map(|(name, schema)| (name.to_string(), variants(schema)))
                .collect::<Vec<_>>(),
            "expected device `baz` to contain schema `foo` only, as no field assumes schema `bar`",
        );
        similar_asserts::assert_eq!(
            expected: Some("foo".to_string()),
            found: match &boom.schema {
                Some(FieldSchema::Assumed(name)) => Some(name.to_string()),
                _ => None,
            },
            "expected field `boom` to assume schema `foo`",
        );
        similar_asserts::assert_eq!(
            expected: Some(vec![("D".to_string(), 0, false, None)]),
            found: match &qux.schema {
                Some(FieldSchema::Inherent(schema)) => Some(variants(schema)),
                _ => None,
            },
            "expected the schema inherent to field `qux` to define variant `D`",
        );
    }

    /// In this source, register `bar` specifies a reset, demonstrating that the resets of the store fields the
    /// register contains are derived from it, and that a field may restate its own.
    #[test]
    fn resets() {
        let (device, diagnostics) = elaborate_mio(include_str!("../tests/elaboration/resets.mio"));
        let device = device.expect("expected the device to be elaborated");
        let resets = |register: usize| {
            device.peripherals[0].registers[register]
                .fields
                .iter()
                .map(|field| field.reset.map(|reset| *reset))
                .collect::<Vec<_>>()
        };

        similar_asserts::assert_eq!(
            expected: Diagnostics::default(),
            found: diagnostics,
            "expected no diagnostics to be emitted by elaborating device `foo`",
        );
        similar_asserts::assert_eq!(
            expected: vec![Some(0b10), Some(0b01), None],
            found: resets(0),
            "expected only the resets of store fields `baz` and `bang` to be derived from the reset of register `bar`",
        );
        similar_asserts::assert_eq!(
            expected: vec![Some(5)],
            found: resets(1),
            "expected field `qux` to have the reset it specifies",
        );
    }

    #[test]
    fn schema_errors() {
        assert_diagnostics(
            include_str!("../tests/elaboration/schema_errors.mio"),
            &[
                (
                    Kind::MissingProperty,
                    "expected property `~` on variant `A`",
                ),
                (
                    Kind::DuplicateDefinition,
                    "schema `foo` is defined more than once",
                ),
                (Kind::Unresolved, "cannot find schema `fooo`"),
                (
                    Kind::Unresolved,
                    "cannot find variant `Enable` in field `c`",
                ),
                (Kind::UnexpectedValue, "expected literal, found `Enabled`"),
            ],
        );
    }

    /// In this source, fields assuming schema `foo` write variants of their own, demonstrating that they name the
    /// variants the schema defines, rather than defining more.
    #[test]
    fn assumed_variants() {
        assert_diagnostics(
            include_str!("../tests/elaboration/assumed_variants.mio"),
            &[
                (Kind::Unresolved, "cannot find variant `C` in field `bang`"),
                (
                    Kind::DuplicateDefinition,
                    "variant `A` is defined more than once",
                ),
                (
                    Kind::Unsupported,
                    "restated properties of variants are not supported yet",
                ),
                (
                    Kind::Unsupported,
                    "restated properties of variants are not supported yet",
                ),
            ],
        );
    }

    #[test]
    fn conflicting_resets() {
        assert_diagnostics(
            include_str!("../tests/elaboration/conflicting_resets.mio"),
            &[(
                Kind::ConflictingReset,
                "reset `0x0` of field `boom` conflicts with reset of register `baz`",
            )],
        );
    }

    #[test]
    fn missing_properties() {
        assert_diagnostics(
            include_str!("../tests/elaboration/missing_properties.mio"),
            &[
                (
                    Kind::MissingProperty,
                    "expected property `wordsize` on device `foo`",
                ),
                (
                    Kind::MissingProperty,
                    "expected property `@` on peripheral `bar`",
                ),
                (
                    Kind::MissingProperty,
                    "expected property `@` on register `baz`",
                ),
                (
                    Kind::MissingProperty,
                    "expected property `@` on field `qux`",
                ),
                (
                    Kind::MissingAccessModality,
                    "expected access modality on field `qux`",
                ),
            ],
        );
    }

    #[test]
    fn unexpected_values() {
        assert_diagnostics(
            include_str!("../tests/elaboration/unexpected_values.mio"),
            &[
                (Kind::UnexpectedValue, "expected literal, found `four`"),
                (Kind::UnexpectedValue, "expected literal, found `1:0`"),
                (
                    Kind::UnexpectedValue,
                    "expected literal or domain, found `A`",
                ),
                (Kind::InvalidDomain, "invalid domain `0:1`"),
                (Kind::InvalidDomain, "invalid domain `64`"),
                (Kind::UnexpectedValue, "expected literal, found `A`"),
            ],
        );
    }

    /// In this source, the device uses parts of the language that are yet to be implemented, demonstrating that none is
    /// ignored silently.
    #[test]
    fn unsupported_features() {
        assert_diagnostics(
            include_str!("../tests/elaboration/unsupported_features.mio"),
            &[
                (Kind::Unsupported, "imports are not supported yet"),
                (Kind::Unsupported, "multiple devices are not supported yet"),
                (Kind::Unsupported, "arrays are not supported yet"),
                (Kind::Unsupported, "lists are not supported yet"),
                (Kind::Unsupported, "groups are not supported yet"),
                (Kind::Unsupported, "templates are not supported yet"),
                (
                    Kind::Unsupported,
                    "access widths of peripherals are not supported yet",
                ),
                (Kind::Unsupported, "interrupts are not supported yet"),
            ],
        );
    }

    /// Assert that elaborating the provided source text emits diagnostics of the provided kinds and messages.
    fn assert_diagnostics(text: &str, expected: &[(Kind, &str)]) {
        let (.., diagnostics) = elaborate_mio(text);

        similar_asserts::assert_eq!(
            expected: expected.iter().map(|(.., message)| *message).collect::<Vec<_>>(),
            found: diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>(),
            "expected the diagnostics emitted by elaborating {text:?} to have these messages",
        );

        for (&(kind, message), diagnostic) in expected.iter().zip(&diagnostics) {
            similar_asserts::assert_eq!(
                expected: true,
                found: diagnostic.is(kind),
                "expected diagnostic {message:?} to be of kind `{kind:?}`",
            );
        }
    }

    /// The name, discriminant, inertness, and access qualifier of each variant the provided schema defines.
    fn variants(schema: &Schema) -> Vec<(String, Word, bool, Option<AccessQualifier>)> {
        schema
            .variants
            .iter()
            .map(|variant| {
                (
                    variant.name.to_string(),
                    *variant.discriminant,
                    variant.inert.is_some(),
                    variant.access.map(|access| *access),
                )
            })
            .collect()
    }

    /// Elaborate the device the provided source text contains.
    fn elaborate_mio(text: &str) -> (Option<Device<'_>>, Diagnostics) {
        let (file, diagnostics) = syntax::parse(text, 0);

        similar_asserts::assert_eq!(
            expected: Diagnostics::default(),
            found: diagnostics,
            "expected no diagnostics to be emitted by parsing {text:?}",
        );

        elaborate(&file)
    }
}
