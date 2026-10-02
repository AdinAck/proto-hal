//! Parsing of [names](crate::ast::Name).

use chumsky::{input::InputRef, prelude::*};

use super::{
    Error, Input, ident,
    iteration::variable,
    list::list,
    set::{attempted_set, set},
};
use crate::{
    ast::{Fragment, Name},
    token::{Token, token},
    util::Spanned,
};

/// A [`Name`] of a declaration or an interrupt. A `{` ends the name, as sets and insertions refer to existing items,
/// and so appear only in the [names of paths](path_name).
///
/// ```text
/// name ::= (IDENT | list)+
/// ```
pub(super) fn name<'tokens, 'src: 'tokens>()
-> impl Parser<'tokens, Input<'tokens, 'src>, Name<'src>, Error<'src>> + Clone {
    fragments(&[FragmentKind::Text, FragmentKind::List])
}

/// A [`Name`] within a path.
///
/// ```text
/// path_name ::= (IDENT | list | set | "[" variable "]")+
/// ```
pub(super) fn path_name<'tokens, 'src: 'tokens>()
-> impl Parser<'tokens, Input<'tokens, 'src>, Name<'src>, Error<'src>> + Clone {
    // note: an insertion comes before a list, as a list would otherwise recover from it
    fragments(&[
        FragmentKind::Text,
        FragmentKind::Insertion,
        FragmentKind::List,
        FragmentKind::Set,
    ])
}

/// A [`Name`] of the provided kinds of fragment. Adjacent [fragments](Fragment) are of different kinds, so a fragment
/// of the same kind as the one before it ends the name, as does a `{` that does not begin a set, i.e. a body.
fn fragments<'tokens, 'src: 'tokens>(
    kinds: &'static [FragmentKind],
) -> impl Parser<'tokens, Input<'tokens, 'src>, Name<'src>, Error<'src>> + Clone {
    let first = kinds.iter().map(|&kind| {
        fragment(kind)
            .spanned()
            .then(following(kind, kinds))
            .boxed()
    });

    choice(first.collect::<Vec<_>>()).map(|(first, following)| Name {
        fragments: [first].into_iter().chain(following).collect(),
    })
}

/// The [fragments](Fragment) following a fragment of the kind `last`, of the provided kinds, which may be none.
fn following<'tokens, 'src: 'tokens>(
    last: FragmentKind,
    kinds: &'static [FragmentKind],
) -> impl Parser<'tokens, Input<'tokens, 'src>, Vec<Spanned<Fragment<'src>>>, Error<'src>> + Clone {
    custom(move |input| {
        let mut last = last;
        let mut fragments = Vec::new();

        while let Some(&next) = kinds.iter().find(|kind| kind.begins(input))
            && next != last
        {
            let before = input.save();

            let fragment = match next {
                FragmentKind::Set => attempted_set().map(Fragment::Set).boxed(),
                next => fragment(next).boxed(),
            };

            match input.parse(fragment.spanned()) {
                Ok(fragment) => {
                    last = next;
                    fragments.push(fragment);
                }
                // such as a body's `{`, which does not begin a set
                Err(..) => {
                    input.rewind(before);
                    break;
                }
            }
        }

        Ok(fragments)
    })
}

/// A [`Fragment`] of the provided kind.
///
/// ```text
/// fragment ::= IDENT | list | set | "[" variable "]"
/// ```
fn fragment<'tokens, 'src: 'tokens>(
    kind: FragmentKind,
) -> impl Parser<'tokens, Input<'tokens, 'src>, Fragment<'src>, Error<'src>> + Clone {
    match kind {
        FragmentKind::Text => ident().map(Fragment::Text).boxed(),
        FragmentKind::List => list().map(Fragment::List).boxed(),
        FragmentKind::Set => set().map(Fragment::Set).boxed(),
        FragmentKind::Insertion => variable()
            .delimited_by(just(token![LBracket]), just(token![RBracket]))
            .map(Fragment::Insertion)
            .boxed(),
    }
}

/// A fragment kind identifies the variant of a [`Fragment`], without its contents.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FragmentKind {
    Text,
    List,
    Set,
    Insertion,
}

impl FragmentKind {
    /// Determine whether the input begins with a fragment of this kind or not, from its first tokens.
    ///
    /// *Note: An insertion also begins as a list does.*
    fn begins<'tokens, 'src: 'tokens>(
        self,
        input: &mut InputRef<'tokens, '_, Input<'tokens, 'src>, Error<'src>>,
    ) -> bool {
        let before = input.save();
        let first = input.next();
        let second = input.next();
        input.rewind(before);

        match self {
            Self::Text => matches!(first, Some(Token::Ident(..))),
            Self::List => first == Some(token![LBracket]),
            Self::Set => first == Some(token![LBrace]),
            Self::Insertion => (first, second) == (Some(token![LBracket]), Some(token![#])),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ast::Fragment,
        diagnostic::Found,
        parser::{
            name::{name, path_name},
            tests::parse,
        },
        token::{Ident, ident, token},
        util::{Span, Spanned},
    };

    #[test]
    fn names() {
        for s in [
            "foo",
            "foo[a, b, c]",
            "foo[0..16]",
            "foo[1..=3]bar",
            "[Foo, Bar]",
            "foo[12, 345]_bar",
            "foo[0..=5, ... in #bar]baz",
        ] {
            similar_asserts::assert_eq!(
                expected: s,
                found: parse!(name(), s).unwrap().to_string(),
                "expected display impl for `{s}` to reproduce the source text",
            );
        }
    }

    #[test]
    fn path_names() {
        for s in [
            "foo",
            "foo[a, b, c]",
            "foo[#bar]baz",
            "foo{1, 2}",
            "{Foo, Bar}",
        ] {
            similar_asserts::assert_eq!(
                expected: s,
                found: parse!(path_name(), s).unwrap().to_string(),
                "expected display impl for `{s}` to reproduce the source text",
            );
        }
    }

    #[test]
    fn spans() {
        let s = "foo[1..=3]bar";

        let name = parse!(name(), s).unwrap();

        similar_asserts::assert_eq!(
            expected: vec![0..3, 3..10, 10..13],
            found: name
                .fragments
                .iter()
                .map(|fragment| fragment.span.range())
                .collect::<Vec<_>>(),
            "expected the spans produced by parsing `{s}` to correspond to the name fragments",
        );
    }

    #[test]
    fn insertion() {
        let s = "foo[#bar]baz";

        let name = parse!(path_name(), s).unwrap();

        similar_asserts::assert_eq!(
            expected: &Fragment::Insertion(Spanned {
                inner: Ident("bar"),
                span: Span {
                    source: 0,
                    start: 5,
                    end: 8,
                },
            }),
            found: &*name.fragments[1],
            "expected `[#bar]` in `{s}` to be parsed as an insertion of the variable `bar`",
        );
    }

    #[test]
    fn whitespace() {
        for (s, expected) in [
            ("foo [a]", "foo[a]"),
            ("foo[a]  bar", "foo[a]bar"),
            ("foo [1..=3] bar", "foo[1..=3]bar"),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: parse!(name(), s).unwrap().to_string(),
                "expected display impl for the name parsed from `{s}` to omit the whitespace",
            );
        }
    }

    #[test]
    fn adjacent_fragments() {
        for (s, found) in [
            ("foo bar", ident!["bar"]),
            ("foo[a][b]", token![LBracket]),
            ("{a}{b}", token![LBrace]),
        ] {
            similar_asserts::assert_eq!(
                expected: vec![Found::Token(found)],
                found: parse!(path_name(), s)
                    .unwrap_err()
                    .into_iter()
                    .map(|failure| failure.found)
                    .collect::<Vec<_>>(),
                "expected a fragment of the same kind as the fragment before it to end the name in `{s}`",
            );
        }
    }

    #[test]
    fn reject() {
        for s in [
            "",
            "0",
            "#foo",
            "foo.bar",
            "foo@",
            "foo[#bar]",
            "foo{a, b}",
            "{a, b}",
        ] {
            similar_asserts::assert_eq!(
                expected: None,
                found: parse!(name(), s).ok().map(|name| name.to_string()),
                "expected parsing `{s}` as a name to fail",
            );
        }
    }

    #[test]
    fn reject_path_name() {
        for s in ["foo[#bar, a]", "foo[0, #bar]", "foo{#bar}"] {
            similar_asserts::assert_eq!(
                expected: None,
                found: parse!(path_name(), s).ok().map(|name| name.to_string()),
                "expected parsing `{s}` as the name of a path to fail",
            );
        }
    }
}
