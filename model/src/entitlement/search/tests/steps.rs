//! The steps of the search.
//!
//! In the tables, a field the valuation deems dynamic is written `foo?`, where a state the valuation assigns a static
//! field is written `foo.A`.

mod five_entitlements;
mod no_entitlements;
mod one_entitlement;
mod three_entitlements;
mod two_entitlements;

use super::normal;
use crate::{
    Model, Word,
    entitlement::{
        algebra::{NormalSpace, Valuation},
        graph::EntitlementGraph,
        search::{
            Obligation::{self, Dynamic, Static},
            Search, Step,
        },
    },
    field::{FieldId, access_modality},
    tests::{enumerated_field, peripheral, register, requires, spanned},
};

/// The valuation and obligations of a [branch](super::super::Branch), omitting what the search infers from the
/// valuation.
#[derive(Debug, PartialEq)]
struct Branch<'a> {
    valuation: Valuation,
    obligations: Vec<Obligation<'a>>,
}

impl<'a> From<&super::super::Branch<'a>> for Branch<'a> {
    fn from(branch: &super::super::Branch<'a>) -> Self {
        Self {
            valuation: branch.valuation().clone(),
            obligations: branch.obligations.clone(),
        }
    }
}

/// The active branch of the provided search, if any.
fn active<'a>(search: &Search<'a>) -> Option<Branch<'a>> {
    search.active.as_ref().map(Branch::from)
}

/// The inactive branches of the provided search, the last of which the search resumes next.
fn inactive<'a>(search: &Search<'a>) -> Vec<Branch<'a>> {
    search.stack.iter().map(Branch::from).collect()
}

/// Create the valuation assigning each provided state, and deeming each provided field dynamic.
fn valuation<const N: usize, const M: usize>(
    assigned: [(FieldId, Word); N],
    dynamic: [FieldId; M],
) -> Valuation {
    let mut valuation = Valuation::from(assigned);

    for field in dynamic {
        valuation.deem_dynamic(field);
    }

    valuation
}
