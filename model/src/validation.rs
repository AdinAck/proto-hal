//! The model components related to validating a [model](crate).
//!
//! # Tainting
//!
//! A check is *local* when its result depends only on the item it validates, such as whether an entitlement value
//! identifies a variant of the implicated field. A check is *non-local* when it searches for
//! [consistent](crate::entitlement#consistency) valuations, as the result of a search may depend on any entitlement
//! the search reaches.
//!
//! An entitlement is *erroneous* when it does not denote [states](crate::field#states) of the implicated field, which
//! local checks report. A field is *tainted* when the field, one of its states, or the enclosing peripheral imposes an
//! erroneous ontological, statewise, or hardware affordance entitlement, or when the field is
//! [entangled](crate::entitlement::graph#entanglement) with a tainted field through such an entitlement. Non-local
//! checks do not validate the spaces a tainted field imposes, or the patterns implicating a tainted field, as their
//! searches would depend on an erroneous entitlement, so their diagnostics appear once the erroneous entitlement is
//! corrected.

mod overlap;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry},
    ops::Range,
};

use ::diagnostic::{Diagnostic, Kind};
use derive_more::Deref;
use indexmap::IndexMap;
use itertools::Itertools;
use source::Spanned;

use crate::{
    Model, Node, WideWord, Word,
    diagnostic::{self, Structure, format_bits, format_bytes},
    entitlement::{
        Entitlement, ImposedSpace, Pattern, Space,
        algebra::{NormalPattern, NormalSpace},
        graph::EntitlementGraph,
        search,
    },
    field::{Field, FieldId, access_modality},
    peripheral::PeripheralId,
    register::RegisterId,
    schema::{AccessSpace, SchemaId},
    variant::VariantId,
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
    /// The map corresponding each store field to its [exhaustive space](search#exhaustive-spaces), if applicable.
    pub(crate) exhaustive_spaces: BTreeMap<FieldId, NormalSpace>,
    /// The map corresponding [existence conditions](crate::entitlement#ontological) to the [exhaustive spaces upon
    /// existence](search#exhaustive-spaces-upon-existence) of the fields sharing them.
    initial_exhaustive_spaces: IndexMap<NormalSpace, BTreeMap<FieldId, NormalSpace>>,
    /// The [tainted](self#tainting) fields of the model.
    tainted_fields: HashSet<FieldId>,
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
        let initial_exhaustive_spaces = Self::initial_exhaustive_spaces(model, &entitlement_graph);
        let tainted_fields = Self::taint(model, &entitlement_graph);

        Self {
            model,
            identified_variants,
            entitlement_graph,
            exhaustive_spaces,
            initial_exhaustive_spaces,
            tainted_fields,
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
            .chain(self.unidentified_resets())
            .chain(self.uninhabitable_resets())
            .chain(self.missing_resets())
            .chain(self.volatile_resets())
    }

    // TODO: warn of states a consistent valuation can assign, but no sequence of writes from the resets can reach, as
    //       an affordance entitlement space blocks each write leading to the state
    // TODO: warn of fields coerced into a single state, as each other state of the field cannot be inhabited
    /// Validate the [entitlements](crate::entitlement) imposed by peripherals, fields, and variants.
    fn entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.unidentified_entitlements()
            .chain(self.out_of_range_entitlements())
            .chain(self.unresolvable_entitlements())
            .chain(self.unpermitted_entitlement_spaces())
            .chain(self.foreign_statewise_variants())
            .chain(self.covered_patterns())
            .chain(self.extraneous_entitlements())
            .chain(self.unsatisfiable_spaces())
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

    /// Validate that resets are defined only by [store fields](crate::field#resets) that are not [volatile upon
    /// existence](crate::field#volatility-upon-existence).
    fn ignored_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_field_ids()
            .filter(|&field| {
                self[field].reset.is_some()
                    && (!self[field].access_modality.is_store()
                        || self.is_volatile_upon_existence(field) == Some(true))
            })
            .map(|field| diagnostic::ignored_reset(&self[field]))
    }

    /// Validate that the resets of [enumerated](crate::field#numericity) [store fields](crate::field#resets) identify a
    /// variant exposed by the defining field.
    fn unidentified_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_reset_values()
            .filter(move |(field, value)| {
                field.schema.is_some_and(|schema| {
                    !self.identified_variants.contains_key(&(*schema, **value))
                })
            })
            .map(|(field, value)| diagnostic::unidentified_reset(value, field))
    }

    /// Validate that [store fields](crate::field#resets) define a reset, unless the field is [volatile upon
    /// existence](crate::field#volatility-upon-existence), or volatile in one of its states.
    fn missing_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_field_ids()
            .filter(|&field| {
                self[field].access_modality.is_store()
                    && self[field].reset.is_none()
                    && self.is_volatile_upon_existence(field) == Some(false)
                    && !self
                        .searched_states(field, self.entitlement_graph.entitled_states(field))
                        .into_iter()
                        .any(|state| {
                            self.is_volatile_upon_existence_in(field, BTreeSet::from([state]))
                                == Some(true)
                        })
            })
            .map(|field| diagnostic::missing_reset(&self[field]))
    }

    /// Validate that [resets](crate::field#resets) are statically knowable, so a field is not
    /// [volatile](crate::entitlement#hardware-affordance) in its reset state. The resets of fields that are [volatile
    /// upon existence](crate::field#volatility-upon-existence) are [ignored](Self::ignored_resets) instead.
    fn volatile_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_field_ids()
            .filter(|&field| {
                self[field].reset.is_some_and(|reset| {
                    self[field].is_state(*reset, self)
                        && self.is_volatile_upon_existence(field) == Some(false)
                        && self.is_volatile_upon_existence_in(field, BTreeSet::from([*reset]))
                            == Some(true)
                })
            })
            .map(|field| diagnostic::volatile_reset(self, field))
    }

    /// Validate that the [reset](crate::field#resets) states of fields with a common
    /// [existence condition](crate::entitlement#ontological) can be inhabited simultaneously,
    /// irrespective of whether they are [statically knowable](Self::volatile_resets).
    fn uninhabitable_resets(&self) -> impl Iterator<Item = Diagnostic> {
        self.initial_exhaustive_spaces
            .iter()
            // resets including that of a tainted field depend on an erroneous entitlement, which the local checks
            // report, and fields whose existence condition cannot be satisfied are reported as unable to exist instead
            .filter(|(condition, resets)| {
                !resets
                    .keys()
                    .any(|field| self.tainted_fields.contains(field))
                    && condition.satisfiable(self)
            })
            .flat_map(|(condition, resets)| {
                self.contradicting_resets(condition, resets)
                    .into_iter()
                    .map(move |contradicting| (condition, contradicting))
            })
            .map(
                |(condition, contradicting)| match contradicting.keys().exactly_one() {
                    Ok(&field) => diagnostic::uninhabitable_reset(
                        self,
                        &self[field],
                        self.contradicting_ontological_spaces(field)
                            .unwrap_or_default(),
                    ),
                    Err(fields) => diagnostic::contradicting_resets(
                        self,
                        fields.copied(),
                        &self.contradicted_resets(condition, &contradicting),
                    ),
                },
            )
    }

    /// Validate that the entitlement values of [enumerated](crate::field#numericity) fields identify a variant exposed
    /// by the implicated field.
    fn unidentified_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitled_states()
            .filter(move |(field, value)| {
                field.schema.is_some_and(|schema| {
                    !self.identified_variants.contains_key(&(*schema, **value))
                })
            })
            .map(|(field, value)| diagnostic::unidentified_entitlement(value, field))
    }

    /// Validate that the entitlement values of [numeric](crate::field#numericity) fields are representable by the
    /// [domain](crate#domain) of the implicated field.
    fn out_of_range_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitled_states()
            .filter(|(field, value)| field.schema.is_none() && **value > field.domain.max_value())
            .map(|(field, value)| diagnostic::entitlement_out_of_range(value, field))
    }

    /// Validate that entitlements implicate [store fields](crate::field#resets), as fields with any other modality do
    /// not maintain state, and as such are not [resolvable](crate::field#resolvability).
    ///
    /// *Note: A store field inhabits a value rather than a state while the field is dynamic, so its states are not
    /// resolvable then either, which [`unsatisfiable_spaces`](Self::unsatisfiable_spaces) validates.*
    fn unresolvable_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitlements()
            .filter(|(_, field, _)| !field.access_modality.is_store())
            .map(|(imposed, field, entitlement)| {
                diagnostic::unresolvable_entitlement(self, imposed, field, entitlement)
            })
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
                .filter(move |&(&variant, ..)| field.is_foreign(variant, self))
                .map(move |(&variant, space)| {
                    diagnostic::foreign_statewise_variant(&self[variant], space, field)
                })
        })
    }

    /// Validate that the patterns of entitlement spaces are not [covered](crate::entitlement#covering) by another
    /// pattern of the same space.
    fn covered_patterns(&self) -> impl Iterator<Item = Diagnostic> {
        self.iter_entitlement_spaces()
            .flat_map(move |(imposed, space)| {
                space.coverage().filter_map(move |(pattern, covering)| {
                    Some(diagnostic::covered_pattern(
                        self, imposed, pattern, covering?,
                    ))
                })
            })
    }

    /// Validate that the entitlements of entitlement spaces are not
    /// [extraneous](crate::entitlement#extraneous-entitlements).
    ///
    /// *Note: The entitlements of [covered](crate::entitlement#covering) patterns are not validated, as the entire
    /// pattern is reported instead.*
    fn extraneous_entitlements(&self) -> impl Iterator<Item = Diagnostic> {
        let spaces = self
            .iter_entitlement_spaces()
            .filter(|(.., space)| !space.is_erroneous(self));

        let uncovered_patterns = spaces.flat_map(|(imposed, space)| {
            space
                .coverage()
                .filter(|(.., covering)| covering.is_none())
                .map(move |(pattern, ..)| (imposed, space, pattern))
        });

        let extraneous = uncovered_patterns.flat_map(move |(imposed, space, pattern)| {
            pattern
                .entitlements
                .iter()
                .filter(move |&(&field, ..)| self.is_extraneous(field, pattern, space))
                .map(move |(&field, entitlement)| (imposed, &self[field], entitlement))
        });

        extraneous.map(|(imposed, field, entitlement)| {
            diagnostic::extraneous_entitlement(self, imposed, field, entitlement)
        })
    }

    /// Validate that the patterns of entitlement spaces can be satisfied where the spaces apply, and that entitlements
    /// constraining software can be satisfied by [states](crate::field#states), rather than only by the values of
    /// dynamic fields.
    ///
    /// Validation of the items an unsatisfiable space renders unavailable is skipped, namely the fields of a peripheral
    /// that cannot exist, and the other spaces of a field that cannot exist. Validation of spaces imposed by
    /// [tainted](Self::tainted_fields) fields is skipped as well.
    fn unsatisfiable_spaces(&self) -> Vec<Diagnostic> {
        use ImposedSpace::*;

        let graph = &self.entitlement_graph;
        let tainted = &self.tainted_fields;
        let mut diagnostics = Vec::new();

        for peripheral in self.peripherals() {
            if let Some(space) = &self[peripheral].ontological_entitlements
                && !self.validate_space(
                    PeripheralOntological(&self[peripheral]),
                    space,
                    &NormalSpace::tautology(),
                    &mut diagnostics,
                )
            {
                // the fields of a peripheral that cannot exist cannot exist either, so they are not validated, as the
                // diagnostic for the peripheral covers them
                continue;
            }

            let peripheral_existence = graph
                .peripheral_ontological
                .imposed(peripheral)
                .cloned()
                .unwrap_or_else(NormalSpace::tautology);

            for field in self
                .registers(peripheral)
                .flat_map(|register| self.fields(register))
            {
                // the spaces of a tainted field are not validated, as their searches would depend on an erroneous
                // entitlement, which the local checks report
                if tainted.contains(&field) {
                    continue;
                }

                let node = &self[field];

                if let Some(space) = &node.ontological_entitlements
                    && !self.validate_space(
                        FieldOntological(node),
                        space,
                        &peripheral_existence,
                        &mut diagnostics,
                    )
                {
                    // the other spaces of a field that cannot exist have no effect, so they are not validated, as the
                    // diagnostic for the field covers them
                    continue;
                }

                let existence = graph.existence_condition(field);

                // an affordance space imposed by a field with modality `read` has no effect, and the local checks
                // report it
                if let Some(space) = &node.affordance_entitlements
                    && *node.access_modality != access_modality::Read
                {
                    self.validate_space(Affordance(node), space, &existence, &mut diagnostics);
                }

                // a hardware affordance space imposed by a field without modality `volatile store` has no effect, and
                // the local checks report it
                if let Some(space) = &node.hardware_affordance_entitlements
                    && *node.access_modality == access_modality::VolatileStore
                {
                    self.validate_space(
                        HardwareAffordance(node),
                        space,
                        &existence,
                        &mut diagnostics,
                    );
                }

                for (&variant, space) in &node.statewise_entitlements {
                    // the statewise space of a foreign variant has no effect, as the field cannot inhabit the variant,
                    // and the local checks report the variant
                    if node.is_foreign(variant, self) {
                        continue;
                    }

                    let discriminant = *self[variant].discriminant;
                    // the statewise space applies only while the field inhabits the imposing state
                    let inhabitation = NormalSpace::new(NormalPattern::entitling(
                        field,
                        BTreeSet::from([discriminant]),
                    ));

                    let mut found = Vec::new();
                    self.validate_space(
                        Statewise(node, &self[variant]),
                        space,
                        &inhabitation,
                        &mut found,
                    );

                    // note: a reset state that cannot be inhabited is reported by the reset checks instead
                    if node.reset.is_some_and(|reset| *reset == discriminant) {
                        found.retain(|diagnostic| {
                            diagnostic.id.code != Structure::UninhabitableState.code()
                        });
                    }

                    diagnostics.extend(found);
                }
            }
        }

        diagnostics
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

    /// Validate that siblings are *disjoint* (occupy no common region simultaneously). (*See
    /// [superpositioning](crate::field#superpositioning)*)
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

        let field_overlaps = self.iter_registers().flat_map(move |register| {
            let fields = self.fields(register).map(|field| {
                let domain = *self[field].domain;

                // invariant: bit indices are at most `u8::MAX`, so the exclusive end fits in a wide word
                overlap::Sibling {
                    handle: field,
                    range: WideWord::from(domain.lsb())..WideWord::from(domain.msb()) + 1,
                }
            });

            overlap::shared_regions(fields).filter_map(move |region| {
                let mut coexisting = region
                    .occupants
                    .iter()
                    .array_combinations()
                    .filter(|&[&field, &other]| !self.are_superpositioned(field, other))
                    .peekable();

                coexisting.peek()?;

                let intersecting = coexisting.any(|[&field, &other]| {
                    self[field].ontological_entitlements.is_some()
                        && self[other].ontological_entitlements.is_some()
                });

                Some(diagnostic::field_overlap(
                    region.occupants.iter().map(|&field| &self[field]),
                    format_bits(&region.range),
                    intersecting,
                ))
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

    /// Derive the [exhaustive spaces upon existence](search#exhaustive-spaces-upon-existence) from the provided
    /// entitlement graph of the provided model, producing the map corresponding [existence
    /// conditions](crate::entitlement#ontological) to the spaces of the fields sharing them.
    ///
    /// *Note: Resets that are not [states](crate::field#states) of their fields are omitted, as the
    /// [local](self#tainting) checks report them.*
    fn initial_exhaustive_spaces(
        model: &Model,
        graph: &EntitlementGraph,
    ) -> IndexMap<NormalSpace, BTreeMap<FieldId, NormalSpace>> {
        let mut spaces = IndexMap::<_, BTreeMap<_, _>>::new();

        for (field, node) in model.fields.iter_enumerated() {
            if let Some(reset) = node.field.reset
                && node.field.is_state(*reset, model)
            {
                spaces
                    .entry(graph.existence_condition(field))
                    .or_default()
                    .insert(
                        field,
                        NormalSpace::new(NormalPattern::entitling(field, BTreeSet::from([*reset]))),
                    );
            }
        }

        spaces
    }

    /// Determine the [tainted](self#tainting) fields of the provided model, given its entitlement graph.
    fn taint(model: &Model, graph: &EntitlementGraph) -> HashSet<FieldId> {
        let mut tainted = HashSet::new();

        // 1. the fields an erroneous entitlement bears on, through the field, its states, or the enclosing peripheral
        for peripheral in model.peripherals() {
            let erroneous_peripheral = model[peripheral]
                .ontological_entitlements
                .as_ref()
                .is_some_and(|space| space.is_erroneous(model));

            for field in model
                .registers(peripheral)
                .flat_map(|register| model.fields(register))
            {
                let node = &model[field];

                let erroneous = erroneous_peripheral
                    || node
                        .ontological_entitlements
                        .iter()
                        .chain(
                            node.hardware_affordance_entitlements.iter().filter(|_| {
                                *node.access_modality == access_modality::VolatileStore
                            }),
                        )
                        .chain(
                            node.schema
                                .iter()
                                .flat_map(|schema| model.agnostic_variants(**schema))
                                .filter_map(|variant| node.statewise_entitlements.get(&variant)),
                        )
                        .any(|space| space.is_erroneous(model));

                if erroneous {
                    tainted.insert(field);
                }
            }
        }

        // 2. the fields entangled with them
        let mut unvisited = tainted.iter().copied().collect::<Vec<_>>();

        while let Some(field) = unvisited.pop() {
            let statewise = model[field]
                .schema
                .iter()
                .flat_map(|schema| model.agnostic_variants(**schema))
                .filter_map(|variant| graph.statewise.imposed((field, variant)))
                .flat_map(NormalSpace::patterns)
                .flat_map(NormalPattern::fields)
                .collect::<Vec<_>>();

            for other in graph
                .imposing_fields(field)
                .chain(graph.determinant_fields(field))
                .chain(statewise)
            {
                if tainted.insert(other) {
                    unvisited.push(other);
                }
            }
        }

        tainted
    }

    /// Validate that the patterns of the provided space can be satisfied together with the provided context, adding the
    /// diagnostics to be emitted to the provided diagnostics, producing whether any pattern of the space can be
    /// satisfied.
    ///
    /// *Note: A pattern containing an [erroneous](self#tainting) entitlement, or implicating a
    /// [tainted](self#tainting) field, is considered satisfiable, as its search would depend on an entitlement
    /// validation reports instead.*
    fn validate_space(
        &self,
        imposed: ImposedSpace,
        space: &Spanned<Space>,
        context: &NormalSpace,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let constrains_software = !matches!(imposed, ImposedSpace::HardwareAffordance(..));

        let unsatisfiable = space
            .patterns
            .iter()
            .filter(|pattern| !pattern.is_erroneous(self))
            .filter(|pattern| {
                pattern
                    .entitlements
                    .keys()
                    .all(|field| !self.tainted_fields.contains(field))
            })
            .filter(|pattern| {
                let query = NormalSpace::new([NormalPattern::from(&***pattern)]);

                if constrains_software {
                    query.contradicts(context, self)
                } else {
                    !context.satisfiable_while([&query], self)
                }
            })
            .collect::<Vec<_>>();

        let satisfiable = unsatisfiable.len() < space.patterns.len();

        // 1. report the entitlements only a dynamic field can satisfy
        let mut unexplained = Vec::new();

        for pattern in unsatisfiable {
            let unresolvable = if constrains_software {
                self.dynamic_entitlements(pattern)
            } else {
                Vec::new()
            };

            if unresolvable.is_empty() {
                unexplained.push(pattern);
            }

            diagnostics.extend(unresolvable.into_iter().map(|(field, entitlement)| {
                diagnostic::unresolvable_entitlement(self, imposed, field, entitlement)
            }));
        }

        // 2. report the remaining patterns, or the space when it contains only those
        if unexplained.len() == space.patterns.len() {
            diagnostics.push(diagnostic::unsatisfiable_space(imposed, space));
        } else {
            diagnostics.extend(
                unexplained
                    .into_iter()
                    .map(|pattern| diagnostic::unsatisfiable_pattern(self, imposed, pattern)),
            );
        }

        satisfiable
    }

    /// Find the entitlements of the provided unsatisfiable pattern that can be satisfied only while the implicated
    /// field is [dynamic](crate::field#dynamic), producing each with that field.
    fn dynamic_entitlements<'a>(
        &'a self,
        pattern: &'a Pattern,
    ) -> Vec<(&'a Field, &'a Spanned<Entitlement>)> {
        let query = NormalPattern::from(pattern);

        // 1. dynamic fields can satisfy the pattern
        if !NormalSpace::tautology().satisfiable_while([&NormalSpace::new([query.clone()])], self) {
            return Vec::new();
        }

        // 2. a static field cannot satisfy the entitlement, even while dynamic fields satisfy the others
        pattern
            .entitlements
            .iter()
            .filter(|&(&field, ..)| {
                let entitlement = query.filter_fields(|implicated| implicated == field);
                let others = query.filter_fields(|implicated| implicated != field);

                !NormalSpace::new([entitlement])
                    .satisfiable_while([&NormalSpace::new([others])], self)
            })
            .map(|(&field, entitlement)| (&self[field], entitlement))
            .collect()
    }

    /// Determine whether the entitlement of the provided pattern implicating the provided field is
    /// [extraneous](crate::entitlement#extraneous-entitlements) to the provided space or not.
    fn is_extraneous(&self, field: FieldId, pattern: &Pattern, space: &Space) -> bool {
        if self[field].states(self).nth(1).is_none() {
            // a field with a single state cannot represent an extraneous entitlement
            return false;
        }

        let pattern = NormalPattern::from(pattern);
        let space = NormalSpace::from(space);

        // 1. the states to check are those the pattern does not entitle
        let mut others = self
            .searched_states(field, space.entitled_states(field).collect())
            .into_iter()
            .filter(|&state| !pattern.entitles(field, state));

        // 2. the space is satisfied by each of those states, while the other entitlements of the pattern are satisfied
        let rest = pattern.filter_fields(|implicated| implicated != field);

        others.all(|state| {
            rest.minterms().all(|mut valuation| {
                valuation.assign(field, state);
                space.satisfied_by(&valuation)
            })
        })
    }

    /// Find the resets that cannot be inhabited simultaneously upon the satisfaction of the provided satisfiable
    /// [existence condition](crate::entitlement#ontological), given the resets of the fields sharing it. Each produced
    /// group is *minimal*, where the resets of the group could be inhabited simultaneously if any one of them were
    /// removed. No reset belongs to more than one group.
    fn contradicting_resets<'a>(
        &'a self,
        condition: &'a NormalSpace,
        resets: &'a BTreeMap<FieldId, NormalSpace>,
    ) -> Vec<BTreeMap<FieldId, &'a NormalSpace>> {
        let mut groups = Vec::new();
        let mut remaining = resets
            .iter()
            .map(|(&field, reset)| (field, reset))
            .collect::<Vec<_>>();

        while !condition.satisfiable_while(remaining.iter().map(|&(.., reset)| reset), self) {
            let mut group = BTreeMap::new();
            let mut candidates = remaining.clone();

            while condition.satisfiable_while(group.values().copied(), self) {
                // 1. find the shortest prefix of the candidates that contradicts the group. a binary search suffices,
                //    as each longer prefix contradicts the group as well
                let lengths = (0..candidates.len()).collect::<Vec<_>>();
                let length = lengths.partition_point(|&length| {
                    let prefix = candidates[..length].iter().map(|&(.., reset)| reset);

                    condition.satisfiable_while(prefix.chain(group.values().copied()), self)
                });

                // 2. the last reset of the prefix belongs to the group, as the prefix does not contradict the group
                //    without it
                candidates.truncate(length);
                group.extend(candidates.pop());
            }

            remaining.retain(|(field, ..)| !group.contains_key(field));
            groups.push(group);
        }

        groups
    }

    /// Of the provided [contradicting resets](Self::contradicting_resets) of fields with the provided [existence
    /// condition](crate::entitlement#ontological), find the fields whose reset state imposes a
    /// [statewise](crate::entitlement#statewise) entitlement space that the other resets contradict.
    fn contradicted_resets(
        &self,
        condition: &NormalSpace,
        resets: &BTreeMap<FieldId, &NormalSpace>,
    ) -> Vec<FieldId> {
        resets
            .keys()
            .copied()
            .filter(|&field| {
                let Some(statewise) = self.satisfiable_reset_space(field) else {
                    return false;
                };

                let context = condition.intersection(statewise);
                let others = resets
                    .iter()
                    .filter(|&(&other, ..)| other != field)
                    .map(|(.., &reset)| reset);

                !context.satisfiable_while(others, self)
            })
            .collect()
    }

    /// Of the [ontological](crate::entitlement#ontological) entitlement spaces imposed by the provided field and the
    /// enclosing peripheral, find the smallest combination contradicting the
    /// [statewise](crate::entitlement#statewise) entitlement space of the reset state of the field. If the reset state
    /// imposes no satisfiable statewise entitlement space, or no combination contradicts the space, returns `None`.
    fn contradicting_ontological_spaces(
        &self,
        field: FieldId,
    ) -> Option<Vec<(ImposedSpace<'_>, &Spanned<Space>)>> {
        let statewise = self.satisfiable_reset_space(field)?;
        let peripheral = &self[self.parent(self.parent(field))];
        let field = &self[field];

        [
            (
                ImposedSpace::PeripheralOntological(peripheral),
                &peripheral.ontological_entitlements,
            ),
            (
                ImposedSpace::FieldOntological(field),
                &field.ontological_entitlements,
            ),
        ]
        .into_iter()
        .filter_map(|(imposed, space)| Some((imposed, space.as_ref()?)))
        .powerset() // visits the smallest combinations first
        .find(|spaces| {
            let combined = spaces
                .iter()
                .fold(statewise.clone(), |combined, (.., space)| {
                    combined.intersection(&NormalSpace::from(&***space))
                });

            !combined.satisfiable(self)
        })
    }

    /// The [statewise](crate::entitlement#statewise) entitlement space imposed by the reset state of the provided
    /// field. If the reset state imposes no such space, or the space cannot be satisfied, returns `None`.
    fn satisfiable_reset_space(&self, field: FieldId) -> Option<&NormalSpace> {
        let node = &self[field];
        let variant = node.identified_variant(*node.reset?, self)?;

        self.entitlement_graph
            .statewise
            .imposed((field, variant))
            .filter(|space| space.satisfiable(self))
    }

    /// Considering all states of the provided field, determine whether the field is [volatile upon
    /// existence](crate::field#volatility-upon-existence) or not. If this cannot be determined, returns `None`. (*See
    /// [`is_volatile_upon_existence_in`](Self::is_volatile_upon_existence_in)*)
    pub(crate) fn is_volatile_upon_existence(&self, field: FieldId) -> Option<bool> {
        self.is_volatile_upon_existence_in(
            field,
            self.searched_states(field, self.entitlement_graph.entitled_states(field)),
        )
    }

    /// Determine whether or not the provided field is [volatile upon existence](crate::field#volatility-upon-existence)
    /// in *all* of the provided states that it can initially inhabit. If the field imposes hardware affordance
    /// entitlements but is [tainted](self#tainting), returns `None`, as the search would depend on an erroneous
    /// entitlement. If the field cannot initially inhabit any of the states, such as when the resets of the fields
    /// sharing its existence condition contradict that condition, returns `None`.
    fn is_volatile_upon_existence_in(
        &self,
        field: FieldId,
        states: BTreeSet<Word>,
    ) -> Option<bool> {
        // note: a field is always volatile when the field *can* come into existence, and *only* when volatile. a search
        //       determines only what is possible, so "only when volatile" is established by finding no way for the
        //       field to come into existence static

        let graph = &self.entitlement_graph;

        let Some(hardware_affordance) = graph.hardware_affordance.imposed(field) else {
            return Some(false);
        };

        if self.tainted_fields.contains(&field) {
            return None;
        }

        // 1. the states fields may initially inhabit, where the provided field may initially inhabit any one of the
        //    provided states instead of its reset
        let condition = graph.existence_condition(field);
        let inhabitation = NormalSpace::new(NormalPattern::entitling(field, states));
        let initial_states = self
            .initial_exhaustive_spaces
            .get(&condition)
            .into_iter()
            .flatten()
            .map(|(&field, space)| (field, space))
            .chain([(field, &inhabitation)])
            .collect::<BTreeMap<_, _>>();

        // 2. whether the field can come into existence static, or otherwise volatile, or not at all
        let can_be_static = condition
            .intersection(&inhabitation)
            .satisfiable_upon_existence([], &initial_states, self);
        let can_be_volatile = condition.satisfiable_upon_existence(
            [&inhabitation.intersection(hardware_affordance)],
            &initial_states,
            self,
        );

        match (can_be_static, can_be_volatile) {
            (true, ..) => Some(false),
            (false, true) => Some(true),
            (false, false) => None,
        }
    }

    /// The states of the provided field to consider when searching for any state with a particular property, where the
    /// provided states are those entitled by the entitlements the property depends on. A numeric field may have too
    /// many states to search, but the states that are not entitled all affect a search identically, so only the first
    /// of them is included.
    fn searched_states(&self, field: FieldId, entitled: BTreeSet<Word>) -> BTreeSet<Word> {
        match self[field].schema {
            Some(..) => self[field].states(self).collect(),
            None => {
                let unentitled = self[field]
                    .states(self)
                    .find(|state| !entitled.contains(state));

                entitled.into_iter().chain(unentitled).collect()
            }
        }
    }

    /// Determine whether the provided fields are [superpositioned](crate::field#superpositioning) or not.
    fn are_superpositioned(&self, field: FieldId, other: FieldId) -> bool {
        let graph = &self.entitlement_graph;

        // the existence condition of a tainted field depends on an erroneous entitlement, which the local checks
        // report, so the overlaps of a tainted field are not validated
        self.tainted_fields.contains(&field)
            || self.tainted_fields.contains(&other)
            || graph
                .existence_condition(field)
                .contradicts(&graph.existence_condition(other), self)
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

    /// An iterator visiting all states entitled by the [entitlements](Self::iter_entitlements), each paired with the
    /// implicated field, in the same order.
    fn iter_entitled_states(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_entitlements()
            .flat_map(|(_, field, entitlement)| {
                entitlement.states().map(move |state| (field, state))
            })
    }

    /// An iterator visiting all entitlements contained by the patterns of the
    /// [entitlement spaces](Self::iter_entitlement_spaces), each with the imposed space containing the entitlement and
    /// the implicated field, in the same order.
    fn iter_entitlements(
        &self,
    ) -> impl Iterator<Item = (ImposedSpace<'_>, &Field, &Spanned<Entitlement>)> {
        self.iter_entitlement_spaces()
            .flat_map(|(imposed, space)| {
                space.patterns.iter().map(move |pattern| (imposed, pattern))
            })
            .flat_map(move |(imposed, pattern)| {
                pattern
                    .entitlements
                    .iter()
                    .map(move |(&field, entitlement)| (imposed, &self[field], entitlement))
            })
    }

    /// An iterator visiting all entitlement spaces imposed by peripherals, then those imposed by fields and by variants
    /// within fields, grouped by item in the order the items were added, each paired with its kind and imposing item.
    fn iter_entitlement_spaces(&self) -> impl Iterator<Item = (ImposedSpace<'_>, &Spanned<Space>)> {
        use ImposedSpace::*;

        let peripherals = self.peripherals().filter_map(|peripheral| {
            let node = &self[peripheral];

            Some((
                PeripheralOntological(node),
                node.ontological_entitlements.as_ref()?,
            ))
        });

        let fields = self.iter_fields().flat_map(move |field| {
            let ontological = field.ontological_entitlements.iter();
            let affordance = field.affordance_entitlements.iter();
            let hardware_affordance = field.hardware_affordance_entitlements.iter();
            let statewise = field.statewise_entitlements.iter();

            ontological
                .map(move |space| (FieldOntological(field), space))
                .chain(affordance.map(move |space| (Affordance(field), space)))
                .chain(hardware_affordance.map(move |space| (HardwareAffordance(field), space)))
                .chain(
                    statewise
                        .map(move |(&variant, space)| (Statewise(field, &self[variant]), space)),
                )
        });

        peripherals.chain(fields)
    }

    /// An iterator visiting all [store fields](crate::field#resets) defining a reset, register by register, in the
    /// order they were added, paired with the respective reset.
    fn iter_reset_values(&self) -> impl Iterator<Item = (&Field, Spanned<Word>)> {
        self.iter_fields()
            .filter(|field| field.access_modality.is_store())
            .filter_map(|field| Some((field, field.reset?)))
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

    /// An iterator visiting the handles of all fields, register by register, in the order they were added.
    fn iter_field_ids(&self) -> impl Iterator<Item = FieldId> {
        self.iter_registers()
            .flat_map(|register| self.fields(register))
    }

    // model sweeps
    // note: not to be confused with *queries* which are located in the crate root

    /// An iterator visiting all registers, peripheral by peripheral, in the order they were added.
    fn iter_registers(&self) -> impl Iterator<Item = RegisterId> {
        self.peripherals()
            .flat_map(|peripheral| self.registers(peripheral))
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
        register::{Register, RegisterId},
        tests::{
            enumerated_field, field, pattern, peripheral, register, requires, schema, spanned,
            store_field, variant,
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
                (
                    Severity::Warning,
                    Structure::IgnoredReset.code(),
                    "reset of field `bang` with modality `volatile store` is ignored",
                ),
            ],
            found: diagnostics
                .iter()
                .map(|diagnostic| (diagnostic.id.severity, diagnostic.id.code, diagnostic.message.as_str()))
                .collect::<Vec<_>>(),
            "expected a warning to be emitted for the resets of fields `foo`, `bar`, and `baz`, which are not store \
             fields, and of field `bang`, which hardware may always write to, and none for the store field `qux`",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "resets are a property of fields with modality `store` or `volatile store`",
                "fields with modality `volatile store` are always volatile when hardware affordance entitlements are \
                 omitted, so the initial value is not statically knowable",
            ],
            found: diagnostics[3].notes.iter().map(String::as_str).collect::<Vec<_>>(),
            "expected the diagnostic for the reset of `bang` to note why the reset of a field with modality `volatile \
             store` is ignored",
        );
    }

    #[test]
    fn unidentified_resets() {
        use access_modality::*;

        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_schema(schema(Some("s")));
        model.add_variant(s, variant("A", 0));
        model.add_variant(s, variant("B", 1));

        for (name, modality, bit, schema, reset) in [
            ("foo", Store, 0, Some(s), 0x2),
            ("bar", Store, 2, Some(s), 0x1),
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
                    Structure::UnidentifiedReset.code(),
                    "reset `0x2` has no corresponding variant exposed by field `foo`",
                ),
                (
                    Structure::UnidentifiedReset.code(),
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
    fn unidentified_resets_across_schemas() {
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
                Structure::UnidentifiedReset.code(),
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
                vec![(Structure::MissingReset.code(), "field `baz` with modality `store` has no reset")],
                vec![
                    "resets define the statically known initial state of fields with modality `store`, which is required",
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
            "expected a diagnostic to be emitted for the store field `baz` without a reset, and none for the store \
             field `bang` defining a reset, the field `qux`, which hardware may always write to, or the field `boom` \
             with modality `read`",
        );
    }

    #[test]
    fn unidentified_entitlements() {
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
                    Structure::UnidentifiedEntitlement.code(),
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
                    Structure::UnidentifiedReset.code(),
                    "reset `0x2` has no corresponding variant exposed by field `qux`",
                ),
                (
                    Structure::UnidentifiedEntitlement.code(),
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
            ("baz", Write, 2, None),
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
                    (baz, &[0x0, 0x1]),
                    (qux, &[0x0]),
                ])),
                ..field("bang", (4, 4), None)
            },
        );

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    "state `0x0`, required by ontological entitlement `foo.0x0` imposed by field `bang`, is unresolvable",
                    vec!["fields with modality `read` do not maintain state"],
                ),
                (
                    "states `0x0` and `0x1`, required by ontological entitlement `baz.{0x0, 0x1}` imposed by field \
                     `bang`, are unresolvable",
                    vec!["fields with modality `write` do not maintain state"],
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
                reset: Some(spanned(0x1)),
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

    /// In this model, with three entitlements, a pattern of each ontological entitlement space is covered by another
    /// pattern of the space, demonstrating that validation reports a covered pattern whether the covering pattern
    /// implicates fewer fields, entitles more states, or is equal.
    ///
    /// ```text
    /// field foo --(1)--> qux.A | qux.A & bang.B
    /// field bar --(2)--> qux.A | qux.{A, B}
    /// field baz --(3)--> qux.A | qux.A
    /// ```
    #[test]
    fn covered_patterns() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B", "C"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[foo].ontological_entitlements = Some(spanned(Space {
            patterns: vec![
                spanned(pattern(&[(qux, &[a])])),
                spanned(pattern(&[(qux, &[a]), (bang, &[b])])),
            ],
        }));
        model[bar].ontological_entitlements = Some(requires([[(qux, &[a])], [(qux, &[a, b])]]));
        model[baz].ontological_entitlements = Some(requires([[(qux, &[a])], [(qux, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::CoveredPattern.code(),
                    "ontological pattern `qux.A & bang.B` imposed by field `foo` is covered by pattern `qux.A`",
                ),
                (
                    Structure::CoveredPattern.code(),
                    "ontological pattern `qux.A` imposed by field `bar` is covered by pattern `qux.{A, B}`",
                ),
                (
                    Structure::CoveredPattern.code(),
                    "ontological pattern `qux.A` imposed by field `baz` is covered by pattern `qux.A`",
                ),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `qux.A & bang.B` of (1), as `qux.A` implicates fewer fields, for \
             `qux.A` of (2), as `qux.{{A, B}}` entitles more states, and for only one of the equal patterns of (3)",
        );
    }

    /// In this model, with four entitlements, `qux` and `bang` each have the states `A` and `B`, demonstrating that
    /// validation reports each entitlement whose space is satisfied whichever state the implicated field inhabits.
    ///
    /// ```text
    /// field foo  --(1)--> qux.{A, B} & bang.A
    /// field bar  --(2)--> qux.A & bang.A | qux.B & bang.A
    /// field baz  --(3)--> qux.A | qux.B & bang.A
    /// field boom --(4)--> qux.A & bang.A | qux.B & bang.B
    /// ```
    #[test]
    fn extraneous_entitlements() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (boom, ..) = enumerated_field(&mut model, r, "boom", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(qux, &[a, b]), (bang, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([
            [(qux, &[a]), (bang, &[a])],
            [(qux, &[b]), (bang, &[a])],
        ]));
        model[baz].ontological_entitlements = Some(spanned(Space {
            patterns: vec![
                spanned(pattern(&[(qux, &[a])])),
                spanned(pattern(&[(qux, &[b]), (bang, &[a])])),
            ],
        }));
        model[boom].ontological_entitlements = Some(requires([
            [(qux, &[a]), (bang, &[a])],
            [(qux, &[b]), (bang, &[b])],
        ]));

        let extraneous = Structure::ExtraneousEntitlement.code();

        similar_asserts::assert_eq!(
            expected: vec![
                (extraneous, "ontological entitlement `qux.{A, B}` imposed by field `foo` is extraneous"),
                (extraneous, "ontological entitlement `qux.A` imposed by field `bar` is extraneous"),
                (extraneous, "ontological entitlement `qux.B` imposed by field `bar` is extraneous"),
                (extraneous, "ontological entitlement `qux.B` imposed by field `baz` is extraneous"),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `qux` of (1), which entitles both of its \
             states, for both entitlements to `qux` of (2), as each pattern entitles the state the other does \
             not, for `qux.B` of (3), as `qux.A` satisfies the space as well, and for no entitlements of (4)",
        );
    }

    /// In this model, with one entitlement, `bar` has the single state `A`, demonstrating that validation does not
    /// report the entitlements to a field with no other states.
    ///
    /// ```text
    /// field foo --(1)--> bar.A
    /// ```
    #[test]
    fn single_state_entitlements() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for the entitlement to `bar.A`, as `bar` has no other states",
        );
    }

    /// In this model, with one entitlement, no variant of `bar` identifies the value `0x7`, demonstrating that
    /// validation does not report the extraneous entitlements of a space containing an erroneous entitlement.
    ///
    /// ```text
    /// field foo --(1)--> bar.{A, B} | bar.0x7
    /// ```
    #[test]
    fn erroneous_entitlements() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[a, b])], [(bar, &[0x7])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for `bar.{{A, B}}`, \
             as both are contained by the same space",
        );
    }

    /// In this model, with two entitlements, the numeric field `baz` has the states `0` to `3`, demonstrating that
    /// validation considers the values of a numeric field that no pattern entitles.
    ///
    /// ```text
    /// field foo --(1)--> baz.{0, 1} | baz.{2, 3}
    /// field bar --(2)--> baz.{0, 1} | baz.2
    /// ```
    #[test]
    fn extraneous_numeric_entitlements() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_register(p, register("s", 0x4));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let baz = model.add_field(
            s,
            Field {
                reset: Some(spanned(0)),
                access_modality: spanned(access_modality::Store),
                ..field("baz", (1, 0), None)
            },
        );

        model[foo].ontological_entitlements = Some(requires([[(baz, &[0, 1])], [(baz, &[2, 3])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[0, 1])], [(baz, &[2])]]));

        let extraneous = Structure::ExtraneousEntitlement.code();

        similar_asserts::assert_eq!(
            expected: vec![
                (extraneous, "ontological entitlement `baz.{0x0, 0x1}` imposed by field `foo` is extraneous"),
                (extraneous, "ontological entitlement `baz.{0x2, 0x3}` imposed by field `foo` is extraneous"),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for both entitlements of (1), and none for those of (2), as \
             `baz.0x3` does not satisfy the space",
        );
    }

    /// In this model, with one entitlement, the affordance entitlement space of `foo` entitles only one state of
    /// numeric field `bar`, demonstrating that no extraneous entitlement warning is emitted for an affordance
    /// entitlement that other states of the implicated field do not satisfy.
    ///
    /// ```text
    /// write foo --(1)--> bar.0x0
    /// ```
    #[test]
    fn numeric_affordance_entitlement() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_register(p, register("s", 0x4));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let bar = model.add_field(
            s,
            Field {
                reset: Some(spanned(0)),
                access_modality: spanned(access_modality::Store),
                ..field("bar", (1, 0), None)
            },
        );

        model[foo].affordance_entitlements = Some(requires([[(bar, &[0])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(diagnostic::Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for (1), as the other states of `bar` do not satisfy the space",
        );
    }

    /// In this model, with two entitlements, `foo.A` requires `bar.A`, so the pattern `foo.A & bar.B` of the
    /// ontological entitlement space of `baz` cannot be satisfied, while its pattern `qux.A` can, demonstrating that
    /// validation reports each pattern that cannot be satisfied where its space applies.
    ///
    /// ```text
    /// foo.A     --(1)--> bar.A
    /// field baz --(2)--> foo.A & bar.B | qux.A
    /// ```
    #[test]
    fn unsatisfiable_patterns() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));
        model[baz].ontological_entitlements = Some(spanned(Space {
            patterns: vec![
                spanned(pattern(&[(foo, &[a]), (bar, &[b])])),
                spanned(pattern(&[(qux, &[a])])),
            ],
        }));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnsatisfiablePattern.code(),
                "ontological pattern `foo.A & bar.B` imposed by field `baz` cannot be satisfied",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the pattern `foo.A & bar.B`, as (1) requires `bar.A`, and none \
             for `qux.A`",
        );
    }

    /// In this model, with four entitlements, the only pattern of the ontological entitlement spaces of field `baz`
    /// and of peripheral `q` cannot be satisfied, demonstrating that validation reports what the imposing item cannot
    /// do in place of its patterns, and does not validate the fields of a peripheral that cannot exist.
    ///
    /// ```text
    /// foo.A        --(1)--> bar.A
    /// field baz    --(2)--> foo.A & bar.B
    /// peripheral q --(3)--> foo.A & bar.B
    /// field qux    --(4)--> foo.A & bar.B
    /// ```
    ///
    /// The peripheral `q` encloses `qux`.
    #[test]
    fn unrealizable_items() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let q = model.add_peripheral(peripheral("q", 0x4));
        let s = model.add_register(q, register("s", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, s, "qux", ["A", "B"]);

        let unsatisfiable = || requires([[(foo, &[a]), (bar, &[b])]]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));
        model[baz].ontological_entitlements = Some(unsatisfiable());
        model[q].ontological_entitlements = Some(unsatisfiable());
        model[qux].ontological_entitlements = Some(unsatisfiable());

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::UnrealizableItem.code(), "field `baz` cannot exist"),
                (Structure::UnrealizableItem.code(), "peripheral `q` cannot exist"),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `baz` and `q`, as (1) prevents (2) and (3) from being satisfied, \
             and none for `qux`, which `q` encloses",
        );
    }

    /// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.A`, while `foo.B` requires
    /// `bar.B`, demonstrating that validation reports a state whose statewise entitlement space cannot be satisfied
    /// together with the state.
    ///
    /// ```text
    /// field foo --(1)--> bar.A
    /// foo.B     --(2)--> bar.B
    /// ```
    #[test]
    fn uninhabitable_states() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [.., foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_b, requires([[(bar, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UninhabitableState.code(), "state `foo.B` cannot be inhabited")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo.B`, as (1) and (2) require different states of `bar`",
        );
    }

    /// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, while `foo.A`, the reset
    /// state of `foo`, requires `bar.A`, demonstrating that validation reports a reset state that cannot be inhabited
    /// upon the satisfaction of the existence condition of its field.
    ///
    /// ```text
    /// field foo --(1)--> bar.B
    /// foo.A     --(2)--> bar.A
    /// ```
    #[test]
    fn uninhabitable_resets() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UninhabitableReset.code(), "reset `A` of field `foo` cannot be inhabited")],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the reset state `foo.A` alone, as (1) and (2) require different \
             states of `bar`, and none for the state `foo.A`, which the reset state diagnostic reports",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "ontological entitlement space of field `foo` contradicts statewise entitlement space of `foo.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
            ],
            found: notes(&diagnostics[0]),
            "expected the diagnostic for the reset state `foo.A` to note that (1) contradicts (2)",
        );
    }

    /// In this model, with three entitlements, `foo.A` is the reset state of a field within peripheral `q`, which
    /// exists only while `baz` inhabits `baz.B`, demonstrating that validation attributes the contradiction to the
    /// smallest combination of ontological entitlement spaces that contradicts the reset state.
    ///
    /// ```text
    /// peripheral q --(1)--> baz.B
    /// field foo    --(2)--> bang.B
    /// foo.A        --(3)--> baz.A
    /// ```
    ///
    /// Entitlement (3) is then replaced by `baz.A | bang.A`, and finally by `baz.A & bang.A`.
    #[test]
    fn uninhabitable_resets_within_peripherals() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let q = model.add_peripheral(peripheral("q", 0x4));
        let s = model.add_register(q, register("s", 0x0));

        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
        let (foo, [foo_a, ..]) = enumerated_field(&mut model, s, "foo", ["A", "B"]);

        model[q].ontological_entitlements = Some(requires([[(baz, &[b])]]));
        model[foo].ontological_entitlements = Some(requires([[(bang, &[b])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(baz, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                "ontological entitlement space of peripheral `q` contradicts statewise entitlement space of `foo.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
            ],
            found: notes(&model.validate()[0]),
            "expected the diagnostic for the reset state `foo.A` to note that (1) contradicts (3), and not to \
             implicate (2)",
        );

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(baz, &[a])], [(bang, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                "ontological entitlement spaces of peripheral `q` and field `foo` contradict statewise entitlement \
                 space of `foo.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
            ],
            found: notes(&model.validate()[0]),
            "expected the diagnostic for the reset state `foo.A` to note that (1) and (2) contradict \
             `baz.A | bang.A`, as each contradicts a different pattern",
        );

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(baz, &[a]), (bang, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                "ontological entitlement space of peripheral `q` contradicts statewise entitlement space of `foo.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
            ],
            found: notes(&model.validate()[0]),
            "expected the diagnostic for the reset state `foo.A` to note that (1) contradicts `baz.A & bang.A`, and \
             not to implicate (2), as (1) contradicts it alone",
        );
    }

    /// In this model, with one entitlement, `foo` and `bar` exist unconditionally, and `foo.A`, the reset state of
    /// `foo`, requires `bar.A`, while `bar` resets to `bar.B`, demonstrating that validation reports reset states that
    /// cannot be inhabited simultaneously, though each can be inhabited on its own.
    ///
    /// ```text
    /// foo.A --(1)--> bar.A
    /// ```
    #[test]
    fn simultaneous_resets() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));
        model[bar].reset = Some(spanned(b));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UninhabitableReset.code(),
                "resets `foo.A` and `bar.B` cannot be inhabited simultaneously",
            )],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the reset states `foo.A` and `bar.B`, as (1) requires `bar.A`",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "`bar.B` contradicts statewise entitlement space of `foo.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
                "reset state consistency is evaluated across fields that come into existence simultaneously",
            ],
            found: notes(&diagnostics[0]),
            "expected the diagnostic for the reset states `foo.A` and `bar.B` to note that `bar.B` contradicts (1)",
        );
    }

    /// In this model, with two entitlements, each field exists unconditionally and resets to its state `A`, where the
    /// reset of `bar` contradicts that of `foo`, and the reset of `bang` contradicts that of `baz`, demonstrating that
    /// validation reports unrelated contradictions separately, and only implicates the resets involved.
    ///
    /// ```text
    /// foo.A --(1)--> bar.B
    /// baz.A --(2)--> bang.B
    /// ```
    ///
    /// The field `boom` imposes no entitlements, and is not implicated by any.
    #[test]
    fn unrelated_contradicting_resets() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, [baz_a, ..]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);
        enumerated_field(&mut model, r, "boom", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[b])]]));
        model[baz]
            .statewise_entitlements
            .insert(baz_a, requires([[(bang, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::UninhabitableReset.code(),
                    "resets `foo.A` and `bar.A` cannot be inhabited simultaneously",
                ),
                (
                    Structure::UninhabitableReset.code(),
                    "resets `baz.A` and `bang.A` cannot be inhabited simultaneously",
                ),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for each of (1) and (2), which the resets of `bar` and `bang` \
             contradict, and none concerning the reset of `boom`",
        );
    }

    /// In this model, with three entitlements, `foo.A` and `bar.A` are reset states requiring different states of
    /// `baz`, one of them through `bang.A`, demonstrating that a reset may contradict the statewise entitlement space
    /// of another through the requirements of either, in which case both spaces are contradicted.
    ///
    /// ```text
    /// foo.A  --(1)--> bang.A
    /// bang.A --(2)--> baz.A
    /// bar.A  --(3)--> baz.B
    /// ```
    ///
    /// The fields `foo` and `bar` exist unconditionally, while `bang` and `baz` define no resets.
    #[test]
    fn indirectly_contradicting_resets() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bang, [bang_a, ..]) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[baz].reset = None;
        model[bang].reset = None;
        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bang, &[a])]]));
        model[bang]
            .statewise_entitlements
            .insert(bang_a, requires([[(baz, &[a])]]));
        model[bar]
            .statewise_entitlements
            .insert(bar_a, requires([[(baz, &[b])]]));

        let diagnostics = model.validate();
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.id.code == Structure::UninhabitableReset.code())
            .expect("expected a diagnostic to be emitted for the reset states `foo.A` and `bar.A`");

        similar_asserts::assert_eq!(
            expected: vec![
                "`bar.A` contradicts statewise entitlement space of `foo.A`",
                "`foo.A` contradicts statewise entitlement space of `bar.A`",
                "reset states must be inhabitable when the enclosing field comes into existence",
                "reset state consistency is evaluated across fields that come into existence simultaneously",
            ],
            found: notes(diagnostic),
            "expected the diagnostic for the reset states `foo.A` and `bar.A` to note that `bar.A` contradicts (1), \
             which requires `baz.A` by (2), and that `foo.A` contradicts (3)",
        );
    }

    /// In this model, with three entitlements, `foo.A` and `bar.B` are reset states, where `foo` cannot be volatile
    /// while `bar` inhabits `bar.B`, and `foo.A` requires `baz.A`, which cannot be inhabited, demonstrating that
    /// validation does not attribute the contradiction to a statewise entitlement space that cannot be satisfied.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    /// foo.A        --(2)--> baz.A
    /// baz.A        --(3)--> baz.B
    /// ```
    #[test]
    fn contradicting_resets_with_unsatisfiable_spaces() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, [baz_a, ..]) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(baz, &[a])]]));
        model[bar].reset = Some(spanned(b));
        model[baz]
            .statewise_entitlements
            .insert(baz_a, requires([[(baz, &[b])]]));
        model[baz].reset = Some(spanned(b));

        let diagnostics = model.validate();
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.id.code == Structure::UninhabitableReset.code())
            .expect("expected a diagnostic to be emitted for the reset states `foo.A` and `bar.B`");

        similar_asserts::assert_eq!(
            expected: vec![
                "reset states must be inhabitable when the enclosing field comes into existence",
                "reset state consistency is evaluated across fields that come into existence simultaneously",
            ],
            found: notes(diagnostic),
            "expected the diagnostic for the reset states `foo.A` and `bar.B` not to note that `bar.B` contradicts \
             (2), as `baz.A` cannot be inhabited by (3)",
        );
    }

    /// In this model, with one entitlement, `foo` is volatile only while inhabiting `foo.B`, demonstrating that
    /// validation accepts only resets that are statically knowable, and does not require a reset of a field that may
    /// initially inhabit a state in which the field is volatile.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// ```
    #[test]
    fn volatile_resets() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
        model[foo].reset = Some(spanned(a));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for the reset state `foo.A`, which does not satisfy (1)",
        );

        model[foo].reset = Some(spanned(b));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::VolatileReset.code(),
                "field `foo` cannot statically inhabit state `B` on reset",
            )],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the reset state `foo.B`, which satisfies (1)",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "the hardware affordance entitlement space of field `foo` is satisfied when the field comes into \
                 existence inhabiting state `B`",
                "an unresolvable state cannot be specified as a reset",
            ],
            found: notes(&diagnostics[0]),
            "expected the diagnostic for the reset state `foo.B` to note that `foo.B` satisfies (1)",
        );

        model[foo].reset = None;

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `foo` without a reset, as `foo` may initially inhabit the \
             value `B`, which satisfies (1)",
        );
    }

    /// In this model, with two entitlements, `bar` resets to `bar.A`, and neither `foo` nor `baz` defines a reset,
    /// demonstrating that validation requires a reset only of the field that is not volatile upon existence.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    /// volatile baz --(2)--> bar.B
    /// ```
    #[test]
    fn volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));
        volatile_field(&mut model, r, "baz", None, requires([[(bar, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::MissingReset.code(), "field `baz` with modality `volatile store` has no reset")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `baz` alone, as the reset state `bar.A` satisfies (1) but not (2)",
        );
    }

    /// In this model, with two entitlements, `foo` exists only while it is volatile, demonstrating that a field is
    /// volatile upon existence when its existence condition alone satisfies its hardware affordance entitlement space.
    /// (*See `shared_conditional_volatility_upon_existence` for a condition that satisfies the space only when combined
    /// with resets*)
    ///
    /// ```text
    /// field foo    --(1)--> bar.A
    /// volatile foo --(2)--> bar.A
    /// ```
    #[test]
    fn conditional_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

        model[bar].reset = Some(spanned(b));
        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `foo` without a reset, as `bar.A` satisfies both (1) and (2)",
        );
    }

    /// In this model, with three entitlements, `foo` and `bar` come into existence simultaneously, demonstrating that
    /// the reset of a field contributes to whether another field with the same existence condition is volatile upon
    /// existence.
    ///
    /// ```text
    /// field foo    --(1)--> baz.A
    /// field bar    --(2)--> baz.A
    /// volatile foo --(3)--> bar.A
    /// ```
    #[test]
    fn shared_conditional_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

        model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[a])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `foo` without a reset, as the reset state `bar.A` satisfies (3)",
        );

        model[foo].reset = Some(spanned(0));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::IgnoredReset.code(),
                "reset of field `foo` with modality `volatile store` is ignored",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `foo`, as the reset state `bar.A` satisfies (3)",
        );

        model[foo].reset = None;

        model[bar].reset = Some(spanned(b));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::MissingReset.code(), "field `foo` with modality `volatile store` has no reset")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo`, as the reset state `bar.B` does not satisfy (3)",
        );
    }

    /// In this model, with four entitlements, `bar` resets to `bar.B`, which cannot be inhabited while `foo` and `bar`
    /// exist, demonstrating that validation does not determine whether a field is volatile upon existence when the
    /// resets of the fields sharing its existence condition contradict that condition.
    ///
    /// ```text
    /// field foo    --(1)--> baz.A
    /// field bar    --(2)--> baz.A
    /// volatile foo --(3)--> bar.A
    /// bar.B        --(4)--> baz.B
    /// ```
    #[test]
    fn contradictory_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

        model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[a])]]));
        model[bar].reset = Some(spanned(b));
        model[bar]
            .statewise_entitlements
            .insert(bar_b, requires([[(baz, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::UninhabitableReset.code(), "reset `B` of field `bar` cannot be inhabited"),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `bar` alone, as (4) contradicts (2), so `foo` has no \
             initial state",
        );
    }

    /// In this model, with two entitlements, the reset of `bar` prevents `foo` from initially inhabiting `foo.B`,
    /// demonstrating that a reset contributes to whether a field is volatile upon existence through any entitlement,
    /// not only those of the hardware affordance entitlement space of the field.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.A
    /// foo.B        --(2)--> bar.A
    /// ```
    #[test]
    fn statewise_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [_, foo_b]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[a])]]));
        model[foo]
            .statewise_entitlements
            .insert(foo_b, requires([[(bar, &[a])]]));
        model[bar].reset = Some(spanned(b));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::IgnoredReset.code(),
                "reset of field `foo` with modality `volatile store` is ignored",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `foo`, as the reset state `bar.B` does not \
             satisfy (2), so `foo` can only initially inhabit `foo.A`, which satisfies (1)",
        );
    }

    /// In this model, with two entitlements, `bar` initially inhabits `bar.A`, or is dynamic, in which case it may
    /// inhabit the value `A`, demonstrating that a field is volatile upon existence when both the states and values
    /// another field may initially inhabit satisfy its hardware affordance entitlement space.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    /// volatile bar --(2)--> bar.B
    /// ```
    #[test]
    fn spreading_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        volatile_field(&mut model, r, "foo", None, requires([[(bar, &[a])]]));

        model[bar].reset = None;
        model[bar].access_modality = spanned(access_modality::VolatileStore);
        model[bar].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `foo` without a reset, as `bar` either initially inhabits \
             `bar.A`, satisfying (1), or is dynamic by (2), in which case it may inhabit the value `A`",
        );
    }

    /// In this model, with two entitlements, `baz` resets to `baz.A`, so `bar` is volatile upon existence, and may
    /// initially inhabit `bar.B`, demonstrating that the ignored reset of a field has no bearing on whether another
    /// field is volatile upon existence.
    ///
    /// ```text
    /// volatile bar --(1)--> baz.A
    /// volatile foo --(2)--> bar.B
    /// ```
    #[test]
    fn ignored_reset_contributions() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        volatile_field(&mut model, r, "foo", None, requires([[(bar, &[b])]]));

        model[bar].access_modality = spanned(access_modality::VolatileStore);
        model[bar].hardware_affordance_entitlements = Some(requires([[(baz, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::IgnoredReset.code(),
                "reset of field `bar` with modality `volatile store` is ignored",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `bar`, as the reset state `baz.A` satisfies (1), and \
             none for `foo` without a reset, as `bar` may initially inhabit the value `B` irrespective of its ignored \
             reset",
        );

        model[bar].reset = None;

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted once the ignored reset of `bar` is removed",
        );
    }

    /// In this model, with two entitlements, `foo` and `bar` are both volatile when initially inhabiting `foo.A` and
    /// `bar.A`, demonstrating that the resets of both fields are ignored when each makes the other field volatile upon
    /// existence.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    /// volatile bar --(2)--> foo.A
    /// ```
    #[test]
    fn interdependent_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        for (field, other) in [(foo, bar), (bar, foo)] {
            model[field].access_modality = spanned(access_modality::VolatileStore);
            model[field].hardware_affordance_entitlements = Some(requires([[(other, &[a])]]));
        }

        similar_asserts::assert_eq!(
            expected: vec![
                (Structure::IgnoredReset.code(), "reset of field `foo` with modality `volatile store` is ignored"),
                (Structure::IgnoredReset.code(), "reset of field `bar` with modality `volatile store` is ignored"),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for both resets, as the reset state `bar.A` satisfies (1), and the \
             reset state `foo.A` satisfies (2)",
        );

        model[foo].reset = Some(spanned(b));
        model[bar].reset = Some(spanned(b));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for the reset states `foo.B` and `bar.B`, which satisfy neither (1) \
             nor (2)",
        );

        model[foo].reset = Some(spanned(a));
        model[bar].reset = None;

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::VolatileReset.code(),
                "field `foo` cannot statically inhabit state `A` on reset",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `foo`, as the reset state `foo.A` satisfies (2), \
             making `bar` dynamic, in which case it may inhabit the value `A`, which satisfies (1)",
        );
    }

    /// In this model, with two entitlements, `baz` resets to `baz.A`, but may inhabit either of its states by the time
    /// `foo` comes into existence, demonstrating that validation requires a reset of a field when it is not statically
    /// knowable whether the field is volatile as it comes into existence.
    ///
    /// ```text
    /// field foo    --(1)--> bar.A
    /// volatile foo --(2)--> baz.A
    /// ```
    #[test]
    fn unknowable_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let foo = volatile_field(&mut model, r, "foo", None, requires([[(baz, &[a])]]));

        model[bar].reset = Some(spanned(b));
        model[foo].ontological_entitlements = Some(requires([[(bar, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::MissingReset.code(), "field `foo` with modality `volatile store` has no reset")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo`, as `baz` may inhabit `baz.B` when `foo` comes into \
             existence, which does not satisfy (2)",
        );
    }

    /// In this model, with two entitlements, `bar` resets to `bar.A`, and `foo` and `baz` both define a reset,
    /// demonstrating that validation reports the reset of each field that is volatile upon existence as ignored.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    /// volatile baz --(2)--> bar.A
    /// ```
    #[test]
    fn ignored_resets_upon_existence() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        volatile_field(&mut model, r, "foo", Some(0), requires([[(bar, &[a])]]));
        volatile_field(&mut model, r, "baz", Some(0), requires([[(bar, &[a])]]));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::IgnoredReset.code(),
                    "reset of field `foo` with modality `volatile store` is ignored",
                ),
                (
                    Structure::IgnoredReset.code(),
                    "reset of field `baz` with modality `volatile store` is ignored",
                ),
            ],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the resets of `foo` and `baz`, as the reset state `bar.A` \
             satisfies (1) and (2)",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "resets are a property of fields with modality `store` or `volatile store`",
                "the initial value of a field that is volatile upon existence is not statically knowable",
            ],
            found: diagnostics[0].notes.iter().map(String::as_str).collect::<Vec<_>>(),
            "expected the diagnostic for the reset of `foo` to note why the reset of a field with modality `volatile \
             store` is ignored",
        );
    }

    /// In this model, with two entitlements, `bar` resets to `bar.A`, which requires a particular value of the numeric
    /// field `foo`, demonstrating that validation considers the entitled values of a numeric field when determining
    /// whether the field is volatile upon existence.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.B
    /// bar.A        --(2)--> foo.5
    /// ```
    #[test]
    fn numeric_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, [bar_a, ..]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let foo = volatile_field(&mut model, r, "foo", None, requires([[(bar, &[b])]]));

        model[bar]
            .statewise_entitlements
            .insert(bar_a, requires([[(foo, &[5])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::MissingReset.code(), "field `foo` with modality `volatile store` has no reset")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo`, as `foo` inhabits `foo.5` upon existence, as (2) requires",
        );
    }

    /// In this model, with five entitlements, `bar` and `baz` cannot coexist, so `foo` can neither inhabit a state nor
    /// be volatile, demonstrating that validation does not determine whether a field that cannot come into existence is
    /// volatile upon existence.
    ///
    /// ```text
    /// field bar    --(1)--> qux.A
    /// field baz    --(2)--> qux.B
    /// foo.A        --(3)--> bar.A & baz.A
    /// foo.B        --(4)--> bar.A & baz.A
    /// volatile foo --(5)--> bar.A & baz.A
    /// ```
    #[test]
    fn uninhabitable_volatile_field() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, variants) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        let contradiction = || requires([[(bar, &[a]), (baz, &[a])]]);

        model[bar].ontological_entitlements = Some(requires([[(qux, &[a])]]));
        model[baz].ontological_entitlements = Some(requires([[(qux, &[b])]]));
        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(contradiction());

        for variant in variants {
            model[foo]
                .statewise_entitlements
                .insert(variant, contradiction());
        }

        similar_asserts::assert_eq!(
            expected: None,
            found: Validation::new(&model).is_volatile_upon_existence(foo),
            "expected the volatility of `foo` upon existence not to be determined, as (1) and (2) prevent (3), (4), \
             and (5) from being satisfied",
        );
    }

    /// In this model, with one entitlement, no variant of `bar` identifies the value `0x7`, and `foo` does not define a
    /// reset, demonstrating that validation does not determine whether a field imposing an erroneous entitlement is
    /// volatile upon existence.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.0x7
    /// ```
    #[test]
    fn tainted_volatility_upon_existence() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        volatile_field(&mut model, r, "foo", None, requires([[(bar, &[0x7])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for `foo` without a \
             reset, as whether `foo` is volatile upon existence depends on (1)",
        );
    }

    /// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, while the affordance
    /// entitlement space (2) of `foo` requires `bar.A`, demonstrating that validation reports a field that cannot be
    /// written.
    ///
    /// ```text
    /// field foo --(1)--> bar.B
    /// ```
    #[test]
    fn unwritable_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
        model[foo].affordance_entitlements = Some(requires([[(bar, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UnwritableField.code(), "field `foo` cannot be written")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo`, as (1) and (2) require different states of `bar`",
        );
    }

    /// In this model, with two entitlements, `foo` exists only when `bar` inhabits `bar.B`, while `foo` is volatile
    /// only when `bar` inhabits `bar.A`, demonstrating that validation reports a field with modality `VolatileStore`
    /// that cannot be volatile.
    ///
    /// ```text
    /// field foo    --(1)--> bar.B
    /// volatile foo --(2)--> bar.A
    /// ```
    #[test]
    fn unused_volatility() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].ontological_entitlements = Some(requires([[(bar, &[b])]]));
        model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UnusedVolatility.code(), "field `foo` cannot be volatile")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `foo`, as (1) and (2) require different states of `bar`",
        );
    }

    /// In this model, with four entitlements, `foo` exists only while it is volatile, demonstrating that validation
    /// reports an ontological entitlement to a state of `foo`, as the state is not statically knowable, and accepts a
    /// field whose volatility depends on that state.
    ///
    /// ```text
    /// field foo    --(1)--> qux.A
    /// volatile foo --(2)--> qux.A
    /// field bar    --(3)--> foo.A
    /// volatile baz --(4)--> foo.A
    /// ```
    #[test]
    fn always_volatile_field() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        volatile_field(&mut model, r, "baz", Some(0), requires([[(foo, &[a])]]));

        model[qux].reset = Some(spanned(b));
        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].reset = None;
        model[foo].ontological_entitlements = Some(requires([[(qux, &[a])]]));
        model[foo].hardware_affordance_entitlements = Some(requires([[(qux, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(foo, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnresolvableEntitlement.code(),
                "state `A`, required by ontological entitlement `foo.A` imposed by field `bar`, is unresolvable",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for (3), as `qux.A` satisfies both (1) and (2), so `foo` cannot \
             statically inhabit `foo.A`, and none for (4), as `foo` may satisfy (4) while dynamic",
        );
    }

    /// In this model, with three entitlements, `foo` omits its hardware affordance entitlement space, as with a counter
    /// that is always running, demonstrating that validation accepts a field whose volatility depends on a state of
    /// `foo`, and considers that field to be volatile whenever it exists as well.
    ///
    /// ```text
    /// volatile bar --(1)--> foo.0
    /// field baz    --(2)--> foo.0
    /// field qux    --(3)--> bar.0
    /// ```
    #[test]
    fn omitted_hardware_affordance() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let foo = model.add_field(
            r,
            Field {
                access_modality: spanned(access_modality::VolatileStore),
                reset: None,
                ..store_field(&model, r, "foo", 4, None)
            },
        );
        let bar = volatile_field(&mut model, r, "bar", None, requires([[(foo, &[0])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `bar`, as `foo` may satisfy (1) while dynamic",
        );

        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[baz].ontological_entitlements = Some(requires([[(foo, &[0])]]));
        model[qux].ontological_entitlements = Some(requires([[(bar, &[0])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::UnresolvableEntitlement.code(),
                    "state `0x0`, required by ontological entitlement `foo.0x0` imposed by field `baz`, is unresolvable",
                ),
                (
                    Structure::UnresolvableEntitlement.code(),
                    "state `0x0`, required by ontological entitlement `bar.0x0` imposed by field `qux`, is unresolvable",
                ),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for (2) and (3), as `foo` is always dynamic, and `foo` may always \
             satisfy (1), so neither `foo.0` nor `bar.0` can be statically inhabited",
        );
    }

    /// In this model, with three entitlements, `foo` is volatile in each state of `bar`, demonstrating that validation
    /// considers a field to be volatile whenever it exists when its hardware affordance entitlement space is satisfied
    /// in all circumstances, as though the field omitted the space.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.A
    ///        |
    ///        | or
    ///        v
    ///       (2)
    ///        |
    ///        v
    ///      bar.B
    ///
    /// field baz    --(3)--> foo.A
    /// ```
    #[test]
    fn unconditional_hardware_affordance() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements =
            Some(requires([[(bar, &[a])], [(bar, &[b])]]));
        model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::IgnoredReset.code(),
                    "reset of field `foo` with modality `volatile store` is ignored",
                ),
                (
                    Structure::ExtraneousEntitlement.code(),
                    "hardware affordance entitlement `bar.A` imposed by field `foo` is extraneous",
                ),
                (
                    Structure::ExtraneousEntitlement.code(),
                    "hardware affordance entitlement `bar.B` imposed by field `foo` is extraneous",
                ),
                (
                    Structure::UnresolvableEntitlement.code(),
                    "state `A`, required by ontological entitlement `foo.A` imposed by field `baz`, is unresolvable",
                ),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the reset of `foo` and for (3), as `bar` satisfies either (1) or \
             (2) in each of its states, so `foo` is always volatile, and for (1) and (2), as neither affects whether \
             `foo` is volatile",
        );
    }

    /// In this model, with two entitlements, `foo` omits its hardware affordance entitlement space, and `bar` is
    /// volatile only in circumstances where `bar` cannot exist, demonstrating that validation attributes the
    /// contradiction to the space, as hardware affordance entitlements may require states of dynamic fields.
    ///
    /// ```text
    /// field bar    --(1)--> baz.B
    /// volatile bar --(2)--> foo.0 & baz.A
    /// ```
    #[test]
    fn contradictory_volatility_dependent_on_dynamic_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let foo = model.add_field(
            r,
            Field {
                access_modality: spanned(access_modality::VolatileStore),
                reset: None,
                ..store_field(&model, r, "foo", 4, None)
            },
        );
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let bar = volatile_field(
            &mut model,
            r,
            "bar",
            Some(0),
            requires([[(foo, &[0]), (baz, &[a])]]),
        );

        model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UnusedVolatility.code(), "field `bar` cannot be volatile")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for `bar`, as (1) and (2) require different states of `baz`, and none \
             for the entitlement to `foo.0`, as `foo` may satisfy it while dynamic",
        );
    }

    /// In this model, with one entitlement, `foo` resets to `foo.A`, and is volatile only while it inhabits `foo.B`, as
    /// with an enable bit that hardware clears, demonstrating that validation accepts a field whose volatility depends
    /// on its own state.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// ```
    #[test]
    fn self_imposed_volatility() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `foo`, as `foo` may inhabit the value `B`, satisfying (1)",
        );
    }

    /// In this model, with two entitlements, `foo` and `bar` are volatile only while `foo` inhabits `foo.B`, as with a
    /// counter and the enable bit of the counter, demonstrating that validation accepts a field whose volatility
    /// depends on the value of another volatile field.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// volatile bar --(2)--> foo.B
    /// ```
    #[test]
    fn volatility_dependent_on_volatile_fields() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        volatile_field(&mut model, r, "bar", Some(0), requires([[(foo, &[b])]]));

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `bar`, as `foo` may inhabit the value `B`, satisfying (2), \
             though (1) makes `foo` volatile",
        );
    }

    /// In this model, with two entitlements, `bar` is volatile only while `foo` inhabits `foo.B` and `baz` inhabits
    /// `baz.A`, in which case `foo` is volatile as well, demonstrating that validation accepts fields that are volatile
    /// simultaneously, though neither field imposes an entitlement implicating itself.
    ///
    /// ```text
    /// volatile foo --(1)--> baz.A
    /// volatile bar --(2)--> foo.B & baz.A
    /// ```
    #[test]
    fn simultaneous_volatility() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        volatile_field(
            &mut model,
            r,
            "bar",
            Some(0),
            requires([[(foo, &[b]), (baz, &[a])]]),
        );

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(baz, &[a])]]));
        model[baz].reset = Some(spanned(b));

        similar_asserts::assert_eq!(
            expected: Vec::<(Code, &str)>::new(),
            found: summary(&model.validate()),
            "expected no diagnostics to be emitted for `bar`, as `foo` may inhabit the value `B` while `baz` \
             inhabits `baz.A`, satisfying (2), though (1) then makes `foo` volatile",
        );
    }

    /// In this model, with two entitlements, `bar` exists only when `foo` inhabits `foo.B`, in which case `foo` is
    /// volatile, demonstrating that validation reports an ontological entitlement that only a dynamic field can
    /// satisfy.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// field bar    --(2)--> foo.B
    /// ```
    #[test]
    fn existence_dependent_on_volatile_fields() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
        model[bar].ontological_entitlements = Some(requires([[(foo, &[b])]]));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnresolvableEntitlement.code(),
                "state `B`, required by ontological entitlement `foo.B` imposed by field `bar`, is unresolvable",
            )],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
             so `foo.B` is not statically knowable",
        );

        similar_asserts::assert_eq!(
            expected: vec![
                "a field inhabits a value rather than a state while hardware may write to the field",
            ],
            found: notes(&diagnostics[0]),
            "expected the diagnostic to note that `foo` inhabits no state while volatile",
        );
    }

    /// In this model, with three entitlements, `bar` exists when `foo` inhabits `foo.B`, in which case `foo` is
    /// volatile, or when `baz` inhabits `baz.A`, demonstrating that validation reports an entitlement that only a
    /// dynamic field can satisfy when another pattern of the space can be satisfied.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// field bar    --(2)--> foo.B
    ///        |
    ///        | or
    ///        v
    ///       (3)
    ///        |
    ///        v
    ///      baz.A
    /// ```
    #[test]
    fn existence_partially_dependent_on_volatile_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
        model[bar].ontological_entitlements = Some(requires([[(foo, &[b])], [(baz, &[a])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnresolvableEntitlement.code(),
                "state `B`, required by ontological entitlement `foo.B` imposed by field `bar`, is unresolvable",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
             and none for `bar`, as `baz.A` satisfies (3)",
        );
    }

    /// In this model, with two entitlements, `bar` resets to `bar.A`, which requires a state only a volatile `foo` can
    /// inhabit, demonstrating that validation reports the entitlement in addition to the reset.
    ///
    /// ```text
    /// volatile foo --(1)--> foo.B
    /// bar.A        --(2)--> foo.B
    /// ```
    #[test]
    fn reset_dependent_on_volatile_fields() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, [bar_a, _]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(foo, &[b])]]));
        model[bar]
            .statewise_entitlements
            .insert(bar_a, requires([[(foo, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    Structure::UninhabitableReset.code(),
                    "reset `A` of field `bar` cannot be inhabited",
                ),
                (
                    Structure::UnresolvableEntitlement.code(),
                    "state `B`, required by statewise entitlement `foo.B` imposed by state `bar.A`, is unresolvable",
                ),
            ],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for (2), as (1) makes `foo` volatile while `foo` inhabits `foo.B`, \
             and for the reset of `bar`, as `bar.A` cannot be inhabited",
        );
    }

    /// In this model, with three entitlements, `foo` is volatile only while `bar` inhabits `bar.B`, which requires a
    /// state of `baz`, while `bang` inhabits `bang.B`, which makes `baz` volatile, demonstrating that the requirements
    /// of the states that satisfy a hardware affordance entitlement space are themselves satisfied only by states.
    ///
    /// ```text
    /// volatile foo --(1)--> bar.B & bang.B
    /// bar.B        --(2)--> baz.B
    /// volatile baz --(3)--> bang.B
    /// ```
    #[test]
    fn volatility_dependent_on_static_fields() {
        let mut model = Model::new(spanned(4));
        let b = 1;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, [_, bar_b]) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b]), (bang, &[b])]]));
        model[bar]
            .statewise_entitlements
            .insert(bar_b, requires([[(baz, &[b])]]));
        model[baz].access_modality = spanned(access_modality::VolatileStore);
        model[baz].hardware_affordance_entitlements = Some(requires([[(bang, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(Structure::UnusedVolatility.code(), "field `foo` cannot be volatile")],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for (1), as `bar.B` requires the state `baz.B` by (2), but \
             `bang.B` makes `baz` volatile by (3)",
        );
    }

    /// In this model, with three entitlements, `baz` exists only when `foo` inhabits `foo.A` and `bang` inhabits
    /// `bang.B`, which makes `bar` volatile, and `foo` volatile in turn, demonstrating that validation reports only the
    /// entitlement of a pattern implicating a field that other volatile fields may make volatile.
    ///
    /// ```text
    /// field baz    --(1)--> foo.A & bang.B
    /// volatile bar --(2)--> bang.B
    /// volatile foo --(3)--> bar.B
    /// ```
    #[test]
    fn existence_dependent_on_possibly_volatile_fields() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, ..) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[baz].ontological_entitlements = Some(requires([[(foo, &[a]), (bang, &[b])]]));
        model[bar].access_modality = spanned(access_modality::VolatileStore);
        model[bar].hardware_affordance_entitlements = Some(requires([[(bang, &[b])]]));
        model[foo].access_modality = spanned(access_modality::VolatileStore);
        model[foo].hardware_affordance_entitlements = Some(requires([[(bar, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnresolvableEntitlement.code(),
                "state `A`, required by ontological entitlement `foo.A` imposed by field `baz`, is unresolvable",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `foo.A` of (1), as `bang.B` makes `bar` \
             volatile by (2), so `bar` may inhabit the value `B`, making `foo` volatile by (3), and none for \
             the entitlement to `bang.B`, as `bang` is static",
        );
    }

    /// In this model, with two entitlements, the only pattern of the ontological entitlement space of `baz` cannot be
    /// satisfied, and contains an entitlement to `0x7`, a value no variant of `qux` identifies, demonstrating that
    /// validation does not search a pattern containing an erroneous entitlement.
    ///
    /// ```text
    /// foo.A     --(1)--> bar.A
    /// field baz --(2)--> foo.A & bar.B & qux.0x7
    /// ```
    #[test]
    fn erroneous_patterns() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));
        model[baz].ontological_entitlements =
            Some(requires([[(foo, &[a]), (bar, &[b]), (qux, &[0x7])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x7` has no corresponding variant exposed by field `qux`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `qux.0x7` alone, and none for the pattern \
             containing it, though (1) prevents the pattern from being satisfied",
        );
    }

    /// In this model, with four entitlements, `foo.A` requires `bar.0x7`, a value no variant of `bar` identifies, and
    /// `baz` exists only when `foo` inhabits `foo.A`, demonstrating that validation does not search a pattern whose
    /// search would reach an erroneous entitlement.
    ///
    /// ```text
    /// foo.A      --(1)--> bar.0x7
    /// field baz  --(2)--> foo.A
    /// field qux  --(3)--> bar.A
    /// field bang --(4)--> bar.B
    /// ```
    #[test]
    fn tainted_patterns() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);
        let (baz, ..) = enumerated_field(&mut model, r, "baz", ["A", "B"]);
        let (qux, ..) = enumerated_field(&mut model, r, "qux", ["A", "B"]);
        let (bang, ..) = enumerated_field(&mut model, r, "bang", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[0x7])]]));
        model[baz].ontological_entitlements = Some(requires([[(foo, &[a])]]));
        model[qux].ontological_entitlements = Some(requires([[(bar, &[a])]]));
        model[bang].ontological_entitlements = Some(requires([[(bar, &[b])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x7` has no corresponding variant exposed by field `bar`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `bar.0x7` alone, and none for the pattern \
             `foo.A` of (2), whose search reaches the entitlement through (1), though (3) and (4) leave `bar` no \
             vacuous state",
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

    /// In this model, with three entitlements, `foo` overlaps both `bar` and `bang`, but the ontological entitlement
    /// spaces of `foo` and `bar` contradict, demonstrating that no overlap error is emitted for fields that are
    /// superpositioned.
    ///
    /// ```text
    /// field foo  --(1)--> baz.A
    /// field bar  --(2)--> baz.B
    /// field bang --(3)--> baz.A
    /// ```
    #[test]
    fn superpositioned_overlaps() {
        let mut model = Model::new(spanned(4));
        let [a, b] = [0, 1];

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_register(p, register("s", 0x4));

        let foo = model.add_field(r, field("foo", (1, 0), None));
        let bar = model.add_field(r, field("bar", (0, 0), None));
        let bang = model.add_field(r, field("bang", (1, 1), None));
        let (baz, ..) = enumerated_field(&mut model, s, "baz", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(baz, &[a])]]));
        model[bar].ontological_entitlements = Some(requires([[(baz, &[b])]]));
        model[bang].ontological_entitlements = Some(requires([[(baz, &[a])]]));

        let diagnostics = model.validate();

        similar_asserts::assert_eq!(
            expected: vec![(Structure::FieldOverlap.code(), "fields `foo` and `bang` overlap, occupying bits `1:1`")],
            found: summary(&diagnostics),
            "expected a diagnostic to be emitted for the overlap of `foo` and `bang` alone, as (1) and (3) can be \
             satisfied simultaneously, while (1) and (2) contradict",
        );

        similar_asserts::assert_eq!(
            expected: (
                vec![
                    "`bang` placed here",
                    "ontological entitlement space of `foo`",
                    "ontological entitlement space of `bang`",
                ],
                vec!["overlapping fields have non-trivial intersecting ontological entitlement spaces"],
            ),
            found: (
                diagnostics[0]
                    .supporting_labels
                    .iter()
                    .map(|label| label.message.as_str())
                    .collect::<Vec<_>>(),
                diagnostics[0].notes.iter().map(String::as_str).collect::<Vec<_>>(),
            ),
            "expected the overlap diagnostic of `foo` and `bang` to label the ontological entitlement spaces of both \
             fields, and to note their intersection, as (1) and (3) can be satisfied simultaneously",
        );
    }

    /// In this model, with one entitlement, `foo` exists only when `baz` inhabits `baz.0x7`, a value no variant of
    /// `baz` identifies, and `foo` overlaps `bar`, demonstrating that validation does not validate the overlaps of a
    /// field whose existence condition contains an erroneous entitlement.
    ///
    /// ```text
    /// field foo --(1)--> baz.0x7
    /// ```
    #[test]
    fn tainted_overlaps() {
        let mut model = Model::new(spanned(4));

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));
        let s = model.add_register(p, register("s", 0x4));

        let foo = model.add_field(r, field("foo", (1, 0), None));
        model.add_field(r, field("bar", (0, 0), None));
        let (baz, ..) = enumerated_field(&mut model, s, "baz", ["A", "B"]);

        model[foo].ontological_entitlements = Some(requires([[(baz, &[0x7])]]));

        similar_asserts::assert_eq!(
            expected: vec![(
                Structure::UnidentifiedEntitlement.code(),
                "entitlement value `0x7` has no corresponding variant exposed by field `baz`",
            )],
            found: summary(&model.validate()),
            "expected a diagnostic to be emitted for the entitlement to `baz.0x7` alone, and none for the overlap of \
             `foo` and `bar`, whose superpositioning depends on (1)",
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

    /// The notes of the provided diagnostic.
    fn notes(diagnostic: &Diagnostic) -> Vec<&str> {
        diagnostic.notes.iter().map(String::as_str).collect()
    }

    /// Create an entitlement space with a single pattern, implicating each provided field and entitling the states
    /// paired with the field.
    fn space<const N: usize>(entitlements: [(FieldId, &[Word]); N]) -> Spanned<Space> {
        spanned(Space {
            patterns: vec![spanned(pattern(&entitlements))],
        })
    }

    /// Add a numeric field with modality `volatile store` to the provided register, with the provided name, reset, and
    /// hardware affordance entitlement space.
    fn volatile_field(
        model: &mut Model,
        register: RegisterId,
        name: &str,
        reset: Option<Word>,
        hardware_affordance: Spanned<Space>,
    ) -> FieldId {
        model.add_field(
            register,
            Field {
                access_modality: spanned(access_modality::VolatileStore),
                reset: reset.map(spanned),
                hardware_affordance_entitlements: Some(hardware_affordance),
                ..store_field(model, register, name, 4, None)
            },
        )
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
