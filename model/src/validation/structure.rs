//! The first [layer](super#layers), validating names, schemas, and the placement of [memory-mapped items](crate#items),
//! and that reset and entitlement values are [states](crate::field#states) of the corresponding fields.

mod entitlements;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet, hash_map::Entry},
    hash::Hash,
    ops::Range,
};

use ::diagnostic::{Diagnostic, Diagnostics, Error, Warning};
use derive_more::{Deref, DerefMut};
use itertools::Itertools;
use source::Spanned;

use super::overlap;
use crate::{
    Identifier, Model, Node, WideWord, Word,
    diagnostic::{self, format_bytes},
    entitlement::graph::EntitlementGraph,
    field::{Field, FieldId, access_modality},
    peripheral::PeripheralId,
    register::{Access, RegisterId},
    schema::{AccessSpace, SchemaId},
    variant::VariantId,
    word_size::WordSize,
};

/// The entitlements and resets of a model whose values are [states](crate::field#states) of the corresponding fields.
#[derive(Deref, DerefMut)]
pub struct Validated {
    /// The [entitlement graph](crate::entitlement::graph) of the model.
    #[deref]
    #[deref_mut]
    graph: EntitlementGraph,
    /// The map corresponding fields to their [reset](crate::field#resets) states.
    pub resets: BTreeMap<FieldId, Word>,
}

impl Validated {
    /// The [reformed](super#layers) model.
    pub fn into_model(self) -> Model {
        self.graph.model
    }
}

/// Validate the structure of the provided model, adding the diagnostics to be emitted to the provided diagnostics,
/// producing the validated structure.
pub fn validate(model: Model, diagnostics: &mut Diagnostics) -> Validated {
    diagnostics.extend(model.duplicate_names());
    diagnostics.extend(model.empty_schemas());
    diagnostics.extend(model.unused_schemas());
    diagnostics.extend(model.variant_overlaps());
    diagnostics.extend(model.inert_read_variants());
    model.validate_schemas(diagnostics);
    diagnostics.extend(model.out_of_range_resets());
    diagnostics.extend(model.unidentified_resets());

    match WordSize::new(*model.word_size) {
        Some(word_size) => model.validate_placement(word_size, diagnostics),
        None => diagnostics.push(diagnostic::invalid_word_size(&model.word_size)),
    }

    let graph = entitlements::validate(model, diagnostics);
    let resets = graph
        .iter_field_ids()
        .filter_map(|field| {
            let reset = *graph[field].reset?;

            graph[field]
                .is_state(reset, &graph)
                .then_some((field, reset))
        })
        .collect();

    Validated { graph, resets }
}

impl Model {
    /// Validate the [schemas](crate::schema) exposed by [fields](crate::field), adding the diagnostics to be emitted to
    /// the provided diagnostics.
    fn validate_schemas(&self, diagnostics: &mut Diagnostics) {
        diagnostics.extend(self.out_of_range_discriminants());
        diagnostics.extend(self.incompatible_fields());
        diagnostics.extend(self.missing_readable_variants());
        diagnostics.extend(self.missing_writable_variants());
    }

    /// Validate the placement of [memory-mapped items](crate#items) according to the provided valid
    /// [word size](crate#word-size), adding the diagnostics to be emitted to the provided diagnostics.
    fn validate_placement(&self, word_size: WordSize, diagnostics: &mut Diagnostics) {
        diagnostics.extend(self.unaligned_addresses(word_size));
        diagnostics.extend(self.out_of_range_addresses(word_size));
        diagnostics.extend(self.overlaps(word_size));
        diagnostics.extend(self.exceeded_domains(word_size));
        diagnostics.extend(self.invalid_access_widths(word_size));
        diagnostics.extend(self.unaligned_accesses(word_size));
        diagnostics.extend(self.out_of_range_access_positions(word_size));
        diagnostics.extend(self.duplicate_accesses());
        diagnostics.extend(self.extraneous_accesses(word_size));
        diagnostics.extend(self.extraneous_access_positions(word_size));
        diagnostics.extend(self.inaccessible_fields(word_size));
    }

    /// Validate that sibling names are *unique*.
    fn duplicate_names(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        let peripherals = duplicate_siblings(
            Node::Peripheral,
            self.peripherals().map(|peripheral| &self[peripheral].name),
        );

        let registers = self.peripherals().flat_map(|peripheral| {
            duplicate_siblings(
                Node::Register,
                self.registers(peripheral)
                    .map(|register| &self[register].name),
            )
        });

        let fields = self.iter_registers().flat_map(|register| {
            duplicate_siblings(
                Node::Field,
                self.fields(register).map(|field| &self[field].name),
            )
        });

        let variants = self.schemas().flat_map(|schema| {
            duplicate_siblings(
                Node::Variant,
                self.variants(schema).map(|variant| &self[variant].name),
            )
        });

        peripherals.chain(registers).chain(fields).chain(variants)
    }

    /// Validate that schemas are *non-empty* (define at least one variant).
    fn empty_schemas(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        self.schemas()
            .filter(|&schema| self.variants(schema).next().is_none())
            .map(|schema| diagnostic::empty_schema(&self[schema], self.defining_field(schema)))
    }

    /// Validate that schemas are *used* by at least one field.
    fn unused_schemas(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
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
    fn variant_overlaps(&self) -> impl Iterator<Item = Diagnostic<Error>> {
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
    fn inert_read_variants(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.schemas()
            .flat_map(|schema| self.read_variants(schema))
            .map(|variant| &self[variant])
            .filter(|variant| variant.inert.is_some())
            .map(diagnostic::inert_read_variant)
    }

    /// Validate that the variants exposed by a field are assigned discriminants the field [domain](crate#domain) can
    /// represent.
    fn out_of_range_discriminants(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_enumerated_fields()
            .flat_map(move |(field, schema)| {
                self.variants(schema)
                    .map(|variant| &self[variant])
                    .filter(|variant| *variant.discriminant > field.domain.max_value())
                    .map(|variant| diagnostic::discriminant_out_of_range(variant, field))
            })
    }

    /// Validate that fields are [*compatible*](crate::field#compatibility) with the schemas defining their variants.
    fn incompatible_fields(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_enumerated_fields()
            .flat_map(move |(field, schema)| {
                let inexposable = self
                    .variants(schema)
                    .map(|variant| &self[variant])
                    .filter(|variant| !field.can_expose(variant))
                    .map(|variant| diagnostic::inexposable_variant(variant, field))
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
    fn missing_readable_variants(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        use access_modality::*;

        self.iter_enumerated_fields()
            .filter(|(field, ..)| *field.access_modality != Write)
            .filter(move |&(.., schema)| self.readable_variants(schema).next().is_none())
            .map(move |(field, schema)| diagnostic::no_readable_variants(field, &self[schema]))
    }

    /// Validate that fields [supporting](crate::field#compatibility) write access expose
    /// [writable](crate::schema#access-specificity) variants.
    fn missing_writable_variants(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        use access_modality::*;

        self.iter_enumerated_fields()
            .filter(|(field, ..)| *field.access_modality != Read)
            .filter(move |&(.., schema)| self.writable_variants(schema).next().is_none())
            .map(move |(field, schema)| diagnostic::no_writable_variants(field, &self[schema]))
    }

    /// Validate that the resets of [numeric](crate::field#numericity) [store fields](crate::field#resets) are
    /// representable by the [domain](crate#domain) of the defining field.
    fn out_of_range_resets(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_reset_values()
            .filter(|(field, value)| field.schema.is_none() && **value > field.domain.max_value())
            .map(|(field, value)| diagnostic::reset_out_of_range(value, field))
    }

    /// Validate that the resets of [enumerated](crate::field#numericity) [store fields](crate::field#resets) identify a
    /// variant exposed by the defining field.
    fn unidentified_resets(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_reset_values()
            .filter(|(field, value)| {
                field.schema.is_some() && field.identified_variant(**value, self).is_none()
            })
            .map(|(field, value)| diagnostic::unidentified_reset(value, field))
    }

    /// Validate that peripheral addresses and register offsets are [word](crate#word-size) aligned.
    fn unaligned_addresses(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic<Error>> {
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
    /// *Note: Registers within offending peripherals are not considered, as the address of a register depends on the
    /// address of its peripheral.*
    fn out_of_range_addresses(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Error>> {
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

    /// Validate that sibling peripherals, and sibling registers, are *disjoint* (occupy no common region).
    fn overlaps(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic<Error>> {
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

        peripheral_overlaps.chain(register_overlaps)
    }

    /// Validate that field domains reside within their parent register's [domain](crate#domain).
    fn exceeded_domains(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
            .map(|field| &self[field])
            .filter(move |field| !word_size.domain().contains(*field.domain))
            .map(move |field| diagnostic::exceeds_domain(field, word_size.domain()))
    }

    /// Validate that [access](crate::register#access) widths divide the [word size](crate#word-size).
    fn invalid_access_widths(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_accesses()
            .flatten()
            .filter(move |access| !word_size.is_multiple_of(*access.width))
            .map(move |access| diagnostic::invalid_access_width(&access.width, word_size))
    }

    /// Validate that accesses are [aligned](crate::register#access).
    ///
    /// *Note: Accesses with an [invalid width](Self::invalid_access_widths) are not considered, as the positions an
    /// access may have depend on its width.*
    fn unaligned_accesses(&self, word_size: WordSize) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_accesses()
            .flatten()
            .filter(move |access| word_size.is_multiple_of(*access.width))
            .filter_map(|access| Some((access, access.position.as_ref()?)))
            .filter(|(access, position)| !position.is_multiple_of(*access.width))
            .map(|(access, position)| diagnostic::unaligned_access(access, position))
    }

    /// Validate that the positions of [accesses](crate::register#access) reside within the register.
    fn out_of_range_access_positions(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_accesses()
            .flatten()
            .filter_map(|access| Some((access, access.position.as_ref()?)))
            .filter(move |(.., position)| ***position >= word_size.bytes().into())
            .map(move |(access, position)| {
                diagnostic::access_position_out_of_range(access, position, word_size)
            })
    }

    /// Validate that the accesses specified by a peripheral or register are *unique*.
    fn duplicate_accesses(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        let peripherals = self.peripherals().map(|peripheral| {
            let peripheral = &self[peripheral];

            (Node::Peripheral, &peripheral.name, &peripheral.access)
        });

        let registers = self.iter_registers().map(|register| {
            let register = &self[register];

            (Node::Register, &register.name, &register.access)
        });

        peripherals
            .chain(registers)
            .flat_map(|(node, name, accesses)| {
                duplicates(accesses, |access| access.key()).map(move |(access, first)| {
                    diagnostic::duplicate_access(node, name, access, first)
                })
            })
    }

    /// Validate that the accesses of registers are not [extraneous](crate::register#extraneous-accesses).
    ///
    /// *Note: Accesses with an [invalid width](Self::invalid_access_widths) are not considered, as the positions an
    /// access may have depend on its width.*
    fn extraneous_accesses(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Warning>> {
        let accesses = self.iter_registers().flat_map(move |register| {
            let peripheral = &self[self.parent(register)];

            self[register]
                .access
                .iter()
                .filter(move |access| word_size.is_multiple_of(*access.width))
                .filter(move |access| access.is_permitted_by(&peripheral.access, word_size))
                .map(move |access| (register, (&self[register], access)))
        });

        self.coalesce(accesses, |(.., access)| access.key())
            .map(|(peripheral, accesses)| {
                diagnostic::extraneous_access(&accesses, &self[peripheral])
            })
    }

    /// Validate that the positions of access widths are not [extraneous](crate::register#extraneous-positions).
    ///
    /// *Note: Accesses with an [invalid width](Self::invalid_access_widths) are not considered, as the positions an
    /// access may have depend on its width.*
    fn extraneous_access_positions(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Warning>> {
        self.iter_accesses().flat_map(move |accesses| {
            accesses
                .iter()
                .filter(move |access| word_size.is_multiple_of(*access.width))
                .filter(|access| access.position.is_some())
                .unique_by(|access| *access.width)
                .filter(move |access| {
                    let unpositioned = Access {
                        position: None,
                        ..**access
                    };

                    unpositioned.is_permitted_by(accesses, word_size)
                })
                .map(|access| {
                    let positions = accesses
                        .iter()
                        .filter(|other| *other.width == *access.width)
                        .filter_map(|other| other.position.as_ref());

                    diagnostic::extraneous_access_positions(*access.width, positions)
                })
        })
    }

    /// Validate that fields are not [inaccessible](crate::register#inaccessible-fields).
    ///
    /// *Note: Fields [exceeding the register](Self::exceeded_domains), or residing within a register with an
    /// [invalid](Access::is_valid) access, are not considered, as whether such a field is accessible depends on how the
    /// error is resolved.*
    fn inaccessible_fields(
        &self,
        word_size: WordSize,
    ) -> impl Iterator<Item = Diagnostic<Warning>> {
        self.iter_registers()
            .filter(move |&register| {
                self.accesses(register)
                    .all(|access| access.is_valid(word_size))
            })
            .flat_map(move |register| {
                self.fields(register)
                    .map(|field| &self[field])
                    .filter(move |field| word_size.domain().contains(*field.domain))
                    .filter(move |field| {
                        !self
                            .access_domains(register)
                            .any(|domain| domain.contains(*field.domain))
                    })
                    .map(move |field| {
                        diagnostic::inaccessible_field(
                            field,
                            &self[register],
                            self.accesses(register),
                        )
                    })
            })
    }

    /// Retrieve the field defining the provided schema. If the schema is not [inherent](crate::field#schema) or no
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

    /// An iterator visiting all [enumerated](crate::field#numericity) fields, register by register, in the order they
    /// were added, paired with the schema each field exposes.
    fn iter_enumerated_fields(&self) -> impl Iterator<Item = (&Field, SchemaId)> {
        self.iter_fields()
            .filter_map(|field| Some((field, *field.schema?)))
    }

    /// An iterator visiting all [store fields](crate::field#resets) defining a reset, register by register, in the
    /// order they were added, paired with the respective reset.
    fn iter_reset_values(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_fields()
            .filter(|field| field.access_modality.is_store())
            .filter_map(|field| Some((field, field.reset?)))
    }
}

/// Find the names given more than once among the provided names of siblings of the provided node kind.
fn duplicate_siblings<'a>(
    node: Node,
    names: impl IntoIterator<Item = &'a Spanned<Identifier>>,
) -> impl Iterator<Item = Diagnostic<Error>> {
    duplicates(names, |name| name.as_str())
        .map(move |(name, first)| diagnostic::duplicate(node, name, first.span))
}

/// Find the provided items whose key, as produced by the provided function, equals that of an earlier item, each paired
/// with the first item with the key.
fn duplicates<T: Copy, K: Eq + Hash>(
    items: impl IntoIterator<Item = T>,
    key: impl Fn(T) -> K,
) -> impl Iterator<Item = (T, T)> {
    let mut first = HashMap::new();

    items
        .into_iter()
        .filter_map(move |item| match first.entry(key(item)) {
            Entry::Occupied(entry) => Some((item, *entry.get())),
            Entry::Vacant(entry) => {
                entry.insert(item);
                None
            }
        })
}
