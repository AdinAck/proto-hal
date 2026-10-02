//! Parsing of [sets](Set) and their [entries](Entry).

use chumsky::prelude::*;

use super::{Error, Input, iteration::range, recovery::parsed_entry, value::value};
use crate::{
    ast::set::{Entry, Set},
    diagnostic::Expected,
    token::token,
    util::{Parsed, Spanned},
};

/// A [`Set`].
///
/// ```text
/// set ::= "{" set_entry ("," set_entry)* ","? "}"
/// ```
pub(super) fn set<'tokens, 'src: 'tokens>()
-> impl Parser<'tokens, Input<'tokens, 'src>, Set<Entry<'src>>, Error<'src>> + Clone {
    set_of(entry())
}

/// A [`Set`], where the provided parser parses each entry.
pub(super) fn set_of<'tokens, 'src: 'tokens, E: 'tokens>(
    entry: impl Parser<'tokens, Input<'tokens, 'src>, E, Error<'src>> + Clone + 'tokens,
) -> impl Parser<'tokens, Input<'tokens, 'src>, Set<E>, Error<'src>> + Clone {
    entries(parsed_entry(entry, just(token![RBrace]).ignored()))
        // note: a set that fails to parse entry by entry, such as for a missing comma, is a set of one error
        .recover_with(via_parser(nested_delimiters(
            token![LBrace],
            token![RBrace],
            [(token![LBracket], token![RBracket])],
            |span| Set {
                entries: vec![Spanned {
                    inner: Parsed::Error,
                    span,
                }],
            },
        )))
}

/// A [`Set`], without recovery from failures, for where a `{` that does not begin a set may begin something else.
pub(super) fn attempted_set<'tokens, 'src: 'tokens>()
-> impl Parser<'tokens, Input<'tokens, 'src>, Set<Entry<'src>>, Error<'src>> + Clone {
    entries(entry().map(Parsed::Node).spanned())
}

/// The braced, comma-separated entries of a [`Set`], each parsed by `entry`.
fn entries<'tokens, 'src: 'tokens, E: 'tokens>(
    entry: impl Parser<'tokens, Input<'tokens, 'src>, Spanned<Parsed<E>>, Error<'src>> + Clone,
) -> impl Parser<'tokens, Input<'tokens, 'src>, Set<E>, Error<'src>> + Clone {
    entry
        .separated_by(just(token![,]))
        .at_least(1)
        .allow_trailing()
        .collect()
        .delimited_by(just(token![LBrace]), just(token![RBrace]))
        .map(|entries| Set { entries })
}

/// A set [`Entry`].
///
/// ```text
/// set_entry ::= range | value
/// ```
pub(super) fn entry<'tokens, 'src: 'tokens>()
-> impl Parser<'tokens, Input<'tokens, 'src>, Entry<'src>, Error<'src>> + Clone {
    choice((range().map(Entry::Range), value().map(Entry::Value))).labelled(Expected::SetEntry)
}

#[cfg(test)]
mod tests {
    use crate::parser::{set::set, tests::parse};

    #[test]
    fn sets() {
        for s in ["{A}", "{A, B}", "{1, 3..=5}"] {
            similar_asserts::assert_eq!(
                expected: s,
                found: parse!(set(), s).unwrap().to_string(),
                "expected display impl for `{s}` to reproduce the source text",
            );
        }
    }

    #[test]
    fn trailing_comma() {
        let s = "{a, b,}";

        similar_asserts::assert_eq!(
            expected: "{a, b}",
            found: parse!(set(), s).unwrap().to_string(),
            "expected display impl for the set parsed from `{s}` to omit the trailing comma",
        );
    }

    #[test]
    fn reject() {
        for s in ["{}", "{0, ...}", "{0", "[0]", "{[0, 1]}", "{{1, 2}}"] {
            similar_asserts::assert_eq!(
                expected: None,
                found: parse!(set(), s).ok().map(|set| set.to_string()),
                "expected parsing `{s}` as a set to fail",
            );
        }
    }
}
