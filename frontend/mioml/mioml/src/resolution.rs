//! The resolution of the paths naming the states [entitlements](model::entitlement) entitle.

use indexmap::{IndexMap, map::Entry};
use model::{
    Model, Word,
    entitlement::{Entitlement, ImposedSpace, Pattern, Space},
    field::FieldId,
    peripheral::PeripheralId,
    register::RegisterId,
};
use source::Spanned;
use syntax::ast::{self, DevicePath, EntitlementSpace, Fragment, Name, Value, set};

use crate::{
    diagnostic::{self, Diagnostics},
    elaboration::nodes,
};

/// What a name within a path refers to.
#[derive(Debug, Clone, Copy)]
enum Item {
    /// The device.
    Device,
    /// The associated peripheral.
    Peripheral(PeripheralId),
    /// The associated register.
    Register(RegisterId),
    /// The associated field.
    Field(FieldId),
    /// The associated state of the associated field.
    State(FieldId, Word),
}

impl Item {
    /// The kind of the item, such as "field".
    fn kind(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Peripheral(..) => "peripheral",
            Self::Register(..) => "register",
            Self::Field(..) => "field",
            Self::State(..) => "state",
        }
    }
}

/// An ongoing resolution of paths to the items of a model, collecting the diagnostics to be emitted.
pub struct Resolution<'a> {
    model: &'a Model,
    /// The diagnostics to be emitted.
    pub diagnostics: Diagnostics,
}

impl<'a> Resolution<'a> {
    /// Create a resolution of paths to the items of the provided model.
    pub fn new(model: &'a Model) -> Self {
        Self {
            model,
            diagnostics: Diagnostics::default(),
        }
    }

    /// Resolve the paths of the provided entitlement space, imposed as the provided space. If any cannot be resolved,
    /// returns `None`.
    pub fn space(
        &mut self,
        imposed: ImposedSpace,
        space: &Spanned<EntitlementSpace>,
    ) -> Option<Spanned<Space>> {
        let scopes = self.scopes(imposed);
        let patterns = space
            .patterns
            .iter()
            .map(|pattern| self.pattern(&scopes, pattern))
            .collect::<Vec<_>>();

        Some(Spanned {
            inner: Space {
                patterns: patterns.into_iter().collect::<Option<_>>()?,
            },
            span: space.span,
        })
    }

    fn pattern(
        &mut self,
        scopes: &[Item],
        pattern: &Spanned<ast::Pattern>,
    ) -> Option<Spanned<Pattern>> {
        let resolved = pattern
            .paths
            .iter()
            .map(|path| self.path(scopes, path))
            .collect::<Vec<_>>();
        let mut entitlements = IndexMap::new();

        for (field, entitlement) in resolved.into_iter().collect::<Option<Vec<_>>>()? {
            match entitlements.entry(field) {
                Entry::Vacant(entry) => {
                    entry.insert(entitlement);
                }
                Entry::Occupied(first) => {
                    self.diagnostics.push(diagnostic::repeated_field(
                        &self.model[field],
                        entitlement.span,
                        first.get().span,
                    ));
                }
            }
        }

        Some(Spanned {
            inner: Pattern { entitlements },
            span: pattern.span,
        })
    }

    /// Resolve the provided path to the entitlement it denotes, and the field the entitlement implicates.
    fn path(
        &mut self,
        scopes: &[Item],
        path: &Spanned<DevicePath>,
    ) -> Option<(FieldId, Spanned<Entitlement>)> {
        let mut scopes = match path.rooted {
            true => vec![Item::Device],
            false => scopes.to_vec(),
        };
        let (last, preceding) = path.path.segments.split_last()?;

        for segment in preceding {
            let &[name] = self.names(segment)?.as_slice() else {
                self.diagnostics
                    .push(diagnostic::unsupported("sets of items", segment.span));
                return None;
            };

            scopes = vec![self.item(&scopes, name)?];
        }

        let states = self
            .names(last)?
            .into_iter()
            .map(|name| self.state(&scopes, name))
            .collect::<Vec<_>>();
        let (fields, states): (Vec<_>, Vec<_>) = states
            .into_iter()
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .unzip();

        Some((
            *fields.first()?,
            Spanned {
                inner: Entitlement::new(states)?,
                span: path.span,
            },
        ))
    }

    /// Find the state the provided name refers to within the innermost of the provided scopes with such an
    /// item.
    fn state(&mut self, scopes: &[Item], name: Spanned<Value>) -> Option<(FieldId, Spanned<Word>)> {
        match self.item(scopes, name)? {
            Item::State(field, inner) => Some((
                field,
                Spanned {
                    inner,
                    span: name.span,
                },
            )),
            item => {
                self.diagnostics
                    .push(diagnostic::unexpected_item(item.kind(), name));
                None
            }
        }
    }

    /// Find the item the provided name refers to within the innermost of the provided scopes with such an
    /// item.
    fn item(&mut self, scopes: &[Item], name: Spanned<Value>) -> Option<Item> {
        let item = scopes.iter().find_map(|&scope| match (scope, *name) {
            (Item::Field(field), Value::Literal(literal)) => Some(Item::State(field, *literal)),
            (_, Value::Ident(ident)) => self
                .children(scope)
                .into_iter()
                .find(|&(child, ..)| *child == *ident)
                .map(|(.., item)| item),
            _ => None,
        });

        if item.is_none() {
            let candidates = scopes
                .iter()
                .flat_map(|&scope| self.children(scope))
                .map(|(name, ..)| name);
            let (kind, context) = match scopes {
                &[scope] => self.expectation(scope),
                _ => ("item", String::new()),
            };

            let diagnostic = diagnostic::unresolved(kind, name, &context, candidates);

            self.diagnostics.push(diagnostic);
        }

        item
    }

    /// The items enclosing the item that imposes the provided space, from the innermost to the device. The first name
    /// of a path refers to an item the innermost of them contains.
    fn scopes(&self, imposed: ImposedSpace) -> Vec<Item> {
        let field_scopes = |field| {
            let register = self.model.parent(field);

            [
                Item::Register(register),
                Item::Peripheral(self.model.parent(register)),
                Item::Device,
            ]
        };

        match imposed {
            ImposedSpace::PeripheralOntological(..) => vec![Item::Device],
            ImposedSpace::FieldOntological(field)
            | ImposedSpace::Affordance(field)
            | ImposedSpace::HardwareAffordance(field) => field_scopes(field).to_vec(),
            ImposedSpace::Statewise(field, ..) => {
                let mut scopes = vec![Item::Field(field)];

                scopes.extend(field_scopes(field));

                scopes
            }
        }
    }

    /// The items the provided item contains, or the states it hosts, each paired with its name.
    fn children(&self, item: Item) -> Vec<(&'a str, Item)> {
        let model = self.model;

        match item {
            Item::Device => model
                .peripherals()
                .map(|id| (model[id].name.as_str(), Item::Peripheral(id)))
                .collect(),
            Item::Peripheral(peripheral) => model
                .registers(peripheral)
                .map(|id| (model[id].name.as_str(), Item::Register(id)))
                .collect(),
            Item::Register(register) => model
                .fields(register)
                .map(|id| (model[id].name.as_str(), Item::Field(id)))
                .collect(),
            Item::Field(field) => model[field]
                .schema
                .iter()
                .flat_map(|schema| model.variants(**schema))
                .map(|id| {
                    let variant = &model[id];

                    (
                        variant.name.as_str(),
                        Item::State(field, *variant.discriminant),
                    )
                })
                .collect(),
            Item::State(..) => Vec::new(),
        }
    }

    /// The kind of what a name within the provided item is expected to refer to, and where, such as "field" and " in
    /// register `foo`".
    fn expectation(&self, scope: Item) -> (&'static str, String) {
        let model = self.model;

        match scope {
            Item::Device => ("peripheral", " in device".to_string()),
            Item::Peripheral(id) => ("register", format!(" in peripheral `{}`", *model[id].name)),
            Item::Register(id) => ("field", format!(" in register `{}`", *model[id].name)),
            Item::Field(id) => ("variant", format!(" in field `{}`", *model[id].name)),
            Item::State(field, state) => (
                "item",
                format!(" in state `{}.{state}`", *model[field].name),
            ),
        }
    }

    /// The names the provided segment consists of. If the segment uses features yet to be implemented, returns `None`.
    fn names<'src>(&mut self, segment: &Spanned<Name<'src>>) -> Option<Vec<Spanned<Value<'src>>>> {
        let value = |inner| {
            vec![Spanned {
                inner,
                span: segment.span,
            }]
        };

        match segment.fragments.as_slice() {
            [fragment] => match &**fragment {
                &Fragment::Text(text) => Some(value(Value::Ident(text))),
                &Fragment::Literal(literal) => Some(value(Value::Literal(literal))),
                Fragment::Set(set) => nodes(&set.entries)
                    .map(|entry| match *entry {
                        &set::Entry::Value(inner) => Some(Spanned {
                            inner,
                            span: entry.span,
                        }),
                        set::Entry::Range(range) => {
                            self.diagnostics.push(diagnostic::unexpected_value(
                                Spanned {
                                    inner: range,
                                    span: entry.span,
                                },
                                "state",
                            ));
                            None
                        }
                    })
                    .collect(),
                Fragment::List(..) | Fragment::Insertion(..) => {
                    self.diagnostics
                        .push(diagnostic::unsupported("arrays", segment.span));
                    None
                }
            },
            _ => {
                self.diagnostics
                    .push(diagnostic::unsupported("arrays", segment.span));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use model::{Model, Word, field::FieldId};
    use source::Sources;

    use crate::{composition::compose_device, diagnostic::Diagnostics, elaboration::elaborate};

    /// In this source, each path denotes the state differently, demonstrating that a variant is resolved to its
    /// discriminant, and that a set denotes each of the states it contains.
    #[test]
    fn states() {
        let model = resolve(include_str!("../tests/resolution/states.mio"));

        assert_space(&model, "bar", &[&[("foo", &[2])]]);
        assert_space(&model, "baz", &[&[("foo", &[3])]]);
        assert_space(&model, "bang", &[&[("foo", &[2, 3])]]);
        assert_space(
            &model,
            "boom",
            &[&[("bar", &[0]), ("foo", &[3])], &[("bar", &[1])]],
        );
    }

    /// In this source, peripheral `foo`, register `foo`, and field `foo` share a name, demonstrating that the first
    /// name of a path refers to the innermost item with that name, unless the path is rooted at the device.
    #[test]
    fn scopes() {
        let model = resolve(include_str!("../tests/resolution/scopes.mio"));

        assert_space(&model, "bar", &[&[("foo", &[0])]]);
        assert_space(&model, "baz", &[&[("foo", &[1])]]);
        assert_space(&model, "bang", &[&[("baz", &[0])]]);
        assert_space(&model, "boom", &[&[("qux", &[1])]]);
    }

    #[test]
    fn unresolved() {
        assert_diagnostics(
            include_str!("../tests/resolution/unresolved.mio"),
            &[
                "cannot find item `fooo`",
                "cannot find variant `B` in field `foo`",
                "cannot find peripheral `bar` in device",
                "cannot find item `0` in state `foo.0`",
            ],
        );
    }

    #[test]
    fn unexpected() {
        assert_diagnostics(
            include_str!("../tests/resolution/unexpected.mio"),
            &[
                "expected state, found field `foo`",
                "expected state, found `0..=1`",
                "pattern implicates field `foo` more than once",
            ],
        );
    }

    #[test]
    fn unsupported_features() {
        assert_diagnostics(
            include_str!("../tests/resolution/unsupported_features.mio"),
            &[
                "sets of items are not supported yet",
                "arrays are not supported yet",
            ],
        );
    }

    /// Assert that the named field imposes an ontological entitlement space with the provided patterns, each
    /// entitlement given by the name of the implicated field and the entitled states.
    fn assert_space(model: &Model, name: &str, patterns: &[&[(&str, &[Word])]]) {
        let space = fields(model)
            .find(|&field| *model[field].name == name)
            .and_then(|field| model[field].ontological_entitlements.as_ref())
            .expect("expected the field to impose ontological entitlements");

        similar_asserts::assert_eq!(
            expected: patterns
                .iter()
                .map(|pattern| {
                    pattern
                        .iter()
                        .map(|&(field, states)| (field, states.to_vec()))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            found: space
                .patterns
                .iter()
                .map(|pattern| {
                    pattern
                        .entitlements
                        .iter()
                        .map(|(&field, entitlement)| {
                            (
                                model[field].name.as_str(),
                                entitlement.states().map(|state| *state).collect::<Vec<_>>(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>(),
            "expected the paths of the space imposed by field `{name}` to be resolved",
        );
    }

    /// Assert that resolving the entitlements of the provided source text emits diagnostics with the provided messages.
    fn assert_diagnostics(text: &str, messages: &[&str]) {
        let (.., diagnostics) = compose(text);

        similar_asserts::assert_eq!(
            expected: messages.to_vec(),
            found: diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>(),
            "expected the diagnostics emitted by resolving the entitlements of {text:?} to have these messages",
        );
    }

    /// The fields the provided model encloses.
    fn fields(model: &Model) -> impl Iterator<Item = FieldId> {
        model
            .peripherals()
            .flat_map(|peripheral| model.registers(peripheral))
            .flat_map(|register| model.fields(register))
    }

    /// Compose a model from the provided source text.
    fn resolve(text: &str) -> Model {
        let (model, diagnostics) = compose(text);

        similar_asserts::assert_eq!(
            expected: Diagnostics::default(),
            found: diagnostics,
            "expected no diagnostics to be emitted by resolving the entitlements of {text:?}",
        );

        model
    }

    /// Compose a model from the provided source text, producing the diagnostics emitted by resolving the entitlements.
    fn compose(text: &str) -> (Model, Diagnostics) {
        let sources = Sources::default();
        let (source, ..) = sources.add("foo.mio".into(), text.to_string());
        let (file, ..) = syntax::parse(text, source);
        let (device, ..) = elaborate(&file);

        compose_device(device.expect("expected the device to be elaborated"))
    }
}
