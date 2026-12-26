//! The mutations of fields that the entries of a gate entail.

use model::{
    Model, Word,
    entitlement::{Entitlement, Space},
    field::FieldId,
};

use super::interaction::{Interaction, Kind};
use crate::fields;

/// The potential mutation of a field, entailed by an entry of the gate.
///
/// An entry entails the mutation of:
/// 1. the field the entry writes to or transitions, and
/// 2. each field that may become [volatile](model::entitlement#hardware-affordance) as a result, as hardware may then
///    mutate the field
///
/// For example, if hardware may write to `bar` while `foo` inhabits `A`, the entry `foo(foo) => A` entails the mutation
/// of both `foo` and `bar`. The gate must thus satisfy the entitlements that either mutation may leave
/// unsatisfied, and contain the fields imposing them.
#[derive(Debug, Clone, Copy)]
pub struct Mutation<'a> {
    /// The field potentially mutated.
    pub field: FieldId,
    /// The value the field inhabits after the mutation. If the value can be determined only by the type-system or at
    /// run time, is `None`.
    pub value: Option<Word>,
    /// The interaction entailing the mutation.
    pub cause: &'a Interaction<'a>,
}

impl<'a> Mutation<'a> {
    /// The mutations entailed by the provided writes and transitions, which are simultaneous.
    pub fn entailed_by(
        interactions: impl IntoIterator<Item = &'a Interaction<'a>>,
        model: &Model,
    ) -> Vec<Self> {
        let mut mutations = interactions
            .into_iter()
            .map(|interaction| Self {
                field: interaction.field,
                value: match &interaction.kind {
                    Kind::Static(state) => state.value(model),
                    Kind::Read | Kind::View | Kind::Dynamic(..) => None,
                },
                cause: interaction,
            })
            .collect::<Vec<_>>();
        let mut index = 0;

        while let Some(&mutation) = mutations.get(index) {
            for field in fields(model) {
                // a statically transitioned field remains static, so hardware cannot write to the field
                let is_mutated = mutations.iter().any(|mutation| mutation.field == field);

                if !is_mutated && mutation.may_satisfy_haes(field, model) {
                    mutations.push(Self {
                        field,
                        value: None,
                        ..mutation
                    });
                }
            }

            index += 1;
        }

        mutations
    }

    /// Determine whether the mutation may leave the statewise entitlements the provided field imposes unsatisfied or
    /// not. A mutation of the field itself may do so, as the new state may impose other entitlements.
    pub fn may_leave_ses_unsatisfied(&self, imposing: FieldId, model: &Model) -> bool {
        let spaces = &model[imposing].statewise_entitlements;

        (self.field == imposing && !spaces.is_empty())
            || spaces
                .values()
                .flat_map(|space| self.entitlements(space))
                .any(|entitlement| self.value.is_none_or(|value| !entitles(entitlement, value)))
    }

    /// Determine whether the mutation may satisfy the hardware affordance entitlement space of the provided field or
    /// not. A mutation of the field itself may do so, as the space may entitle the new state.
    pub fn may_satisfy_haes(&self, imposing: FieldId, model: &Model) -> bool {
        let Some(space) = &model[imposing].hardware_affordance_entitlements else {
            return false;
        };

        self.field == imposing
            || self
                .entitlements(space)
                .any(|entitlement| self.value.is_none_or(|value| entitles(entitlement, value)))
    }

    /// An iterator visiting all entitlements of the provided space implicating the field.
    fn entitlements<'s>(&self, space: &'s Space) -> impl Iterator<Item = &'s Entitlement> {
        let field = self.field;

        space
            .patterns
            .iter()
            .filter_map(move |pattern| pattern.entitlements.get(&field))
            .map(|entitlement| &**entitlement)
    }
}

/// Determine whether the provided entitlement entitles the provided state or not.
fn entitles(entitlement: &Entitlement, state: Word) -> bool {
    entitlement.states().any(|entitled| *entitled == state)
}
