//! [Sets](Set) and their [entries](Entry).

use std::fmt::{self, Display};

use derive_more::Display;
use itertools::Itertools;

use super::{Range, Value};
use crate::util::{Parsed, Spanned};

/// A braced set, such as `{A, B}` or `{1, 3..=5}`. (*See [`Entry`] and [`Access`](super::Access)*)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set<E> {
    /// The entries.
    pub entries: Vec<Spanned<Parsed<E>>>,
}

/// An entry of a [`Set`], such as `A` or `3..=5`.
#[derive(Debug, Clone, PartialEq, Eq, Display)]
pub enum Entry<'src> {
    /// A [`Range`].
    Range(Range<'src>),
    /// A [`Value`].
    Value(Value<'src>),
}

impl<E: Display> Display for Set<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{{}}}", self.entries.iter().format(", "))
    }
}
