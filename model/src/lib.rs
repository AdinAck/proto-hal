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

mod validation;
mod word_size;

use std::{
    cell::LazyCell,
    ops::{Index, IndexMut},
};

use derive_more::Display;
use source::Spanned;
use typed_index_collections::TiVec;

use crate::{
    field::{Field, FieldId, FieldNode},
    peripheral::{Peripheral, PeripheralId, PeripheralNode},
    register::{Register, RegisterId, RegisterNode},
    schema::{Schema, SchemaId, SchemaNode},
    validation::Validation,
    variant::{AccessQualifier, Variant, VariantId, VariantNode},
};

/// The model of a device. Refer to the [crate-level docs](self) for details about the device model.
///
/// Model components can be added with the respective `add_*` methods, producing the associated handles, which are used
/// to query to model. Model components link to others with handles as well.
#[derive(Debug, Clone)]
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

    /// The [reset](field#resets) value of the provided register.
    pub fn reset(&self, register: RegisterId) -> Word {
        use field::access_modality::*;

        // only fields with modality `VolatileStore` require a validation context
        let validation = LazyCell::new(|| Validation::new(self));

        self.fields(register)
            .filter(|&field| match *self[field].access_modality {
                Store => true,
                VolatileStore => validation.is_volatile_upon_existence(field) != Some(true),
                Read | Write | ReadWrite => false,
            })
            .map(|field| &self[field])
            .filter_map(|field| {
                // note: in a model yet to be validated, a field may reside beyond the encompasing register word
                field.reset?.checked_shl(field.domain.lsb().into())
            })
            .fold(0, |reset, value| reset | value)
    }

    /// The parent of the provided node.
    pub fn parent<C: Child>(&self, child: C) -> C::Parent {
        child.parent(self)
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
        Model, Word,
        entitlement::{Entitlement, Pattern, Space},
        field::{Domain, Field, FieldId, access_modality},
        peripheral::Peripheral,
        register::{Register, RegisterId},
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
            name: spanned("foo".to_string()),
            address: spanned(0x4000_0000),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        });
        let bar = model.add_register(
            foo,
            Register {
                name: spanned("bar".to_string()),
                offset: spanned(0x4),
                access: Vec::new(),
                docs: Vec::new(),
                leaky: None,
                span: SPAN,
            },
        );

        let baz = model.add_schema(Schema {
            name: Some(spanned("baz".to_string())),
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
                name: spanned("qux".to_string()),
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

    #[test]
    fn reset() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(Peripheral {
            name: spanned("p".to_string()),
            address: spanned(0x4000_0000),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        });
        let r = model.add_register(
            p,
            Register {
                name: spanned("r".to_string()),
                offset: spanned(0x0),
                access: Vec::new(),
                docs: Vec::new(),
                leaky: None,
                span: SPAN,
            },
        );
        let foo = model.add_schema(Schema {
            name: None,
            docs: Vec::new(),
            span: SPAN,
        });
        model.add_variant(foo, variant("A", 0));
        model.add_variant(foo, variant("B", 2));

        for (name, (msb, lsb), modality, schema, reset) in [
            ("bar", (3, 0), Store, None, Some(0x5)),
            ("baz", (5, 4), Store, Some(foo), Some(0x2)),
            ("qux", (11, 8), Read, None, Some(0xf)),
            ("bang", (15, 12), Store, None, None),
            ("boom", (19, 16), VolatileStore, None, Some(0x3)),
        ] {
            model.add_field(
                r,
                Field {
                    name: spanned(name.to_string()),
                    domain: spanned(Domain::new(msb, lsb).unwrap()),
                    access_modality: spanned(modality),
                    schema: schema.map(spanned),
                    reset: reset.map(spanned),
                    ontological_entitlements: None,
                    affordance_entitlements: None,
                    hardware_affordance_entitlements: None,
                    statewise_entitlements: BTreeMap::new(),
                    docs: Vec::new(),
                    leaky: None,
                    span: SPAN,
                },
            );
        }

        similar_asserts::assert_eq!(
            expected: 0x25,
            found: model.reset(r),
            "expected the reset of `r` to be derived from the resets of the store fields `bar` and `baz` alone, as \
             hardware may always write to `boom`",
        );
    }

    /// In this model, with two entitlements, `foo` resets to `foo.A`, and `bar` and `baz` both define the reset `1`,
    /// demonstrating that the reset of a register omits the resets of fields that are volatile upon existence.
    ///
    /// ```text
    /// volatile bar --(1)--> foo.A
    /// volatile baz --(2)--> foo.B
    /// ```
    #[test]
    fn reset_of_volatile_fields() {
        use access_modality::VolatileStore;

        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

        for (name, state) in [("bar", a), ("baz", b)] {
            let field = Field {
                access_modality: spanned(VolatileStore),
                reset: Some(spanned(1)),
                hardware_affordance_entitlements: Some(requires([[(foo, &[state])]])),
                ..store_field(&model, r, name, 4, None)
            };

            model.add_field(r, field);
        }

        similar_asserts::assert_eq!(
            expected: 0x20,
            found: model.reset(r),
            "expected the reset of `r` to be derived from the reset of `baz`, and not that of `bar`, as the reset \
             state `foo.A` satisfies (1) but not (2)",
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

    pub(super) fn peripheral(name: &str, address: Word) -> Peripheral {
        Peripheral {
            name: spanned(name.to_string()),
            address: spanned(address),
            ontological_entitlements: None,
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    pub(super) fn register(name: &str, offset: Word) -> Register {
        Register {
            name: spanned(name.to_string()),
            offset: spanned(offset),
            access: Vec::new(),
            docs: Vec::new(),
            leaky: None,
            span: SPAN,
        }
    }

    pub(super) fn field(name: &str, (msb, lsb): (u8, u8), schema: Option<SchemaId>) -> Field {
        Field {
            name: spanned(name.to_string()),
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
            name: name.map(|name| spanned(name.to_string())),
            docs: Vec::new(),
            span: SPAN,
        }
    }

    pub(super) fn variant(name: &str, discriminant: Word) -> Variant {
        Variant {
            name: spanned(name.to_string()),
            discriminant: spanned(discriminant),
            inert: None,
            access: None,
            docs: Vec::new(),
            span: SPAN,
        }
    }
}
