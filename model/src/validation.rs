//! The model components related to validating a [model](crate).

mod overlap;

use std::{
    collections::{BTreeMap, HashMap, HashSet, hash_map::Entry},
    ops::Range,
};

use ::diagnostic::Diagnostic;
use derive_more::Deref;
use source::Spanned;

use crate::{
    Model, Node, WideWord, Word,
    diagnostic::{self, Inexposable, format_bits, format_bytes},
    entitlement::{Entitlement, Space, algebra::NormalSpace, graph::EntitlementGraph, search},
    field::{Field, FieldId, access_modality},
    peripheral::PeripheralId,
    register::RegisterId,
    schema::{AccessSpace, SchemaId},
    variant::{AccessQualifier, VariantId},
    word_size::WordSize,
};

impl Model {
    /// Validate the model, producing the diagnostics to be emitted.
    pub fn validate(&self) -> Vec<Diagnostic> {
        Validation::new(self).diagnostics()
    }
}

/// The context of validating a [model](Model). Each validation session generates various derived maps shared by the
/// validation functions which comprise a comprehensive validation suite.
#[derive(Deref)]
pub(crate) struct Validation<'cx> {
    #[deref]
    model: &'cx Model,
    /// A map from each schema and discriminant to the [access-agnostic](crate::variant#access-specificity) variant
    /// the discriminant identifies within the schema.
    identified_variants: HashMap<(SchemaId, Word), VariantId>,
    /// The [entitlement graph](crate::entitlement::graph) of the model.
    pub(crate) entitlement_graph: EntitlementGraph<'cx>,
    /// The map corresponding each resolvable field to its [exhaustive space](search#exhaustive-spaces), if applicable.
    pub(crate) exhaustive_spaces: BTreeMap<FieldId, NormalSpace>,
}

impl<'cx> Validation<'cx> {
    /// Create the context for performing validation of the provided model.
    pub(crate) fn new(model: &'cx Model) -> Self {
        // note: a schema may define overlapping access-agnostic variants, which validation reports, in which case the
        //       discriminant identifies the variant *last* added to the map
        let identified_variants = model
            .schemas()
            .flat_map(|schema| {
                model
                    .agnostic_variants(schema)
                    .map(move |variant| ((schema, *model[variant].discriminant), variant))
            })
            .collect();

        let entitlement_graph = EntitlementGraph::new(model);
        let exhaustive_spaces = search::exhaustive_spaces(model, &entitlement_graph);

        Self {
            model,
            identified_variants,
            entitlement_graph,
            exhaustive_spaces,
        }
    }

    /// Validate the model, producing the diagnostics to be emitted.
    fn diagnostics(&self) -> Vec<Diagnostic> {
        // structure-level diagnostics
        let structure = self
            .duplicate_names()
            .chain(self.empty_schemas())
            .chain(self.unused_schemas())
            .chain(self.variant_overlaps())
            .chain(self.inert_read_variants())
            .chain(self.schema())
            .chain(self.resets())
            .chain(self.entitlements());

        match WordSize::new(*self.word_size) {
            Some(word) => structure.chain(self.placement(word)).collect(),
            None => structure
                .chain([diagnostic::invalid_word_size(&self.word_size)])
                .collect(),
        }
    }

    /// Validate the [schemas](crate::schema) exposed by [fields](crate::field).
    fn schema(&self) -> impl Iterator<Item = Diagnostic> {
        self.out_of_range_discriminants()
            .chain(self.incompatible_fields())
            .chain(self.missing_readable_variants())
            .chain(self.missing_writable_variants())
    }

    /// Validate the [resets](crate::field#resets) defined by [fields](crate::field).
    fn resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.out_of_range_resets()
            .chain(self.ignored_resets())
            .chain(self.uninhabitable_resets())
            .chain(self.missing_resets())
    }

    // TODO: warn of states a consistent valuation can assign, but no sequence of writes from the resets can reach, as
    //       an affordance entitlement space blocks each write leading to the state
    /// Validate the [entitlements](crate::entitlement) imposed by peripherals, fields, and variants.
    fn entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.uninhabitable_entitlements()
            .chain(self.out_of_range_entitlements())
            .chain(self.unresolvable_entitlements())
            .chain(self.unpermitted_entitlement_spaces())
            .chain(self.foreign_statewise_variants())
    }

    /// Validate the placement of [memory-mapped items](crate#items) according to the provided valid
    /// [word size](crate#word-size).
    fn placement(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        self.unaligned_addresses(word_size)
            .chain(self.out_of_range_addresses(word_size))
            .chain(self.overlaps(word_size))
            .chain(self.exceeded_domains(word_size))
            .chain(self.invalid_access_widths(word_size))
    }

    /// Validate that sibling names are *unique*.
    fn duplicate_names(&self) -> impl Iterator<Item = Diagnostic> {
        let peripherals = duplicates(
            Node::Peripheral,
            self.peripherals().map(|peripheral| &self[peripheral].name),
        );

        let registers = self.peripherals().flat_map(|peripheral| {
            duplicates(
                Node::Register,
                self.registers(peripheral)
                    .map(|register| &self[register].name),
            )
        });

        let fields = self.iter_registers().flat_map(|register| {
            duplicates(
                Node::Field,
                self.fields(register).map(|field| &self[field].name),
            )
        });

        let variants = self.schemas().flat_map(|schema| {
            duplicates(
                Node::Variant,
                self.variants(schema).map(|variant| &self[variant].name),
            )
        });

        peripherals.chain(registers).chain(fields).chain(variants)
    }

    /// Validate that schemas are *non-empty* (define at least one variant).
    fn empty_schemas(&self) -> impl Iterator<Item = Diagnostic> {
        self.schemas()
            .filter(|&schema| self.variants(schema).next().is_none())
            .map(|schema| diagnostic::empty_schema(&self[schema], self.defining_field(schema)))
    }

    /// Validate that schemas are *used* by at least one field.
    fn unused_schemas(&self) -> impl Iterator<Item = Diagnostic> {
        let used = self
            .fields
            .iter()
            .filter_map(|node| node.field.schema.map(|schema| *schema))
            .collect::<HashSet<_>>();

        self.schemas()
            .filter(move |schema| !used.contains(schema))
            .map(|schema| diagnostic::unused_schema(&self[schema]))
    }

    /// Validate that schemas are *consistent* (define no overlapping variants).
    fn variant_overlaps(&self) -> impl Iterator<Item = Diagnostic> {
        self.schemas().flat_map(move |schema| {
            let mut write = self
                .discriminant_overlaps(self.writable_variants(schema))
                .collect::<Vec<_>>();

            // note: the same variants overlapping in both access spaces are access-agnostic, so one diagnostic without
            //       an access space describes both overlaps
            let read = self
                .discriminant_overlaps(self.readable_variants(schema))
                .map(
                    |region| match write.iter().position(|other| *other == region) {
                        Some(index) => (None, write.remove(index)),
                        None => (Some(AccessSpace::Read), region),
                    },
                )
                .collect::<Vec<_>>();

            read.into_iter()
                .chain(
                    write
                        .into_iter()
                        .map(|region| (Some(AccessSpace::Write), region)),
                )
                .map(move |(space, region)| {
                    diagnostic::variant_overlap(
                        region.occupants.iter().map(|&variant| &self[variant]),
                        space,
                    )
                })
        })
    }

    /// Validate that read variants are not [inert](crate::variant#inert).
    fn inert_read_variants(&self) -> impl Iterator<Item = Diagnostic> {
        self.schemas()
            .flat_map(|schema| self.read_variants(schema))
            .map(|variant| &self[variant])
            .filter(|variant| variant.inert.is_some())
            .map(diagnostic::inert_read_variant)
    }

    /// Validate that the variants exposed by a field are assigned discriminants the field [domain](crate#domain) can
    /// represent.
    fn out_of_range_discriminants(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_enumerated_fields()
            .flat_map(move |(field, schema)| {
                self.variants(schema)
                    .map(|variant| &self[variant])
                    .filter(|variant| *variant.discriminant > field.domain.max_value())
                    .map(|variant| diagnostic::discriminant_out_of_range(variant, field))
            })
    }

    /// Validate that fields are [*compatible*](crate::field#compatibility) with the schemas defining their variants.
    fn incompatible_fields(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_enumerated_fields()
            .flat_map(move |(field, schema)| {
                let inexposable = self
                    .variants(schema)
                    .filter_map(|variant| {
                        let qualifier = self.offending_qualifier(variant, field)?;

                        Some(diagnostic::inexposable_variant(
                            &self[variant],
                            field,
                            qualifier,
                        ))
                    })
                    .collect::<Vec<_>>();

                // note: a field mustn't cause errors within an assumed schema, so the variants the field cannot expose
                //       become children of one error on the field
                match self[schema].name {
                    Some(..) if !inexposable.is_empty() => {
                        vec![diagnostic::incompatible_field(
                            field,
                            &self[schema],
                            inexposable,
                        )]
                    }
                    _ => inexposable,
                }
            })
    }

    /// Validate that fields [supporting](crate::field#compatibility) read access expose
    /// [readable](crate::schema#access-specificity) variants.
    fn missing_readable_variants(&self) -> impl Iterator<Item = Diagnostic> {
        use access_modality::*;

        self.iter_enumerated_fields()
            .filter(|(field, ..)| *field.access_modality != Write)
            .filter(move |&(.., schema)| self.readable_variants(schema).next().is_none())
            .map(move |(field, schema)| diagnostic::no_readable_variants(field, &self[schema]))
    }

    /// Validate that fields [supporting](crate::field#compatibility) write access expose
    /// [writable](crate::schema#access-specificity) variants.
    fn missing_writable_variants(&self) -> impl Iterator<Item = Diagnostic> {
        use access_modality::*;

        self.iter_enumerated_fields()
            .filter(|(field, ..)| *field.access_modality != Read)
            .filter(move |&(.., schema)| self.writable_variants(schema).next().is_none())
            .map(move |(field, schema)| diagnostic::no_writable_variants(field, &self[schema]))
    }

    /// Validate that the resets of [numeric](crate::field#numericity) [store fields](crate::field#resets) are
    /// representable by the [domain](crate#domain) of the defining field.
    fn out_of_range_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_reset_values()
            .filter(|(field, value)| field.schema.is_none() && **value > field.domain.max_value())
            .map(|(field, value)| diagnostic::reset_out_of_range(value, field))
    }

    /// Validate that resets are defined by [store fields](crate::field#resets) alone.
    fn ignored_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_fields()
            .filter(|field| field.reset.is_some() && !field.access_modality.is_store())
            .map(diagnostic::ignored_reset)
    }

    /// Validate that the resets of [enumerated](crate::field#numericity) [store fields](crate::field#resets) identify a
    /// variant exposed by the defining field.
    fn uninhabitable_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_reset_values()
            .filter(move |(field, value)| {
                field.schema.is_some_and(|schema| {
                    !self.identified_variants.contains_key(&(*schema, **value))
                })
            })
            .map(|(field, value)| diagnostic::uninhabitable_reset(value, field))
    }

    // TODO: fields with modality `volatile store` whose hardware write entitlement space is tautological or
    //       satisfied on reset cannot define a reset
    /// Validate that [store fields](crate::field#resets) define a reset.
    fn missing_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_fields()
            .filter(|field| field.access_modality.is_store() && field.reset.is_none())
            .map(diagnostic::missing_reset)
    }

    /// Validate that the entitlement values of [enumerated](crate::field#numericity) fields identify a variant exposed
    /// by the implicated field.
    fn uninhabitable_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitled_states()
            .filter(move |(field, value)| {
                field.schema.is_some_and(|schema| {
                    !self.identified_variants.contains_key(&(*schema, **value))
                })
            })
            .map(|(field, value)| diagnostic::uninhabitable_entitlement(value, field))
    }

    /// Validate that the entitlement values of [numeric](crate::field#numericity) fields are representable by the
    /// [domain](crate#domain) of the implicated field.
    fn out_of_range_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitled_states()
            .filter(|(field, value)| field.schema.is_none() && **value > field.domain.max_value())
            .map(|(field, value)| diagnostic::entitlement_out_of_range(value, field))
    }

    /// Validate that entitlements implicate [resolvable](crate::field#resolvability) fields, as only resolvable fields
    /// may inhabit states.
    fn unresolvable_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitlements()
            .filter(|(field, ..)| !is_resolvable(field))
            .map(|(field, entitlement)| diagnostic::unresolvable_entitlement(entitlement, field))
    }

    /// Validate that fields impose [affordance](crate::entitlement#affordance) entitlements only when the field
    /// [supports](crate::field#compatibility) write access, and [hardware
    /// affordance](crate::entitlement#hardware-affordance) entitlements only with modality `volatile store`.
    fn unpermitted_entitlement_spaces(&self) -> impl Iterator<Item = Diagnostic> {
        use access_modality::*;

        let affordance = self
            .iter_fields()
            .filter(|field| {
                field.affordance_entitlements.is_some() && *field.access_modality == Read
            })
            .map(diagnostic::unpermitted_affordance);

        let hardware_affordance = self
            .iter_fields()
            .filter(|field| {
                field.hardware_affordance_entitlements.is_some()
                    && *field.access_modality != VolatileStore
            })
            .map(diagnostic::unpermitted_hardware_affordance);

        affordance.chain(hardware_affordance)
    }

    /// Validate that the variants imposing [statewise](crate::entitlement#statewise) entitlements within a field are
    /// exposed by the field, and so not *foreign* to the field.
    fn foreign_statewise_variants(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_fields().flat_map(move |field| {
            field
                .statewise_entitlements
                .iter()
                .filter(move |&(&variant, ..)| self.is_foreign(variant, field))
                .map(move |(&variant, space)| {
                    diagnostic::foreign_statewise_variant(&self[variant], space, field)
                })
        })
    }

    /// Validate that peripheral addresses and register offsets are [word](crate#word-size) aligned.
    fn unaligned_addresses(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        let peripherals = self
            .peripherals()
            .map(|peripheral| (Node::Peripheral, &self[peripheral].address));

        let registers = self
            .iter_registers()
            .map(|register| (Node::Register, &self[register].offset));

        peripherals
            .chain(registers)
            .filter(move |(.., address)| !address.is_multiple_of(word_size.bytes().into()))
            .map(move |(node, address)| diagnostic::address_unaligned(node, address, word_size))
    }

    /// Validate that peripheral and register addresses reside within the permitted
    /// [address space](crate#address-space).
    ///
    /// *Note: Diagnostics will not be emitted for registers within offending peripherals.*
    fn out_of_range_addresses(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        let last = word_size.last_address();

        let peripherals = self.peripherals().map(|peripheral| {
            let address = &self[peripheral].address;

            let address = Spanned {
                inner: WideWord::from(**address),
                span: address.span,
            };

            (Node::Peripheral, address)
        });

        let registers = self
            .peripherals()
            .filter(move |&peripheral| *self[peripheral].address <= last)
            .flat_map(move |peripheral| {
                self.registers(peripheral).map(move |register| {
                    let offset = &self[register].offset;

                    let address = Spanned {
                        inner: self.register_address(register),
                        span: offset.span,
                    };

                    (Node::Register, address)
                })
            });

        peripherals
            .chain(registers)
            .filter(move |(.., address)| **address > WideWord::from(last))
            .map(move |(node, address)| diagnostic::address_out_of_range(node, address, word_size))
    }

    /// Validate that siblings are *disjoint* (occupy no common region).
    fn overlaps(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        let peripherals = self.peripherals().map(move |peripheral| overlap::Sibling {
            handle: peripheral,
            range: self.domain(peripheral, word_size),
        });

        let peripheral_overlaps = overlap::shared_regions(peripherals).map(move |region| {
            let range = &region.range;

            // the registers occupying the region, of each peripheral occupying it
            let occupants = region.occupants.iter().map(|&peripheral| {
                let registers = self.registers(peripheral).filter(move |&register| {
                    // invariant: a register address is at most `2 * Word::MAX`, so adding the word size fits in a
                    //            wide word
                    let start = self.register_address(register);

                    start < range.end && range.start < start + WideWord::from(word_size.bytes())
                });

                (&self[peripheral], registers.map(|register| &self[register]))
            });

            diagnostic::peripheral_overlap(occupants, format_bytes(range, word_size))
        });

        let register_overlaps = self.peripherals().flat_map(move |peripheral| {
            let registers = self.registers(peripheral).map(move |register| {
                // invariant: an offset is at most `Word::MAX`, so adding the word size fits in a wide word
                let start = WideWord::from(*self[register].offset);

                overlap::Sibling {
                    handle: register,
                    range: start..start + WideWord::from(word_size.bytes()),
                }
            });

            overlap::shared_regions(registers).map(move |region| {
                diagnostic::register_overlap(
                    region.occupants.iter().map(|&register| &self[register]),
                    format_bytes(&region.range, word_size),
                )
            })
        });

        // TODO: fields that are superpositioned, as their ontological entitlement spaces contradict, are exempt
        let field_overlaps = self.iter_registers().flat_map(move |register| {
            let fields = self.fields(register).map(|field| {
                let domain = *self[field].domain;

                // invariant: bit indices are at most `u8::MAX`, so the exclusive end fits in a wide word
                overlap::Sibling {
                    handle: field,
                    range: WideWord::from(domain.lsb())..WideWord::from(domain.msb()) + 1,
                }
            });

            overlap::shared_regions(fields).map(move |region| {
                diagnostic::field_overlap(
                    region.occupants.iter().map(|&field| &self[field]),
                    format_bits(&region.range),
                )
            })
        });

        peripheral_overlaps
            .chain(register_overlaps)
            .chain(field_overlaps)
    }

    /// Validate that field domains reside within their parent register's [domain](crate#domain).
    fn exceeded_domains(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
            .map(|field| &self[field])
            .filter(move |field| !word_size.domain().contains(*field.domain))
            .map(move |field| diagnostic::exceeds_domain(field, word_size.domain()))
    }

    /// Validate that register access widths divide the [word size](crate#word-size).
    fn invalid_access_widths(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic> {
        self.iter_registers()
            .flat_map(|register| &self[register].access)
            .filter(move |width| !Word::from(word_size.bytes()).is_multiple_of(***width))
            .map(move |width| diagnostic::invalid_access_width(width, word_size))
    }

    /// The address of the provided register.
    fn register_address(&self, register: RegisterId) -> WideWord {
        // invariant: an address and an offset are each at most `Word::MAX`, so their sum fits in a wide word
        WideWord::from(*self[self.parent(register)].address)
            + WideWord::from(*self[register].offset)
    }

    /// The [domain](crate#domain) of the provided peripheral.
    fn domain(&self, peripheral: PeripheralId, word_size: WordSize) -> Range<WideWord> {
        // invariant: the base address, an offset, and the word size are each at most `Word::MAX`, so their sum fits
        //            in a wide word
        let address = WideWord::from(*self[peripheral].address);

        let end = self
            .registers(peripheral)
            .map(|register| {
                WideWord::from(*self[register].offset) + WideWord::from(word_size.bytes())
            })
            .max()
            .unwrap_or(0);

        address..address + end
    }

    /// The qualifier preventing the provided field from exposing the provided variant, if any.
    fn offending_qualifier(&self, variant: VariantId, field: &Field) -> Option<Inexposable<'_>> {
        use access_modality::*;

        let variant = &self[variant];

        match (*field.access_modality, variant.access.map(|access| *access)) {
            (Read, Some(AccessQualifier::Write))
            | (Write, Some(AccessQualifier::Read))
            | (Store | VolatileStore, Some(..)) => variant.access.as_ref().map(Inexposable::Access),
            (Read | Store | VolatileStore, None) => variant.inert.as_ref().map(Inexposable::Inert),
            (..) => None,
        }
    }

    /// Determine whether the provided variant is [foreign](crate::field#schema) to the provided field or not.
    fn is_foreign(&self, variant: VariantId, field: &Field) -> bool {
        field
            .schema
            .is_none_or(|schema| *schema != self.parent(variant))
    }

    /// Find the regions of the discriminant space occupied by more than one of the provided variants.
    fn discriminant_overlaps(
        &self,
        variants: impl IntoIterator<Item = VariantId>,
    ) -> impl Iterator<Item = overlap::Region<VariantId>> {
        let variants = variants.into_iter().map(|variant| {
            // invariant: a discriminant is at most `Word::MAX`, so the exclusive end fits in a wide word
            let discriminant = WideWord::from(*self[variant].discriminant);

            overlap::Sibling {
                handle: variant,
                range: discriminant..discriminant + 1,
            }
        });

        overlap::shared_regions(variants)
    }

    // model sweeps
    // note: not to be confused with *queries* which are located in the crate root

    /// An iterator visiting all registers, peripheral by peripheral, in the order they were added.
    fn iter_registers(&self) -> impl Iterator<Item = RegisterId> {
        self.peripherals()
            .flat_map(|peripheral| self.registers(peripheral))
    }

    /// Retreieve the field defining the provided schema. If the schema is not [inherent](crate::field#schema) or no
    /// such defining field exists, returns `None`.
    fn defining_field(&self, schema: SchemaId) -> Option<&Field> {
        if self[schema].name.is_some() {
            return None;
        }

        // invariant: an inherent schema is exposed only by the field defining it
        self.fields
            .iter()
            .map(|node| &node.field)
            .find(|field| field.schema.is_some_and(|exposed| *exposed == schema))
    }

    /// An iterator visiting all [enumerated](crate::field#numericity) fields, register by register, in the order they
    /// were added, paired with the schema each field exposes.
    fn iter_enumerated_fields(&self) -> impl Iterator<Item = (&Field, SchemaId)> {
        self.iter_fields()
            .filter_map(|field| Some((field, *field.schema?)))
    }

    /// An iterator visiting all fields, register by register, in the order they were added.
    fn iter_fields(&self) -> impl Iterator<Item = &Field> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
            .map(|field| &self[field])
    }

    /// An iterator visiting all [store fields](crate::field#resets) defining a reset, register by register, in the
    /// order they were added, paired with the respective reset.
    fn iter_reset_values(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_fields()
            .filter(|field| field.access_modality.is_store())
            .filter_map(|field| Some((field, field.reset?)))
    }

    /// An iterator visiting all entitlement spaces imposed by peripherals, then those imposed by fields and by variants
    /// within fields, grouped by item in the order the items were added.
    fn iter_entitlement_spaces(&self) -> impl Iterator<Item = &Spanned<Space>> {
        let peripherals = self
            .peripherals()
            .filter_map(|peripheral| self[peripheral].ontological_entitlements.as_ref());

        let fields = self.iter_fields().flat_map(|field| {
            field
                .ontological_entitlements
                .iter()
                .chain(&field.affordance_entitlements)
                .chain(&field.hardware_affordance_entitlements)
                .chain(field.statewise_entitlements.values())
        });

        peripherals.chain(fields)
    }

    /// An iterator visiting all entitlements contained by the patterns of the
    /// [entitlement spaces](Self::iter_entitlement_spaces), each paired with the implicated field, in the same order.
    fn iter_entitlements(&self) -> impl Iterator<Item = (&Field, &Spanned<Entitlement>)> {
        self.iter_entitlement_spaces()
            .flat_map(|space| &space.patterns)
            .flat_map(|pattern| &pattern.entitlements)
            .map(|(&field, entitlement)| (&self[field], entitlement))
    }

    /// An iterator visiting all states entitled by the [entitlements](Self::iter_entitlements), each paired with the
    /// implicated field, in the same order.
    fn iter_entitled_states(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_entitlements()
            .flat_map(|(field, entitlement)| entitlement.states().map(move |state| (field, state)))
    }
}

/// Find the names given more than once among the provided names of siblings of the provided node kind.
fn duplicates<'a>(
    node: Node,
    names: impl IntoIterator<Item = &'a Spanned<String>>,
) -> impl Iterator<Item = Diagnostic> {
    let mut first = HashMap::new();

    names
        .into_iter()
        .filter_map(move |name| match first.entry(name.as_str()) {
            Entry::Occupied(entry) => Some(diagnostic::duplicate(node, name, *entry.get())),
            Entry::Vacant(entry) => {
                entry.insert(name.span);
                None
            }
        })
}

// TODO: a hardware affordance entitlement space that is a tautology also leaves a field with modality `volatile store`
//       unresolvable, which the entitlement algebra will determine
/// Determine whether the provided field is [resolvable](crate::field#resolvability) or not.
pub(crate) fn is_resolvable(field: &Field) -> bool {
    use access_modality::*;

    match *field.access_modality {
        Store => true,
        VolatileStore => field.hardware_affordance_entitlements.is_some(),
        Read | Write | ReadWrite => false,
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use ::diagnostic::{Code, Diagnostic, Kind as _, Severity};
    use source::Spanned;

    use super::Validation;
    use crate::{
        Model, Word,
        diagnostic::Structure,
        entitlement::{Space, algebra::NormalPattern},
        field::{Field, FieldId, access_modality},
        register::Register,
        tests::{
            enumerated_field, field, pattern, peripheral, register, requires, schema, spanned,
            variant,
        },
        variant::{AccessQualifier, Inert, Variant},
    };

    #[test]
    fn duplicate_names() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        model.add_peripheral(peripheral("foo", 0x1000));
        let bar = model.add_register(foo, register("bar", 0x0));
        model.add_register(foo, register("bar", 0x4));
        model.add_field(bar, field("baz", (0, 0), None));
        model.add_field(bar, field("baz", (1, 1), None));

        let qux = model.add_schema(schema(Some("qux")));
        model.add_variant(qux, variant("A", 0));
        model.add_variant(qux, write(variant("A", 1)));
        model.add_field(
            bar,
            Field {
                access_modality: spanned(access_modality::ReadWrite),
                ..field("bang", (2, 2), Some(qux))
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::Duplicate.code(), "peripheral `foo` is defined more than once"),
                (Structure::Duplicate.code(), "register `bar` is defined more than once"),
                (Structure::Duplicate.code(), "field `baz` is defined more than once"),
                (Structure::Duplicate.code(), "variant `A` is defined more than once"),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for each duplicate definition of `foo`, `bar`, `baz`, and `A`",
        );
    }

    #[test]
    fn siblings() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_peripheral(peripheral("bar", 0x1000));
        model.add_register(foo, register("baz", 0x0));
        model.add_register(bar, register("baz", 0x0));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&diagnostics),
            "expected no diagnostics to be emitted for registers in different peripherals with a shared name",
        );
    }

    #[test]
    fn schemas() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let foo = model.add_schema(schema(Some("foo")));
        let bar = model.add_schema(schema(Some("bar")));
        model.add_variant(bar, variant("A", 0));
        let baz = model.add_schema(schema(None));
        let qux = model.add_schema(schema(None));
        model.add_variant(qux, variant("B", 0));
        model.add_field(r, field("bang", (0, 0), Some(foo)));
        model.add_field(r, field("boom", (1, 1), Some(baz)));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::EmptySchema.code(), "assumed schema `foo` has no variants"),
                (Structure::EmptySchema.code(), "inherent schema of field `boom` has no variants"),
                (Structure::UnusedSchema.code(), "schema `bar` is never used"),
                (Structure::UnusedSchema.code(), "inherent schema is never used"),
                (
                    Structure::NoReadableVariants.code(),
                    "field `bang` supports read access but exposes no readable variants",
                ),
                (
                    Structure::NoReadableVariants.code(),
                    "field `boom` supports read access but exposes no readable variants",
                ),
                (
                    Structure::NoWritableVariants.code(),
                    "field `bang` supports write access but exposes no writable variants",
                ),
                (
                    Structure::NoWritableVariants.code(),
                    "field `boom` supports write access but exposes no writable variants",
                ),
            ],
            found: summary(&diagnostics),
            "expected an empty schema diagnostic for assumed schema `foo` and for the inherent schema of field \
             `boom`, an unused schema diagnostic for `bar` and for an inherent schema exposed by no field, and \
             missing variant diagnostics for the store fields `bang` and `boom` exposing empty schemas",
        );
    }

    #[test]
    fn variant_overlaps() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        let baz = model.add_schema(schema(Some("baz")));
        model.add_field(
            bar,
            Field {
                access_modality: spanned(access_modality::ReadWrite),
                ..field("qux", (2, 0), Some(baz))
            },
        );

        model.add_variant(baz, variant("A", 0));
        model.add_variant(baz, variant("B", 0));
        model.add_variant(baz, read(variant("C", 1)));
        model.add_variant(baz, write(variant("D", 1)));
        model.add_variant(baz, read(variant("E", 2)));
        model.add_variant(baz, write(variant("F", 2)));
        model.add_variant(baz, variant("G", 2));
        model.add_variant(baz, read(variant("H", 3)));
        model.add_variant(baz, read(variant("I", 3)));
        model.add_variant(baz, write(variant("J", 3)));
        model.add_variant(baz, variant("K", 4));
        model.add_variant(baz, variant("L", 4));
        model.add_variant(baz, read(variant("M", 4)));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "variants `A` and `B` overlap, occupying discriminant `0x0`",
                    vec!["`A` assigned here", "`B` assigned here"],
                ),
                (
                    "variants `E` and `G` overlap, occupying read discriminant `0x2`",
                    vec!["`E` assigned here", "`G` assigned here"],
                ),
                (
                    "variants `H` and `I` overlap, occupying read discriminant `0x3`",
                    vec!["`H` assigned here", "`I` assigned here"],
                ),
                (
                    "variants `K`, `L`, and `M` overlap, occupying read discriminant `0x4`",
                    vec!["`K` assigned here", "`L` assigned here", "`M` assigned here"],
                ),
                (
                    "variants `F` and `G` overlap, occupying write discriminant `0x2`",
                    vec!["`F` assigned here", "`G` assigned here"],
                ),
                (
                    "variants `K` and `L` overlap, occupying write discriminant `0x4`",
                    vec!["`K` assigned here", "`L` assigned here"],
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        iter::once(&diagnostic.primary_label)
                            .chain(&diagnostic.supporting_labels)
                            .map(|label| label.message.as_str())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a diagnostic to be emitted for each read and write discriminant at which variants defined by \
             schema `baz` overlap, naming the access space unless the same variants overlap in both access spaces",
        );
    }

    #[test]
    fn inert_read_variants() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        let baz = model.add_schema(schema(Some("baz")));
        model.add_variant(baz, inert(variant("A", 0)));
        model.add_variant(baz, read(inert(variant("B", 1))));
        model.add_variant(baz, read(variant("C", 2)));
        model.add_variant(baz, write(inert(variant("D", 3))));
        model.add_field(
            bar,
            Field {
                access_modality: spanned(access_modality::ReadWrite),
                ..field("qux", (1, 0), Some(baz))
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(Structure::InertReadVariant.code(), "read variant `B` cannot be inert")],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the inert read variant `B` alone",
        );
    }

    #[test]
    fn out_of_range_discriminants() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let foo = model.add_schema(schema(Some("foo")));
        model.add_variant(foo, variant("A", 3));
        model.add_variant(foo, variant("B", 4));
        model.add_field(r, field("bar", (1, 0), Some(foo)));
        model.add_field(r, field("baz", (4, 2), Some(foo)));

        let qux = model.add_register(p, register("qux", 0x4));
        let bang = model.add_schema(schema(Some("bang")));
        model.add_variant(bang, variant("C", 0x1_0000_0000));
        model.add_field(qux, field("boom", (31, 0), Some(bang)));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: (
                vec![
                    (
                        Structure::DiscriminantOutOfRange.code(),
                        "variant `B` with discriminant `0x4` exceeds field `bar` of width `2`",
                    ),
                    (
                        Structure::DiscriminantOutOfRange.code(),
                        "variant `C` with discriminant `0x1_0000_0000` exceeds field `boom` of width `32`",
                    ),
                ],
                vec![
                    "discriminant `0x4` does not satisfy `discriminant <= 0x3`",
                    "discriminant `0x1_0000_0000` does not satisfy `discriminant <= 0xffff_ffff`",
                ],
            ),
            found: (
                summary(&diagnostics),
                diagnostics
                    .iter()
                    .flat_map(|diagnostic| &diagnostic.notes)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            "expected a diagnostic to be emitted for variant `B` of shared schema `foo` exceeding field `bar` but not \
             `baz`, and for variant `C` exceeding field `boom`",
        );
    }

    #[test]
    fn inexposable_variants() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));

        for (name, modality, bit, variants) in [
            (
                "baz",
                Read,
                0,
                vec![
                    variant("A", 0),
                    write(variant("B", 1)),
                    inert(variant("C", 2)),
                ],
            ),
            (
                "qux",
                Write,
                2,
                vec![read(variant("D", 0)), variant("I", 1)],
            ),
            (
                "bang",
                Store,
                4,
                vec![
                    read(variant("E", 0)),
                    write(variant("F", 1)),
                    inert(variant("J", 2)),
                ],
            ),
            (
                "boom",
                ReadWrite,
                6,
                vec![read(variant("G", 0)), write(variant("H", 1))],
            ),
        ] {
            let schema = model.add_schema(schema(None));

            for variant in variants {
                model.add_variant(schema, variant);
            }

            model.add_field(
                bar,
                Field {
                    access_modality: spanned(modality),
                    ..field(name, (bit + 1, bit), Some(schema))
                },
            );
        }

        let diagnostics = model.validate();

        let read_note =
            "variants that imply write access cannot be exposed by fields with modality `read`";
        let write_note =
            "variants that imply read access cannot be exposed by fields with modality `write`";
        let store_note =
            "access-specific variants cannot be exposed by fields with modality `store`";
        let store_inert_note = "inert variants cannot be exposed by fields with modality `store`";

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "write variant `B` cannot be exposed by field `baz` with modality `read`",
                    "write qualifier",
                    vec![read_note],
                ),
                (
                    "inert variant `C` cannot be exposed by field `baz` with modality `read`",
                    "inert qualifier",
                    vec![read_note],
                ),
                (
                    "read variant `D` cannot be exposed by field `qux` with modality `write`",
                    "read qualifier",
                    vec![write_note],
                ),
                (
                    "read variant `E` cannot be exposed by field `bang` with modality `store`",
                    "read qualifier",
                    vec![store_note],
                ),
                (
                    "write variant `F` cannot be exposed by field `bang` with modality `store`",
                    "write qualifier",
                    vec![store_note],
                ),
                (
                    "inert variant `J` cannot be exposed by field `bang` with modality `store`",
                    "inert qualifier",
                    vec![store_inert_note],
                ),
            ],
            found: diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.is(Structure::InexposableVariant))
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        diagnostic.primary_label.message.as_str(),
                        diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a diagnostic to be emitted for each variant of the inherent schemas of fields \
             `baz`, `qux`, and `bang` that the field cannot expose, labelling the responsible qualifier, and \
             none for field `boom`",
        );
    }

    #[test]
    fn incompatible_fields() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        let baz = model.add_schema(schema(Some("baz")));
        model.add_variant(baz, read(variant("A", 0)));
        model.add_variant(baz, read(variant("B", 1)));
        model.add_variant(baz, write(variant("C", 1)));
        model.add_variant(baz, inert(variant("D", 2)));

        for (name, modality, bit) in [("qux", Read, 0), ("bang", ReadWrite, 2)] {
            model.add_field(
                bar,
                Field {
                    access_modality: spanned(modality),
                    ..field(name, (bit + 1, bit), Some(baz))
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(
                "field `qux` with modality `read` cannot assume schema `baz`",
                "incompatible schema",
                vec![
                    ("write variant `C` cannot be exposed by field `qux` with modality `read`", "write qualifier"),
                    ("inert variant `D` cannot be exposed by field `qux` with modality `read`", "inert qualifier"),
                ],
            )],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        diagnostic.primary_label.message.as_str(),
                        diagnostic
                            .children
                            .iter()
                            .map(|child| (child.message.as_str(), child.primary_label.message.as_str()))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected one diagnostic to be emitted for field `qux` assuming schema `baz`, containing a child for each \
             variant defined by `baz` that `qux` cannot expose, and none for field `bang`",
        );
    }

    #[test]
    fn missing_variants() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_schema(schema(Some("s")));
        model.add_variant(s, write(variant("A", 0)));
        let t = model.add_schema(schema(Some("t")));
        model.add_variant(t, read(variant("B", 0)));
        let u = model.add_schema(schema(None));
        model.add_variant(u, write(variant("C", 0)));

        for (name, modality, schema, bit) in [
            ("foo", ReadWrite, s, 0),
            ("bar", Write, s, 1),
            ("baz", Read, t, 2),
            ("qux", ReadWrite, t, 3),
            ("bang", ReadWrite, u, 4),
        ] {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(modality),
                    ..field(name, (bit, bit), Some(schema))
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Severity::Warning,
                    "field `foo` supports read access but exposes no readable variants",
                    vec!["assumed schema `s` defines no readable variants"],
                ),
                (
                    Severity::Warning,
                    "field `bang` supports read access but exposes no readable variants",
                    vec![],
                ),
                (
                    Severity::Warning,
                    "field `qux` supports write access but exposes no writable variants",
                    vec!["assumed schema `t` defines no writable variants"],
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.id.severity,
                        diagnostic.message.as_str(),
                        diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a warning to be emitted for each field supporting an access but exposing no variants \
             participating in that access, noting the assumed schema where there is one, and none for `bar` and \
             `baz`",
        );
    }

    #[test]
    fn out_of_range_resets() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        let baz = model.add_register(foo, register("baz", 0x4));

        for (register, name, domain, value) in [
            (bar, "qux", (1, 0), 0x4),
            (bar, "bang", (3, 2), 0x3),
            (baz, "boom", (31, 0), 0x1_0000_0000),
        ] {
            model.add_field(
                register,
                Field {
                    access_modality: spanned(access_modality::Store),
                    reset: Some(spanned(value)),
                    ..field(name, domain, None)
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: (
                vec![
                    (Structure::ResetOutOfRange.code(), "reset `0x4` exceeds field `qux` of width `2`"),
                    (
                        Structure::ResetOutOfRange.code(),
                        "reset `0x1_0000_0000` exceeds field `boom` of width `32`",
                    ),
                ],
                vec![
                    "reset `0x4` does not satisfy `reset <= 0x3`",
                    "reset `0x1_0000_0000` does not satisfy `reset <= 0xffff_ffff`",
                ],
            ),
            found: (
                summary(&diagnostics),
                diagnostics
                    .iter()
                    .flat_map(|diagnostic| &diagnostic.notes)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            "expected a diagnostic to be emitted for the resets of fields `qux` and `boom` exceeding the field, and \
             none for field `bang`",
        );
    }

    #[test]
    fn ignored_resets() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        for (name, modality, bit) in [
            ("foo", Read, 0),
            ("bar", Write, 2),
            ("baz", ReadWrite, 4),
            ("qux", Store, 6),
            ("bang", VolatileStore, 8),
        ] {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(modality),
                    reset: Some(spanned(0x1)),
                    ..field(name, (bit + 1, bit), None)
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Severity::Warning,
                    Structure::IgnoredReset.code(),
                    "reset of field `foo` with modality `read` is ignored",
                ),
                (
                    Severity::Warning,
                    Structure::IgnoredReset.code(),
                    "reset of field `bar` with modality `write` is ignored",
                ),
                (
                    Severity::Warning,
                    Structure::IgnoredReset.code(),
                    "reset of field `baz` with modality `read write` is ignored",
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.id.severity, diagnostic.id.code, diagnostic.message.as_str()))
                .collect::<Vec<_>>(),
            "expected a warning to be emitted for the resets of fields `foo`, `bar`, and `baz`, and none for the \
             store fields `qux` and `bang`",
        );
    }

    #[test]
    fn uninhabitable_resets() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_schema(schema(Some("s")));
        model.add_variant(s, variant("A", 0));
        model.add_variant(s, variant("B", 1));

        for (name, modality, bit, schema, reset) in [
            ("foo", Store, 0, Some(s), 0x2),
            ("bar", VolatileStore, 2, Some(s), 0x1),
            ("baz", Store, 4, None, 0x3),
            ("qux", Store, 6, Some(s), 0x0),
            ("bang", Read, 8, Some(s), 0x3),
            ("boom", Store, 10, Some(s), 0x4),
        ] {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(modality),
                    reset: Some(spanned(reset)),
                    ..field(name, (bit + 1, bit), schema)
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::IgnoredReset.code(),
                    "reset of field `bang` with modality `read` is ignored",
                ),
                (
                    Structure::UninhabitableReset.code(),
                    "reset `0x2` has no corresponding variant exposed by field `foo`",
                ),
                (
                    Structure::UninhabitableReset.code(),
                    "reset `0x4` has no corresponding variant exposed by field `boom`",
                ),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the resets of the enumerated store fields `foo` and `boom` \
             identifying no variant of `s`, and none for the numeric field `baz` or the reset of `qux`, which \
             identifies variant `A`",
        );
    }

    /// In this model, `foo` and `bar` share the reset `0x1` but expose different schemas, demonstrating that a reset
    /// corresponds only to a variant of the schema its field exposes.
    #[test]
    fn uninhabitable_resets_across_schemas() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_schema(schema(Some("s")));
        model.add_variant(s, variant("A", 0));
        model.add_variant(s, variant("B", 1));
        let t = model.add_schema(schema(Some("t")));
        model.add_variant(t, variant("C", 0));

        for (name, bit, schema) in [("foo", 0, s), ("bar", 2, t)] {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(access_modality::Store),
                    reset: Some(spanned(0x1)),
                    ..field(name, (bit + 1, bit), Some(schema))
                },
            );
        }

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UninhabitableReset.code(),
                "reset `0x1` has no corresponding variant exposed by field `bar`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `bar` alone, as `0x1` identifies a variant of `s` \
             but not of `t`",
        );
    }

    #[test]
    fn missing_resets() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));

        for (name, modality, bit, reset) in [
            ("baz", Store, 0, None),
            ("qux", VolatileStore, 2, None),
            ("bang", Store, 4, Some(0x1)),
            ("boom", Read, 6, None),
        ] {
            model.add_field(
                bar,
                Field {
                    access_modality: spanned(modality),
                    reset: reset.map(spanned),
                    ..field(name, (bit + 1, bit), None)
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: (
                vec![
                    (Structure::MissingReset.code(), "field `baz` with modality `store` has no reset"),
                    (
                        Structure::MissingReset.code(),
                        "field `qux` with modality `volatile store` has no reset",
                    ),
                ],
                vec![
                    "resets define the statically known initial state of fields with modality `store`, which is required",
                    "resets define the statically known initial state of fields with modality `volatile store`, which is required",
                ],
            ),
            found: (
                summary(&diagnostics),
                diagnostics
                    .iter()
                    .flat_map(|diagnostic| &diagnostic.notes)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            "expected a diagnostic to be emitted for the store fields `baz` and `qux` without a reset, and none for \
             the store field `bang` defining a reset or the field `boom` with modality `read`",
        );
    }

    #[test]
    fn uninhabitable_entitlements() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let foo = model.add_schema(schema(Some("foo")));
        model.add_variant(foo, variant("A", 0));
        let bar = model.add_schema(schema(Some("bar")));
        model.add_variant(bar, variant("B", 0));

        let [baz, qux, bang] = [
            ("baz", (1, 0), Some(foo), 0x0),
            ("qux", (3, 2), Some(bar), 0x0),
            ("bang", (7, 4), None, 0x0),
        ]
        .map(|(name, domain, schema, reset)| {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(access_modality::Store),
                    reset: Some(spanned(reset)),
                    ..field(name, domain, schema)
                },
            )
        });

        model.add_field(
            r,
            Field {
                ontological_entitlements: Some(space([(baz, &[0x0, 0x1]), (bang, &[0xf, 0x10])])),
                ..field("boom", (8, 8), None)
            },
        );

        model[p].ontological_entitlements = Some(space([(qux, &[0x0])]));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::UninhabitableEntitlement.code(),
                    "entitlement value `0x1` has no corresponding variant exposed by field `baz`",
                ),
                (
                    Structure::EntitlementOutOfRange.code(),
                    "entitlement value `0x10` exceeds field `bang` of width `4`",
                ),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for each entitlement to a value identifying no variant of an \
             enumerated field, or exceeding the domain of a numeric field, and none for the entitlements of `baz` and \
             `qux` to `0x0`, which identify variants `A` and `B`, or of `bang` to `0xf`",
        );
    }

    #[test]
    fn access_specific_states() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        let baz = model.add_schema(schema(Some("baz")));
        model.add_variant(baz, variant("A", 0));
        model.add_variant(baz, read(variant("E", 2)));

        let qux = model.add_field(
            bar,
            Field {
                access_modality: spanned(access_modality::Store),
                reset: Some(spanned(0x2)),
                ..field("qux", (1, 0), Some(baz))
            },
        );

        model.add_field(
            bar,
            Field {
                ontological_entitlements: Some(space([(qux, &[0x2])])),
                ..field("bang", (2, 2), None)
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::IncompatibleField.code(),
                    "field `qux` with modality `store` cannot assume schema `baz`",
                ),
                (
                    Structure::UninhabitableReset.code(),
                    "reset `0x2` has no corresponding variant exposed by field `qux`",
                ),
                (
                    Structure::UninhabitableEntitlement.code(),
                    "entitlement value `0x2` has no corresponding variant exposed by field `qux`",
                ),
            ],
            found: summary(&diagnostics),
            "expected the reset of field `qux` and the entitlement of `bang` to `0x2`, which identifies only the read \
             variant `E`, to each have no corresponding variant exposed by `qux`, in addition to the diagnostic of \
             `qux` with modality `store` being incompatible with `baz`",
        );
    }

    #[test]
    fn unresolvable_entitlements() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let [foo, bar, baz, qux] = [
            ("foo", Read, 0, None),
            ("bar", Store, 1, Some(0x0)),
            ("baz", VolatileStore, 2, Some(0x0)),
            ("qux", VolatileStore, 3, Some(0x0)),
        ]
        .map(|(name, modality, bit, reset)| {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(modality),
                    reset: reset.map(spanned),
                    ..field(name, (bit, bit), None)
                },
            )
        });

        model[qux].hardware_affordance_entitlements = Some(space([(bar, &[0x1])]));

        model.add_field(
            r,
            Field {
                ontological_entitlements: Some(space([
                    (foo, &[0x0]),
                    (bar, &[0x0]),
                    (baz, &[0x0]),
                    (qux, &[0x0]),
                ])),
                ..field("bang", (4, 4), None)
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "entitlement targets unresolvable field `foo` with modality `read`",
                    vec!["only resolvable fields inhabit states"],
                ),
                (
                    "entitlement targets unresolvable field `baz` with modality `volatile store`",
                    vec![
                        "only resolvable fields inhabit states",
                        "fields with modality `volatile store` are resolvable only when hardware affordance \
                         entitlements are non-tautological",
                    ],
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a diagnostic to be emitted for the entitlements imposed by `bang` to the unresolvable fields \
             `foo` and `baz`, and none for the store field `bar` or field `qux` with modality `volatile store`, \
             which imposes a hardware affordance entitlement space",
        );
    }

    #[test]
    fn unpermitted_entitlement_spaces() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let foo = model.add_field(
            r,
            Field {
                access_modality: spanned(Store),
                reset: Some(spanned(0x0)),
                ..field("foo", (0, 0), None)
            },
        );

        for (name, modality, bit, affordance, hardware_affordance) in [
            ("bar", Read, 1, true, false),
            ("baz", Write, 2, true, false),
            ("qux", Store, 3, false, true),
            ("bang", VolatileStore, 4, true, true),
            ("boom", Read, 5, false, true),
        ] {
            let space = || space([(foo, &[0x0])]);

            model.add_field(
                r,
                Field {
                    access_modality: spanned(modality),
                    reset: modality.is_store().then(|| spanned(0x0)),
                    affordance_entitlements: affordance.then(space),
                    hardware_affordance_entitlements: hardware_affordance.then(space),
                    ..field(name, (bit, bit), None)
                },
            );
        }

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "field `bar` with modality `read` cannot impose affordance entitlements",
                    vec!["affordance entitlements constrain software writes, which fields with modality `read` do not \
                          support"],
                ),
                (
                    "field `qux` with modality `store` cannot impose hardware affordance entitlements",
                    vec!["hardware affordance entitlements only serve to determine whether fields with modality \
                          `volatile store` are resolvable"],
                ),
                (
                    "field `boom` with modality `read` cannot impose hardware affordance entitlements",
                    vec!["hardware affordance entitlements only serve to determine whether fields with modality \
                          `volatile store` are resolvable"],
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a diagnostic to be emitted for the affordance entitlements of field `bar` with modality `read` \
             and the hardware affordance entitlements of the fields `qux` and `boom`, and none for `baz` or \
             `bang`",
        );
    }

    #[test]
    fn foreign_statewise_variants() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let foo = model.add_schema(schema(Some("foo")));
        let a = model.add_variant(foo, variant("A", 0));
        let bar = model.add_schema(schema(Some("bar")));
        let b = model.add_variant(bar, variant("B", 0));

        let [baz, qux, bang] = [
            ("baz", (0, 0), Some(foo), 0x0),
            ("qux", (1, 1), Some(bar), 0x0),
            ("bang", (2, 2), None, 0x0),
        ]
        .map(|(name, domain, schema, reset)| {
            model.add_field(
                r,
                Field {
                    access_modality: spanned(access_modality::Store),
                    reset: Some(spanned(reset)),
                    ..field(name, domain, schema)
                },
            )
        });

        let space = || space([(bang, &[0x0])]);

        model[baz].statewise_entitlements = [(a, space()), (b, space())].into();
        model[qux].statewise_entitlements = [(b, space())].into();
        model[bang].statewise_entitlements = [(a, space())].into();

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::ForeignVariant.code(),
                    "statewise entitlement variant `B` is foreign to field `baz`",
                ),
                (
                    Structure::ForeignVariant.code(),
                    "statewise entitlement variant `A` is foreign to field `bang`",
                ),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the statewise entitlements imposed by variants foreign to the \
             containing field, `B` within `baz` and `A` within the numeric field `bang`, and none for `A` within \
             `baz` or `B` within `qux`",
        );
    }

    #[test]
    fn placement() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_peripheral(peripheral("bar", 0x4));
        let p = model.add_peripheral(peripheral("p", 0x1002));
        let baz = model.add_register(foo, register("baz", 0x0));
        model.add_register(foo, register("qux", 0x4));
        model.add_register(foo, register("bang", 0x4));
        model.add_register(bar, register("boom", 0x0));
        model.add_register(p, register("r", 0x2));
        model.add_field(baz, field("a", (3, 0), None));
        model.add_field(baz, field("b", (5, 2), None));
        model.add_field(baz, field("c", (35, 32), None));
        model.add_field(baz, field("d", (4, 3), None));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::AddressUnaligned.code(), "peripheral address must be word aligned"),
                (Structure::AddressUnaligned.code(), "register address must be word aligned"),
                (
                    Structure::PeripheralOverlap.code(),
                    "peripherals `foo` and `bar` overlap, occupying bytes `0x0000_0004..0x0000_0008`",
                ),
                (
                    Structure::RegisterOverlap.code(),
                    "registers `qux` and `bang` overlap, occupying bytes `0x0000_0004..0x0000_0008`",
                ),
                (Structure::FieldOverlap.code(), "fields `a` and `b` overlap, occupying bits `2:2`"),
                (Structure::FieldOverlap.code(), "fields `a`, `b`, and `d` overlap, occupying bits `3:3`"),
                (Structure::FieldOverlap.code(), "fields `b` and `d` overlap, occupying bits `4:4`"),
                (
                    Structure::ExceedsDomain.code(),
                    "field `c` with domain `35:32` exceeds parent register with domain `31:0`",
                ),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic for each unaligned address, overlap region, and exceeding field domain",
        );
        similar_asserts::assert_eq!(
            expected: vec![
                "`bar` placed here",
                "register `foo::qux` overlaps",
                "register `foo::bang` overlaps",
                "register `bar::boom` overlaps",
            ],
            found: diagnostics[2]
                .supporting_labels
                .iter()
                .map(|label| label.message.as_str())
                .collect::<Vec<_>>(),
            "expected the overlap diagnostic of `foo` and `bar` to label the registers occupying the overlap region",
        );
    }

    #[test]
    fn overlap_participants() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x0));
        model.add_field(bar, field("a", (7, 5), None));
        model.add_field(bar, field("b", (6, 0), None));
        model.add_field(bar, field("c", (5, 2), None));
        model.add_field(bar, field("d", (5, 5), None));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "fields `b` and `c` overlap, occupying bits `4:2`",
                    vec!["`b` placed here", "`c` placed here"],
                ),
                (
                    "fields `a`, `b`, and 2 others overlap, occupying bits `5:5`",
                    vec!["`a` placed here", "`b` placed here", "`c` placed here", "`d` placed here"],
                ),
                (
                    "fields `a` and `b` overlap, occupying bits `6:6`",
                    vec!["`a` placed here", "`b` placed here"],
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.message.as_str(),
                        iter::once(&diagnostic.primary_label)
                            .chain(&diagnostic.supporting_labels)
                            .map(|label| label.message.as_str())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
            "expected a diagnostic to be emitted for each region of register `bar` occupied by more than one field, \
             naming and labelling the fields in the order they were added",
        );
    }

    /// In this model, with two entitlements, `foo` exists only when `baz` inhabits `baz.A`, and `bar` only when `baz`
    /// inhabits `baz.B`, as superpositioned fields do, demonstrating that the search finds the two fields cannot
    /// coexist, while each can exist on its own.
    ///
    /// ```text
    /// field foo --(1)--> baz.A
    /// field bar --(2)--> baz.B
    /// ```
    #[test]
    fn superpositioned_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));

        let validation = Validation::new(&model);
        let satisfiable = |entitlements: &[(FieldId, &[Word])]| {
            NormalPattern::from(&pattern(entitlements)).satisfiable(&validation)
        };

        similar_asserts::assert_eq!(
            expected: false,
            found: satisfiable(&[(foo, &[a]), (bar, &[a])]),
            "expected the search not to satisfy `foo.A & bar.A`, as (1) requires `baz.A` and (2) requires `baz.B`",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: satisfiable(&[(foo, &[a]), (baz, &[a])]),
            "expected the search to satisfy `foo.A & baz.A`, as `baz.A` satisfies (1)",
        );

        similar_asserts::assert_eq!(
            expected: true,
            found: satisfiable(&[(bar, &[a]), (baz, &[b])]),
            "expected the search to satisfy `bar.A & baz.B`, as `baz.B` satisfies (2)",
        );
    }

    #[test]
    fn word_size() {
        let mut model = Model::new(spanned(2));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        let bar = model.add_register(foo, register("bar", 0x2));
        model.add_register(foo, register("baz", 0x3));
        model.add_field(bar, field("qux", (16, 0), None));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::AddressUnaligned.code(), "register address must be word aligned"),
                (
                    Structure::RegisterOverlap.code(),
                    "registers `bar` and `baz` overlap, occupying bytes `0x0003..0x0004`",
                ),
                (
                    Structure::ExceedsDomain.code(),
                    "field `qux` with domain `16:0` exceeds parent register with domain `15:0`",
                ),
            ],
            found: summary(&diagnostics),
            "expected registers and fields to be placed according to word size `2`",
        );
    }

    #[test]
    fn invalid_word_sizes() {
        for word_size in [0, 9] {
            let mut model = Model::new(spanned(word_size));

            let foo = model.add_peripheral(peripheral("foo", 0x1));
            model.add_register(foo, register("bar", 0x0));
            model.add_register(foo, register("bar", 0x1));

            let diagnostics = model.validate();

            let note = format!("word size `{word_size}` does not satisfy `1 <= word size <= 8`");

            similar_asserts::assert_eq!(
                expected: (
                    vec![
                        (Structure::Duplicate.code(), "register `bar` is defined more than once"),
                        (Structure::InvalidWordSize.code(), "word size must be from 1 to 8 bytes"),
                    ],
                    vec![note.as_str()],
                ),
                found: (
                    summary(&diagnostics),
                    diagnostics
                        .iter()
                        .flat_map(|diagnostic| &diagnostic.notes)
                        .map(String::as_str)
                        .collect::<Vec<_>>(),
                ),
                "expected word size `{word_size}` to be rejected with a note, and placement to be skipped",
            );
        }
    }

    #[test]
    fn address_space() {
        for (word_size, peripherals, expected) in [
            (
                2,
                [("foo", 0x2_0000, 0x0), ("bar", 0xfff0, 0x10)].as_slice(),
                [
                    "address `0x0002_0000` does not satisfy `address <= 0xffff`",
                    "address `0x0001_0000` does not satisfy `address <= 0xffff`",
                ]
                .as_slice(),
            ),
            (
                8,
                [("foo", 0xffff_ffff_ffff_fff8, 0x8)].as_slice(),
                ["address `0x0001_0000_0000_0000_0000` does not satisfy `address <= 0xffff_ffff_ffff_ffff`"]
                    .as_slice(),
            ),
        ] {
            let mut model = Model::new(spanned(word_size));

            for &(name, address, offset) in peripherals {
                let peripheral = model.add_peripheral(peripheral(name, address));
                model.add_register(peripheral, register("baz", offset));
            }

            let diagnostics = model.validate();

            similar_asserts::assert_eq!(
                expected: expected
                    .iter()
                    .map(|&note| (Structure::AddressOutOfRange.code(), note))
                    .collect::<Vec<_>>(),
                found: diagnostics
                    .iter()
                    .flat_map(|diagnostic| {
                        diagnostic
                            .notes
                            .iter()
                            .map(|note| (diagnostic.id.code, note.as_str()))
                    })
                    .collect::<Vec<_>>(),
                "expected an out-of-range diagnostic for each peripheral or register outside the address space of word \
                 size `{word_size}`, skipping registers of out-of-range peripherals",
            );
        }
    }

    #[test]
    fn access_widths() {
        let mut model = Model::new(spanned(4));

        let foo = model.add_peripheral(peripheral("foo", 0x0));
        model.add_register(
            foo,
            Register {
                access: [1, 2, 3, 4, 0].map(spanned).to_vec(),
                ..register("bar", 0x0)
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::InvalidAccessWidth.code(), "access width `3` does not divide the word size `4`"),
                (Structure::InvalidAccessWidth.code(), "access width `0` does not divide the word size `4`"),
            ],
            found: summary(&diagnostics),
            "expected an invalid access width diagnostic for each access width of `bar` that does not divide the word \
             size",
        );
    }

    /// The code and message of each of the provided diagnostics.
    fn summary<'a>(diagnostics: impl IntoIterator<Item = &'a Diagnostic>) -> Vec<(Code, &'a str)> {
        diagnostics
            .into_iter()
            .map(|diagnostic| (diagnostic.id.code, diagnostic.message.as_str()))
            .collect()
    }

    /// Create an entitlement space with a single pattern, implicating each provided field and entitling the states
    /// paired with the field.
    fn space<const N: usize>(entitlements: [(FieldId, &[Word]); N]) -> Spanned<Space> {
        spanned(Space {
            patterns: vec![spanned(pattern(&entitlements))],
        })
    }

    fn inert(variant: Variant) -> Variant {
        Variant {
            inert: Some(spanned(Inert)),
            ..variant
        }
    }

    fn read(variant: Variant) -> Variant {
        Variant {
            access: Some(spanned(AccessQualifier::Read)),
            ..variant
        }
    }

    fn write(variant: Variant) -> Variant {
        Variant {
            access: Some(spanned(AccessQualifier::Write)),
            ..variant
        }
    }
}
