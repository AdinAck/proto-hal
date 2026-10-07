mod five_entitlements;
mod no_entitlements;
mod one_entitlement;
mod three_entitlements;
mod two_entitlements;

use super::normal;
use crate::{
    Model,
    entitlement::{
        algebra::NormalSpace,
        search::{Branch, Search, Step},
    },
    field::access_modality,
    tests::{enumerated_field, peripheral, register, requires, spanned},
    validation::Validation,
};
