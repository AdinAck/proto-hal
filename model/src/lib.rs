//! The MMIO device model.
//!
//! # Items
//!
//! An *item* is a [peripheral], [register], [field], [schema], or [variant] of the device. In the device model, each
//! item is a [node](Node), referred to by its handle.
//!
//! ## Leaky
//!
//! An [item](#items) is *leaky* when the model cannot encapsulate its hardware invariants or its description is
//! knowingly incomplete. Using a leaky item may introduce unsoundness, and any interface generated from the model will
//! reflect as such (require `unsafe`).
//!
//! # Word size
//!
//! A model's *word size*, in bytes, defines:
//! 1. the size of registers and addresses, and
//! 1. the alignment of addresses and [offsets](crate::register)
//!
//! *Note: Word sizes may be from 1 to 8 bytes.*
//!
//! # Address space
//!
//! The *address space* spans the addresses from `0` to `2^(8 × word size) - 1`, those a [word](#word-size) can
//! represent. Peripherals and registers must reside within it.
//!
//! # Domain
//!
//! A *domain* is the region a peripheral, register, or field occupies. A register's domain is the [word](#word-size)
//! at its address, and a field's domain is the bits it occupies within its register's domain. A peripheral's domain
//! spans from its base address to the end of its last register's domain.

#![deny(missing_docs)]

pub mod diagnostic;
pub mod entitlement;
pub mod field;
pub mod peripheral;
pub mod register;
pub mod schema;
pub mod variant;

mod identifier;
mod validation;
mod word_size;

use std::ops::{Index, IndexMut};

use derive_more::Display;
use serde::{Deserialize, Serialize};
use source::Spanned;
use typed_index_collections::TiVec;

pub use self::{
    identifier::{Identifier, InvalidIdentifier},
    validation::{DecodeError, ValidatedModel},
};
use crate::{
    field::{Domain, Field, FieldId, FieldNode},
    peripheral::{Peripheral, PeripheralId, PeripheralNode},
    register::{Access, Register, RegisterId, RegisterNode},
    schema::{Schema, SchemaId, SchemaNode},
    variant::{AccessQualifier, Variant, VariantId, VariantNode},
    word_size::WordSize,
};

/// The model of a device. Refer to the [crate-level docs](self) for details about the device model.
///
/// Model components can be added with the respective `add_*` methods, producing the associated handles, which are used
/// to query to model. Model components link to others with handles as well.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    word_size: Spanned<Word>,
    peripherals: TiVec<PeripheralId, PeripheralNode>,
    registers: TiVec<RegisterId, RegisterNode>,
    fields: TiVec<FieldId, FieldNode>,
    schemas: TiVec<SchemaId, SchemaNode>,
    variants: TiVec<VariantId, VariantNode>,
}

impl Model {
    /// Create the model of a device with the provided [word size](crate#word-size), in bytes.
    pub fn new(word_size: Spanned<Word>) -> Self {
        Self {
            word_size,
            peripherals: TiVec::new(),
            registers: TiVec::new(),
            fields: TiVec::new(),
            schemas: TiVec::new(),
            variants: TiVec::new(),
        }
    }

    /// The [word size](crate#word-size), in bytes.
    pub fn word_size(&self) -> &Spanned<Word> {
        &self.word_size
    }

    /// Add the provided peripheral to the model, producing its handle.
    pub fn add_peripheral(&mut self, peripheral: Peripheral) -> PeripheralId {
        self.peripherals
            .push_and_get_key(PeripheralNode::new(peripheral))
    }

    /// Add the provided register to the provided peripheral, producing its handle.
    pub fn add_register(&mut self, peripheral: PeripheralId, register: Register) -> RegisterId {
        let id = self
            .registers
            .push_and_get_key(RegisterNode::new(register, peripheral));

        self.peripherals[peripheral].add_register(id);

        id
    }

    /// Add the provided field to the provided register, producing its handle.
    pub fn add_field(&mut self, register: RegisterId, field: Field) -> FieldId {
        let id = self
            .fields
            .push_and_get_key(FieldNode::new(field, register));

        self.registers[register].add_field(id);

        id
    }

    /// Add the provided schema to the model, producing its handle.
    pub fn add_schema(&mut self, schema: Schema) -> SchemaId {
        self.schemas.push_and_get_key(SchemaNode::new(schema))
    }

    /// Add the provided variant to the provided schema, producing its handle.
    pub fn add_variant(&mut self, schema: SchemaId, variant: Variant) -> VariantId {
        let id = self
            .variants
            .push_and_get_key(VariantNode::new(variant, schema));

        self.schemas[schema].add_variant(id);

        id
    }

    /// An iterator visiting all peripherals in the order they were added.
    pub fn peripherals(&self) -> impl Iterator<Item = PeripheralId> {
        self.peripherals.keys()
    }

    /// An iterator visiting all child registers of the provided peripheral in the order they were added.
    pub fn registers(&self, peripheral: PeripheralId) -> impl Iterator<Item = RegisterId> {
        self.peripherals[peripheral].registers().iter().copied()
    }

    /// An iterator visiting the [accesses](register#access) specified for the provided register, those inherited
    /// from the enclosing peripheral first.
    pub fn accesses(&self, register: RegisterId) -> impl Iterator<Item = &Access> + Clone {
        self[self.parent(register)]
            .access
            .iter()
            .chain(&self[register].access)
    }

    /// An iterator visiting the [domains](self#domain) that may be [accessed](register#access) within the provided
    /// register, those permitted by the enclosing peripheral first.
    ///
    /// # Panics
    ///
    /// If the word size is not permitted, or an access of the register or the enclosing peripheral is invalid.
    pub fn access_domains(&self, register: RegisterId) -> impl Iterator<Item = Domain> {
        let word_size =
            WordSize::new(*self.word_size).expect("expected the word size to be permitted");
        let mut accesses = self.accesses(register).peekable();
        let whole = accesses.peek().is_none().then(|| word_size.domain());

        accesses
            .flat_map(move |access| access.domains(word_size))
            .chain(whole)
    }

    /// An iterator visiting all child fields of the provided register in the order they were added.
    pub fn fields(&self, register: RegisterId) -> impl Iterator<Item = FieldId> {
        self.registers[register].fields().iter().copied()
    }

    /// An iterator visiting all schemas in the order they were added.
    pub fn schemas(&self) -> impl Iterator<Item = SchemaId> {
        self.schemas.keys()
    }

    /// An iterator visiting all variants defined by the provided schema in the order they were added.
    pub fn variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.schemas[schema].variants().iter().copied()
    }

    /// An iterator visiting all [access-agnostic](variant#access-specificity) variants defined by the provided schema
    /// in the order they were added.
    pub fn agnostic_variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.variants(schema)
            .filter(move |&variant| self[variant].access.is_none())
    }

    /// An iterator visiting all [read](variant#access-specificity) variants defined by the provided schema in the order
    /// they were added.
    pub fn read_variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.variants(schema).filter(move |&variant| {
            self[variant]
                .access
                .is_some_and(|access| *access == AccessQualifier::Read)
        })
    }

    /// An iterator visiting all [write](variant#access-specificity) variants defined by the provided schema in the
    /// order they were added.
    pub fn write_variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.variants(schema).filter(move |&variant| {
            self[variant]
                .access
                .is_some_and(|access| *access == AccessQualifier::Write)
        })
    }

    /// An iterator visiting all [readable](variant#access-specificity) variants defined by the provided schema in the
    /// order they were added.
    pub fn readable_variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.variants(schema).filter(move |&variant| {
            self[variant]
                .access
                .is_none_or(|access| *access == AccessQualifier::Read)
        })
    }

    /// An iterator visiting all [writable](variant#access-specificity) variants defined by the provided schema in the
    /// order they were added.
    pub fn writable_variants(&self, schema: SchemaId) -> impl Iterator<Item = VariantId> {
        self.variants(schema).filter(move |&variant| {
            self[variant]
                .access
                .is_none_or(|access| *access == AccessQualifier::Write)
        })
    }

    /// The parent of the provided node.
    pub fn parent<C: Child>(&self, child: C) -> C::Parent {
        child.parent(self)
    }

    /// The peripheral enclosing the provided field.
    pub fn enclosing_peripheral(&self, field: FieldId) -> PeripheralId {
        self.parent(self.parent(field))
    }
}

impl AsRef<Self> for Model {
    fn as_ref(&self) -> &Self {
        self
    }
}

/// A kind of node in the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display)]
#[display(rename_all = "lowercase")]
pub enum Node {
    /// A [peripheral].
    Peripheral,
    /// A [register].
    Register,
    /// A [field].
    Field,
    /// A [schema].
    Schema,
    /// A [variant].
    Variant,
}

/// A handle to a node contained by a parent node. (*See [`Model::parent`]*)
pub trait Child: Copy {
    /// The handle to the parent node.
    type Parent;

    /// The parent of the node within the provided model.
    fn parent(self, model: &Model) -> Self::Parent;
}

/// An integer representing values in the device model, such as addresses, offsets, reset values, and discriminants.
pub type Word = u64;

/// An integer twice the size of a [`Word`], representing values that may not fit in one, such as intermediate results
/// of arithmetic on words, or an address outside the permitted [address space](crate#address-space) during
/// [validation](Model::validate).
pub type WideWord = u128;

/// The [leaky](crate#leaky) qualifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Leaky;

/// Implement model indexing for each node kind.
macro_rules! index {
    ($($id:ty => $nodes:ident.$node:ident: $ty:ty),* $(,)?) => {$(
        impl Index<$id> for Model {
            type Output = $ty;

            fn index(&self, id: $id) -> &$ty {
                &self.$nodes[id].$node
            }
        }

        impl IndexMut<$id> for Model {
            fn index_mut(&mut self, id: $id) -> &mut $ty {
                &mut self.$nodes[id].$node
            }
        }
    )*};
}

index! {
    PeripheralId => peripherals.peripheral: Peripheral,
    RegisterId => registers.register: Register,
    FieldId => fields.field: Field,
    SchemaId => schemas.schema: Schema,
    VariantId => variants.variant: Variant,
}

/// Implement [`Child`] for each node kind contained by a parent.
macro_rules! child {
    ($($id:ty => $nodes:ident.$parent:ident: $ty:ty),* $(,)?) => {$(
        impl Child for $id {
            type Parent = $ty;

            fn parent(self, model: &Model) -> $ty {
                model.$nodes[self].$parent()
            }
        }
    )*};
}

child! {
    RegisterId => registers.peripheral: PeripheralId,
    FieldId => fields.register: RegisterId,
    VariantId => variants.schema: SchemaId,
}

#[cfg(test)]
mod tests {
    use std::{array, collections::BTreeMap};

    use source::{Span, Spanned};

    use crate::{
        Identifier, Model, Word,
        entitlement::{Entitlement, Pattern, Space},
        field::{Domain, Field, FieldId, access_modality},
        peripheral::Peripheral,
        register::{Access, Register, RegisterId},
        schema::{Schema, SchemaId},
        variant::{AccessQualifier, Variant, VariantId},
    };

    pub(super) const SPAN: Span = Span {
        source: 0,
        start: 0,
        end: 0,
    };

    #[test]
    fn structure() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(Peripheral {
            name: identifier("foo"),
            address: spanned(0x4000_0000),
            access: Vec::new(),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        });
        let bar = model.add_register(
            foo,
            Register {
                name: identifier("bar"),
                offset: spanned(0x4),
                access: Vec::new(),
                docs: Vec::new(),
                leaky: None,
                span: SPAN,
            },
        );

        let baz = model.add_schema(Schema {
            name: Some(identifier("baz")),
            docs: Vec::new(),
            span: SPAN,
        });
        let read = Spanned {
            inner: AccessQualifier::Read,
            span: Span {
                start: 1,
                end: 5,
                ..SPAN
            },
        };

        let a = model.add_variant(baz, variant("A", 0));
        let b = model.add_variant(
            baz,
            Variant {
                access: Some(read),
                ..variant("B", 1)
            },
        );
        let c = model.add_variant(
            baz,
            Variant {
                access: Some(spanned(AccessQualifier::Write)),
                ..variant("C", 2)
            },
        );
        let d = model.add_variant(baz, variant("D", 3));

        let qux = model.add_field(
            bar,
            Field {
                name: identifier("qux"),
                domain: spanned(Domain::new(1, 0).unwrap()),
                access_modality: spanned(access_modality::ReadWrite),
                schema: Some(spanned(baz)),
                reset: None,
                ontological_entitlements: None,
                affordance_entitlements: None,
                hardware_affordance_entitlements: None,
                statewise_entitlements: BTreeMap::new(),
                docs: Vec::new(),
                leaky: None,
                span: SPAN,
            },
        );

        similar_asserts::assert_eq!(
            expected: (vec![foo], vec![bar], vec![qux]),
            found: (
                model.peripherals().collect::<Vec<_>>(),
                model.registers(foo).collect::<Vec<_>>(),
                model.fields(bar).collect::<Vec<_>>(),
            ),
            "expected the model to visit the peripheral, register, and field added to it",
        );
        similar_asserts::assert_eq!(
            expected: (vec![a, d], vec![b], vec![c]),
            found: (
                model.agnostic_variants(baz).collect::<Vec<_>>(),
                model.read_variants(baz).collect::<Vec<_>>(),
                model.write_variants(baz).collect::<Vec<_>>(),
            ),
            "expected the model to keep the access-agnostic, read, and write variants added to `baz` apart",
        );
        similar_asserts::assert_eq!(
            expected: (vec![a, b, c, d], vec![a, b, d], vec![a, c, d]),
            found: (
                model.variants(baz).collect::<Vec<_>>(),
                model.readable_variants(baz).collect::<Vec<_>>(),
                model.writable_variants(baz).collect::<Vec<_>>(),
            ),
            "expected the model to visit all, the readable, and the writable variants defined by `baz` in the order \
             they were added",
        );
        similar_asserts::assert_eq!(
            expected: (Some(read), None),
            found: (model[b].access, model[a].access),
            "expected the model to keep the access qualifier of `b`, with the qualifier span, and none for `a`",
        );
        similar_asserts::assert_eq!(
            expected: (foo, bar, baz),
            found: (
                model.parent(bar),
                model.parent(qux),
                model.parent(b),
            ),
            "expected the model to produce the parents of `bar`, `qux`, and `b`",
        );
        similar_asserts::assert_eq!(
            expected: Some("baz"),
            found: model[*model[qux].schema.unwrap()]
                .name
                .as_ref()
                .map(|name| name.as_str()),
            "expected the schema of field `qux` to resolve to `baz`",
        );

        let ontological = spanned(Space {
            patterns: vec![spanned(Pattern {
                entitlements: [(qux, spanned(Entitlement::new([spanned(0x0)]).unwrap()))].into(),
            })],
        });
        model[foo].ontological_entitlements = Some(ontological.clone());

        similar_asserts::assert_eq!(
            expected: Some(ontological),
            found: model[foo].ontological_entitlements.clone(),
            "expected indexing the model by `foo` to produce the ontological entitlement space assigned to peripheral \
            `foo`",
        );
    }

    #[test]
    fn access_domains() {
        for (peripheral_accesses, register_accesses, expected) in [
            ([].as_slice(), [].as_slice(), [(31, 0)].as_slice()),
            (&[], &[(2, None)], &[(15, 0), (31, 16)]),
            (&[(4, None)], &[], &[(31, 0)]),
            (&[(4, None)], &[(1, Some(2))], &[(31, 0), (23, 16)]),
        ] {
            let mut model = Model::new(spanned(4));
            let foo = model.add_peripheral(Peripheral {
                access: accesses(peripheral_accesses),
                ..peripheral("foo", 0x0)
            });
            let bar = model.add_register(
                foo,
                Register {
                    access: accesses(register_accesses),
                    ..register("bar", 0x0)
                },
            );

            similar_asserts::assert_eq!(
                expected: expected
                    .iter()
                    .filter_map(|&(msb, lsb)| Domain::new(msb, lsb))
                    .collect::<Vec<_>>(),
                found: model.access_domains(bar).collect::<Vec<_>>(),
                "expected `bar` to add widths and positions {register_accesses:?} to those it inherits, \
                 {peripheral_accesses:?}, or to be accessed as a word if there are none",
            );
        }
    }

    #[test]
    fn domain() {
        similar_asserts::assert_eq!(
            expected: [Some(16), Some(1), Some(256)],
            found: [Domain::new(15, 0), Domain::new(3, 3), Domain::new(255, 0)]
                .map(|domain| domain.map(Domain::width)),
            "expected `Domain::width` to count the bits of `15:0`, `3:3`, and `255:0`",
        );
        similar_asserts::assert_eq!(
            expected: [Some(0xffff), Some(0x1), Some(Word::MAX), Some(Word::MAX)],
            found: [Domain::new(15, 0), Domain::new(3, 3), Domain::new(63, 0), Domain::new(255, 0)]
                .map(|domain| domain.map(Domain::max_value)),
            "expected `Domain::max_value` to produce the greatest value representable by `15:0`, `3:3`, `63:0`, and \
             `255:0`",
        );
        similar_asserts::assert_eq!(
            expected: None,
            found: Domain::new(0, 15),
            "expected `Domain::new` to reject a least significant bit above the most significant bit",
        );
    }

    #[test]
    fn entitlement() {
        let [first, second, third] = [0, 1, 2].map(|start| Span {
            start,
            end: start + 1,
            ..SPAN
        });
        let state = |inner, span| Spanned { inner, span };

        similar_asserts::assert_eq!(
            expected: Some(vec![state(0x1, first), state(0x0, second)]),
            found: Entitlement::new([state(0x1, first), state(0x0, second), state(0x1, third)])
                .map(|entitlement| entitlement.states().collect::<Vec<_>>()),
            "expected the entitlement created from `0x1`, `0x0`, and `0x1` to entitle `0x1` and `0x0` in the order \
             first provided, each spanning the first occurrence of the state",
        );
        similar_asserts::assert_eq!(
            expected: None,
            found: Entitlement::new([]),
            "expected `Entitlement::new` to produce `None` when no states are provided",
        );
    }

    /// Add an enumerated [store field](store_field) with the provided name to the provided register, defining an
    /// inherent variant for each of the provided names with ascending discriminants, producing the field and the
    /// variants.
    pub(super) fn enumerated_field<const N: usize>(
        model: &mut Model,
        register: RegisterId,
        name: &str,
        variants: [&str; N],
    ) -> (FieldId, [VariantId; N]) {
        let schema = model.add_schema(schema(None));
        let mut added = variants
            .into_iter()
            .zip(0..)
            .map(|(name, discriminant)| model.add_variant(schema, variant(name, discriminant)));
        let variants = array::from_fn(|_| {
            added
                .next()
                .expect("expected a variant to be added for each name")
        });

        // the bits needed to distinguish the variants
        let width = N.next_power_of_two().ilog2().max(1);

        (
            model.add_field(
                register,
                store_field(model, register, name, width, Some(schema)),
            ),
            variants,
        )
    }

    /// Create a store field with the provided name, width, and schema, occupying the bits of the provided register
    /// following the fields added before, with reset `0`.
    pub(super) fn store_field(
        model: &Model,
        register: RegisterId,
        name: &str,
        width: u32,
        schema: Option<SchemaId>,
    ) -> Field {
        let lsb = model
            .fields(register)
            .map(|field| model[field].domain.msb() + 1)
            .max()
            .unwrap_or(0);
        let msb = lsb
            + u8::try_from(width - 1).expect("expected the width of a test field to fit in a byte");

        Field {
            access_modality: spanned(access_modality::Store),
            reset: Some(spanned(0)),
            ..field(name, (msb, lsb), schema)
        }
    }

    /// Create an entitlement space of a pattern for each of the provided sequences of fields and the states the pattern
    /// entitles them to.
    pub(super) fn requires<const P: usize, const N: usize>(
        patterns: [[(FieldId, &[Word]); N]; P],
    ) -> Spanned<Space> {
        spanned(Space {
            patterns: patterns
                .iter()
                .map(|entitlements| spanned(pattern(entitlements)))
                .collect(),
        })
    }

    /// Create a pattern implicating each provided field and entitling the states paired with the field.
    pub(super) fn pattern(entitlements: &[(FieldId, &[Word])]) -> Pattern {
        Pattern {
            entitlements: entitlements
                .iter()
                .map(|&(field, states)| {
                    let entitlement = Entitlement::new(states.iter().copied().map(spanned));

                    (field, spanned(entitlement.unwrap()))
                })
                .collect(),
        }
    }

    pub(super) fn spanned<T>(inner: T) -> Spanned<T> {
        Spanned { inner, span: SPAN }
    }

    pub(super) fn identifier(name: &str) -> Spanned<Identifier> {
        spanned(name.parse().expect("expected the name to be an identifier"))
    }

    pub(super) fn peripheral(name: &str, address: Word) -> Peripheral {
        Peripheral {
            name: identifier(name),
            address: spanned(address),
            access: Vec::new(),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    pub(super) fn register(name: &str, offset: Word) -> Register {
        Register {
            name: identifier(name),
            offset: spanned(offset),
            access: Vec::new(),
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    /// Accesses of the provided widths and positions.
    pub(super) fn accesses(accesses: &[(Word, Option<Word>)]) -> Vec<Access> {
        accesses
            .iter()
            .map(|&(width, position)| Access {
                width: spanned(width),
                position: position.map(spanned),
            })
            .collect()
    }

    pub(super) fn field(name: &str, (msb, lsb): (u8, u8), schema: Option<SchemaId>) -> Field {
        Field {
            name: identifier(name),
            domain: spanned(Domain::new(msb, lsb).unwrap()),
            access_modality: spanned(access_modality::ReadWrite),
            schema: schema.map(spanned),
            reset: None,
            ontological_entitlements: None,
            affordance_entitlements: None,
            hardware_affordance_entitlements: None,
            statewise_entitlements: BTreeMap::new(),
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    pub(super) fn schema(name: Option<&str>) -> Schema {
        Schema {
            name: name.map(identifier),
            docs: Vec::new(),
            span: SPAN,
        }
    }

    pub(super) fn variant(name: &str, discriminant: Word) -> Variant {
        Variant {
            name: identifier(name),
            discriminant: spanned(discriminant),
            inert: None,
            access: None,
            docs: Vec::new(),
            span: SPAN,
        }
    }
}
