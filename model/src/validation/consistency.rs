//! The second [layer](super#layers), validating what the entitlements of a model permit, by searching for
//! [consistent](crate::entitlement#consistency) valuations.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use ::diagnostic::{Diagnostic, Diagnostics, Error, Warning};
use derive_more::{Deref, DerefMut};
use itertools::Itertools;
use source::Spanned;

use super::{overlap, structure};
use crate::{
    Model, WideWord, Word,
    diagnostic::{self, format_bits},
    entitlement::{
        Entitlement, ImposedSpace, Pattern, Space,
        algebra::{NormalPattern, NormalSpace},
        graph::EntitlementGraph,
    },
    field::{Field, FieldId, access_modality},
    peripheral::PeripheralId,
    variant::VariantId,
};

/// What the entitlements of a model permit.
#[derive(Deref, DerefMut)]
pub struct Validated {
    /// The model and artifacts produced by structural validation. (*See [layers](super#layers)*)
    #[deref]
    #[deref_mut]
    structure: structure::Validated,
    /// The map corresponding each peripheral that can come into existence to the requirements for it to do so.
    pub peripheral_requirements: BTreeMap<PeripheralId, NormalSpace>,
    /// The fields that can come into existence.
    pub realizable_fields: BTreeSet<FieldId>,
    /// The map corresponding each field that can be [volatile](crate::entitlement#hardware-affordance) to the patterns
    /// of its hardware affordance entitlement space that can be satisfied.
    pub volatility: BTreeMap<FieldId, NormalSpace>,
}

/// The reason an entitlement space cannot be satisfied.
enum Unsatisfiable {
    /// The space is a contradiction, or contradicts the entitlements that must be satisfied along with it.
    Contradictory,
    /// The space contains an [unresolvable](crate::field#resolvability) entitlement.
    Unresolvable,
}

/// Validate the consistency of the model with the provided validated structure, adding the diagnostics to be emitted to
/// the provided diagnostics, producing what the entitlements of the model permit.
pub fn validate(mut structure: structure::Validated, diagnostics: &mut Diagnostics) -> Validated {
    diagnostics.extend(structure.remove_ignored_entitlements());
    diagnostics.extend(structure.covered_patterns());
    diagnostics.extend(structure.extraneous_entitlements());
    diagnostics.extend(structure.field_overlaps());

    Validated::new(structure, diagnostics)
}

impl Validated {
    /// The [reformed](super#layers) model.
    pub fn into_model(self) -> Model {
        self.structure.into_model()
    }

    // TODO: warn of states a consistent valuation can assign, but no sequence of writes from the resets can reach, as
    //       an affordance entitlement space blocks each write leading to the state
    // TODO: warn of fields coerced into a single state, as each other state of the field cannot be inhabited
    /// Determine what the entitlements of the model with the provided validated structure permit, adding a diagnostic
    /// for each space and pattern that cannot be satisfied to the provided diagnostics.
    ///
    /// The fields of a peripheral that cannot exist, and the other spaces of a field that cannot exist, are not
    /// validated, as the diagnostic for the peripheral or field covers them. When an
    /// [unresolvable](crate::field#resolvability) entitlement prevents a state from being inhabited, the statewise
    /// entitlements the state imposes are removed, as the diagnostic for the entitlement covers their consequences.
    fn new(mut structure: structure::Validated, diagnostics: &mut Diagnostics) -> Self {
        use ImposedSpace::*;

        let mut peripheral_requirements = BTreeMap::new();
        let mut realizable_fields = BTreeSet::new();
        let mut volatility = BTreeMap::new();
        let mut unresolvable = Vec::new();

        for peripheral in structure.peripherals() {
            let Some(requirements) = structure.existence_requirements(
                PeripheralOntological(peripheral),
                &NormalSpace::tautology(),
                diagnostics,
            ) else {
                continue;
            };

            peripheral_requirements.insert(peripheral, requirements);

            let peripheral_oes = structure.peripheral_oes(peripheral);

            for field in structure
                .registers(peripheral)
                .flat_map(|register| structure.fields(register))
                .filter(|field| structure.fields.contains(field))
            {
                if structure
                    .existence_requirements(FieldOntological(field), &peripheral_oes, diagnostics)
                    .is_none()
                {
                    continue;
                }

                realizable_fields.insert(field);

                let existence = structure.existence_condition(field);
                let mut satisfiable_patterns = |imposed, context: &NormalSpace| {
                    structure.satisfiable_patterns(imposed, context, diagnostics)
                };

                // no other check depends on whether the field can be written
                let _ = satisfiable_patterns(Affordance(field), &existence);

                // a field with any other modality cannot be volatile
                if *structure[field].access_modality == access_modality::VolatileStore {
                    volatility.extend(
                        satisfiable_patterns(HardwareAffordance(field), &existence)
                            .map(|patterns| (field, patterns)),
                    );
                }

                for &variant in structure[field].statewise_entitlements.keys() {
                    let state = *structure[variant].discriminant;
                    // the statewise space applies only while the field inhabits the imposing state
                    let inhabitation =
                        NormalSpace::new(NormalPattern::entitling(field, BTreeSet::from([state])));

                    if let Err(Unsatisfiable::Unresolvable) =
                        satisfiable_patterns(Statewise(field, variant), &inhabitation)
                    {
                        unresolvable.push((field, variant));
                    }
                }
            }
        }

        for (field, variant) in unresolvable {
            structure.remove_statewise(field, variant);
        }

        Self {
            structure,
            peripheral_requirements,
            realizable_fields,
            volatility,
        }
    }
}

impl EntitlementGraph {
    /// Remove the [ignored](crate::entitlement#statewise) statewise entitlement spaces, one at a time, producing the
    /// diagnostics to be emitted.
    fn remove_ignored_entitlements(&mut self) -> Diagnostics {
        let is_ignored = |graph: &EntitlementGraph, (field, variant): (FieldId, VariantId)| {
            graph.inhabits_only_while_dynamic(field, *graph[variant].discriminant)
        };

        let mut diagnostics = Diagnostics::default();
        let mut ignored = self
            .statewise
            .items()
            .filter(|&state| is_ignored(self, state))
            .collect::<Vec<_>>();

        while !ignored.is_empty() {
            let (field, variant) = ignored.remove(0);
            let removed = self.remove_statewise(field, variant);

            // a space ignored only because of the removed space is no longer ignored
            let mutually_ignored = ignored
                .extract_if(.., |state| !is_ignored(self, *state))
                .collect::<Vec<_>>();

            diagnostics.extend(
                removed
                    .iter()
                    .flat_map(|space| &space.patterns)
                    .flat_map(|pattern| &pattern.entitlements)
                    .map(|(&implicated, entitlement)| {
                        diagnostic::ignored_entitlement(
                            self,
                            (field, variant),
                            &self[implicated],
                            entitlement,
                            &mutually_ignored,
                        )
                    }),
            );
        }

        diagnostics
    }

    /// Validate that the patterns of entitlement spaces are not [covered](crate::entitlement#covering) by another
    /// pattern of the same space.
    fn covered_patterns(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        self.iter_spaces().flat_map(move |(imposed, space)| {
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
    fn extraneous_entitlements(&self) -> impl Iterator<Item = Diagnostic<Warning>> {
        let uncovered_patterns = self.iter_spaces().flat_map(|(imposed, space)| {
            space
                .uncovered_patterns()
                .map(move |pattern| (imposed, space, pattern))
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

    /// Validate that sibling fields are *disjoint* (occupy no common region simultaneously). (*See
    /// [superpositioning](crate::field#superpositioning)*)
    fn field_overlaps(&self) -> impl Iterator<Item = Diagnostic<Error>> {
        self.iter_registers().flat_map(move |register| {
            let fields = self
                .fields(register)
                .filter(|field| self.fields.contains(field));
            let siblings = fields.map(|field| {
                let domain = *self[field].domain;

                // invariant: bit indices are at most `u8::MAX`, so the exclusive end fits in a wide word
                overlap::Sibling {
                    handle: field,
                    range: WideWord::from(domain.lsb())..WideWord::from(domain.msb()) + 1,
                }
            });

            overlap::shared_regions(siblings).filter_map(move |region| {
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
        })
    }

    /// Validate that the item imposing the provided [ontological](crate::entitlement#ontological) space can come into
    /// existence while the provided context is satisfied, adding the diagnostics to be emitted to the provided
    /// diagnostics, producing the requirements for the item to come into existence, namely the context combined with
    /// the patterns that are not [circular](crate::entitlement#circular-patterns). If the item cannot come into
    /// existence, returns `None`.
    fn existence_requirements(
        &self,
        imposed: ImposedSpace,
        context: &NormalSpace,
        diagnostics: &mut Diagnostics,
    ) -> Option<NormalSpace> {
        let Some(space) = self.written(imposed) else {
            // the item comes into existence as soon as the context is satisfied
            return Some(context.clone());
        };

        let satisfiable = self
            .satisfiable_patterns(imposed, context, diagnostics)
            .ok()?;
        // a state of the item can only be inhabited once the item exists
        let is_dependent = |&field: &FieldId| match imposed {
            ImposedSpace::PeripheralOntological(peripheral) => {
                self.enclosing_peripheral(field) == peripheral
            }
            ImposedSpace::FieldOntological(imposing) => field == imposing,
            _ => false,
        };

        let mut requirements = Vec::new();
        let mut circular = Vec::new();

        for pattern in space.uncovered_patterns() {
            let normal_pattern = NormalPattern::from(&**pattern);

            if !satisfiable.patterns().contains(&normal_pattern) {
                continue;
            }

            let required = NormalSpace::new([normal_pattern]).intersection(context);
            let mut dependent = BTreeSet::new();
            let is_independent = |pattern: &NormalPattern| {
                let mut fields = pattern.fields().filter(is_dependent).peekable();
                let independent = fields.peek().is_none();

                dependent.extend(fields);
                independent
            };

            let can_establish_existence = self
                .include_existence_conditions(&required, is_independent)
                .any(|pattern| pattern.satisfiable(self));

            if can_establish_existence {
                requirements.extend(required.patterns().cloned());
            } else {
                circular.push((pattern, dependent));
            }
        }

        if requirements.is_empty() {
            let dependent = circular
                .iter()
                .flat_map(|(.., dependent)| dependent)
                .copied()
                .collect::<BTreeSet<_>>();

            diagnostics.push(diagnostic::unsatisfiable_space(
                self,
                imposed,
                &[],
                &dependent,
            ));
            None?
        }

        diagnostics.extend(circular.into_iter().map(|(pattern, dependent)| {
            diagnostic::circular_pattern(self, imposed, pattern, &dependent)
        }));

        Some(NormalSpace::new(requirements))
    }

    /// Validate that the patterns of the provided space can be satisfied together with the provided context, adding the
    /// diagnostics to be emitted to the provided diagnostics, producing the space containing the patterns that can be,
    /// or the reason no pattern can be.
    ///
    /// *Note: [Covered](crate::entitlement#covering) patterns are not validated, as they are
    /// [reported](Self::covered_patterns) instead.*
    fn satisfiable_patterns(
        &self,
        imposed: ImposedSpace,
        context: &NormalSpace,
        diagnostics: &mut Diagnostics,
    ) -> Result<NormalSpace, Unsatisfiable> {
        let Some(space) = self.written(imposed) else {
            // an omitted space is a tautology
            return Ok(NormalSpace::tautology());
        };

        let constrains_software = !matches!(imposed, ImposedSpace::HardwareAffordance(..));

        let (satisfiable, unsatisfiable) =
            space
                .uncovered_patterns()
                .partition::<Vec<_>, _>(|pattern| {
                    let query = NormalSpace::new([NormalPattern::from(&***pattern)]);

                    if constrains_software {
                        !query.contradicts(context, self)
                    } else {
                        context.satisfiable_while([&query], self)
                    }
                });
        let validated = satisfiable.len() + unsatisfiable.len();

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
        if unexplained.len() == validated {
            diagnostics.push(diagnostic::unsatisfiable_space(
                self,
                imposed,
                &self.contradicting_ontological_spaces(imposed),
                &BTreeSet::new(),
            ));

            Err(Unsatisfiable::Contradictory)?
        }

        diagnostics.extend(
            unexplained
                .into_iter()
                .map(|pattern| diagnostic::unsatisfiable_pattern(self, imposed, pattern)),
        );

        if satisfiable.is_empty() {
            Err(Unsatisfiable::Unresolvable)?
        }

        Ok(NormalSpace::new(
            satisfiable
                .into_iter()
                .map(|pattern| NormalPattern::from(&**pattern)),
        ))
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

    /// Determine whether or not the provided field could inhabit the provided value *only* while
    /// [dynamic](crate::field#dynamic), even if the corresponding state didn't impose statewise entitlements, in
    /// which case those entitlements are [ignored](crate::entitlement#statewise).
    fn inhabits_only_while_dynamic(&self, field: FieldId, value: Word) -> bool {
        let inhabitation =
            NormalSpace::new(NormalPattern::entitling(field, BTreeSet::from([value])));

        !self.inhabitable_waiving_statewise(field, value)
            && NormalSpace::tautology().satisfiable_while([&inhabitation], self)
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

    /// Of the [ontological](crate::entitlement#ontological) entitlement spaces imposed by the enclosing field and
    /// peripheral, find the smallest combination contradicting the provided
    /// [statewise](crate::entitlement#statewise) entitlement space. If the space is not statewise, cannot be satisfied
    /// on its own, or is not contradicted by any combination, the combination is empty.
    fn contradicting_ontological_spaces(&self, imposed: ImposedSpace) -> Vec<ImposedSpace> {
        let ImposedSpace::Statewise(field, variant) = imposed else {
            return Vec::new();
        };
        let Some(statewise) = self.statewise.imposed((field, variant)) else {
            return Vec::new();
        };

        [
            ImposedSpace::PeripheralOntological(self.enclosing_peripheral(field)),
            ImposedSpace::FieldOntological(field),
        ]
        .into_iter()
        .filter(|&ontological| self.space(ontological).is_some())
        .powerset() // visits the smallest combinations first
        .find(|spaces| {
            let combined = spaces
                .iter()
                .filter_map(|&ontological| self.space(ontological))
                .fold(statewise.clone(), |combined, space| {
                    combined.intersection(space)
                });

            !combined.satisfiable(self)
        })
        .unwrap_or_default()
    }

    /// Determine whether the provided fields are [superpositioned](crate::field#superpositioning) or not.
    fn are_superpositioned(&self, field: FieldId, other: FieldId) -> bool {
        self.existence_condition(field)
            .contradicts(&self.existence_condition(other), self)
    }

    /// An iterator visiting all entitlement spaces of the graph as they were written, in the order of the
    /// [entitlement spaces](crate::Model::iter_entitlement_spaces) of the model.
    fn iter_spaces(&self) -> impl Iterator<Item = (ImposedSpace, &Spanned<Space>)> {
        self.iter_entitlement_spaces()
            .filter(|&(imposed, ..)| self.space(imposed).is_some())
    }

    /// The provided space as it was written. If the space was omitted, or the graph does not contain the space, returns
    /// `None`.
    fn written(&self, imposed: ImposedSpace) -> Option<&Spanned<Space>> {
        self.space(imposed).and_then(|_| imposed.written(self))
    }
}
