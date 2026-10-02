//! Balancing of delimiters, between [lexing](crate::lexer) and [parsing](crate::parser).
//!
//! # Pairing
//!
//! When the delimiters of a file are unbalanced, there is more than one way to *pair* them, and each way finds a
//! different delimiter to be at fault. Pairing by nesting pairs a closing delimiter with the innermost opening
//! delimiter awaiting one. Where the closing delimiter of `bar` is missing, the closing delimiter of `foo` is paired
//! with `bar`, and `foo` is found unclosed:
//!
//! ```text
//! register foo {
//!     field bar {
//!         variant Baz ~ 0
//! }
//! ```
//!
//! Pairing by indentation also requires a closing delimiter beginning a line to be indented as the line of the opening
//! delimiter is, and so finds `bar` unclosed. The source text may be indented in any way, however, so delimiters are
//! paired by indentation only where doing so finds no more mistakes than pairing by nesting does.

use indexmap::IndexSet;

use crate::{
    diagnostic::{Diagnostic, Diagnostics, Error, Found, unclosed, unexpected},
    token::{At, By, In, LBrace, LBracket, Punctuation, RBrace, RBracket, Tilde, Token},
    util::{Span, Spanned},
};

/// Balance the delimiters of the provided tokens, lexed from the provided source text, so that opening delimiters have
/// closing delimiters. A missing closing delimiter is inserted into the produced tokens where it was expected, before
/// an outer closing delimiter or at the provided end, or for a list, before the first token a list cannot contain. A
/// closing delimiter without an opening delimiter is omitted from the produced tokens. (*See [pairing](self#pairing)*)
pub fn balance<'src>(
    text: &str,
    tokens: &[Spanned<Token<'src>>],
    end: Span,
) -> (Vec<Spanned<Token<'src>>>, Diagnostics) {
    let by_indentation = balance_by(tokens, end, |opening, closing| {
        let (indentation, preceding) = split_line(text, closing);

        !preceding.is_empty() || indentation == split_line(text, opening).0
    });
    let by_nesting = balance_by(tokens, end, |_, _| true);

    match by_indentation.1.len() <= by_nesting.1.len() {
        true => by_indentation,
        false => by_nesting,
    }
}

/// Balance the delimiters of the provided tokens, where `pairs` determines whether an opening and a closing delimiter
/// with the provided spans may be paired or not.
fn balance_by<'src>(
    tokens: &[Spanned<Token<'src>>],
    end: Span,
    pairs: impl Fn(Span, Span) -> bool,
) -> (Vec<Spanned<Token<'src>>>, Diagnostics) {
    // opening delimiters awaiting their closing delimiter, innermost last
    let mut open = Vec::<Open>::new();
    let mut balanced = Vec::with_capacity(tokens.len());
    let mut diagnostics = Diagnostics::default();

    for token in tokens {
        match **token {
            Token::Punctuation(opener @ (LBrace | LBracket)) => open.push(Open {
                delimiter: Spanned {
                    inner: opener,
                    span: token.span,
                },
                index: balanced.len(),
                limit: None,
            }),
            Token::Punctuation(closer @ (RBrace | RBracket)) => {
                let Some(index) = open.iter().rposition(|open| {
                    open.closer() == closer && pairs(open.delimiter.span, token.span)
                }) else {
                    diagnostics.push(unexpected(
                        token.span,
                        Found::Token(**token),
                        &IndexSet::new(),
                        &IndexSet::new(),
                    ));
                    continue;
                };

                for open in open.drain(index + 1..).rev() {
                    diagnostics.push(open.close(&mut balanced, token.span));
                }

                open.pop();
            }
            token => {
                if !may_reside_in_list(token)
                    && let Some(list) = open.iter().rposition(|open| *open.delimiter == LBracket)
                {
                    // the token, or the braces within the list which contain the token
                    let limit = open
                        .get(list + 1)
                        .map_or(balanced.len(), |braces| braces.index);

                    open[list].limit.get_or_insert(limit);
                }
            }
        }

        balanced.push(*token);
    }

    for open in open.into_iter().rev() {
        diagnostics.push(open.close(&mut balanced, end));
    }

    (balanced, diagnostics)
}

/// An opening delimiter awaiting its closing delimiter.
struct Open {
    /// The opening delimiter.
    delimiter: Spanned<Punctuation>,
    /// The index of the opening delimiter within the produced tokens.
    index: usize,
    /// The index of the first token that a list cannot contain within the produced tokens, if the opening delimiter
    /// begins a list and such a token was encountered.
    limit: Option<usize>,
}

impl Open {
    /// The corresponding closing delimiter.
    fn closer(&self) -> Punctuation {
        match *self.delimiter {
            LBracket => RBracket,
            _ => RBrace,
        }
    }

    /// Insert the missing closing delimiter into the provided tokens, with an empty span, before the limit, or at the
    /// end of the tokens, which precedes `next`. Produces the diagnostic to be emitted.
    fn close(self, balanced: &mut Vec<Spanned<Token>>, next: Span) -> Diagnostic<Error> {
        let index = self.limit.unwrap_or(balanced.len());
        let at = balanced.get(index).map_or(next, |token| token.span);
        let closer = self.closer();

        balanced.insert(
            index,
            Spanned {
                inner: Token::Punctuation(closer),
                span: Span {
                    end: at.start,
                    ..at
                },
            },
        );

        unclosed(
            self.delimiter,
            Spanned {
                inner: closer,
                span: at,
            },
        )
    }
}

/// Determine whether the provided token, other than a delimiter, may reside in a list or not.
fn may_reside_in_list(token: Token) -> bool {
    match token {
        Token::Keyword(keyword) => matches!(keyword, By | In),
        Token::Operator(operator) => !matches!(operator, At | Tilde),
        Token::Doc(..) | Token::FileDoc(..) => false,
        _ => true,
    }
}

/// Split the line of the provided span, up to the span, into its indentation and what follows the indentation.
fn split_line(text: &str, span: Span) -> (&str, &str) {
    let start = text[..span.start].rfind('\n').map_or(0, |index| index + 1);
    let line = &text[start..span.start];

    line.split_at(line.len() - line.trim_start().len())
}

#[cfg(test)]
mod tests {
    use ::diagnostic::Kind as _;
    use chumsky::{input::Input as _, prelude::*};
    use itertools::Itertools;

    use crate::{
        delimiter::balance,
        diagnostic::{Diagnostics, Kind},
        lexer::lexer,
        token::Token,
        util::{Span, Spanned},
    };

    /// The end of the provided source text.
    fn end(s: &str) -> Span {
        Span {
            source: 0,
            start: s.len(),
            end: s.len(),
        }
    }

    /// Lex the provided source text and balance the delimiters.
    fn lex(s: &'static str) -> (Vec<Spanned<Token<'static>>>, Diagnostics) {
        balance(
            s,
            &lexer().parse(s.with_context(0)).into_result().unwrap(),
            end(s),
        )
    }

    #[test]
    fn balanced() {
        for s in ["", "foo", "{ foo [ bar ] { } }", "[ [ ] ] { }"] {
            let (tokens, diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: s,
                found: tokens.iter().join(" "),
                "expected balancing `{s}` to leave the tokens unchanged",
            );
            similar_asserts::assert_eq!(
                expected: Vec::<&str>::new(),
                found: diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect_vec(),
                "expected balancing `{s}` to emit no diagnostics",
            );
        }
    }

    #[test]
    fn unbalanced() {
        for (s, expected, expected_diagnostics) in [
            (
                "foo { bar",
                "foo { bar }",
                [(Kind::Unclosed, "unclosed `{`")].as_slice(),
            ),
            (
                "foo [ bar",
                "foo [ bar ]",
                [(Kind::Unclosed, "unclosed `[`")].as_slice(),
            ),
            (
                "{ [",
                "{ [ ] }",
                [
                    (Kind::Unclosed, "unclosed `[`"),
                    (Kind::Unclosed, "unclosed `{`"),
                ]
                .as_slice(),
            ),
            (
                "{ foo [ bar }",
                "{ foo [ bar ] }",
                [(Kind::Unclosed, "unclosed `[`")].as_slice(),
            ),
            (
                "foo } bar",
                "foo bar",
                [(Kind::Unexpected, "unexpected `}`")].as_slice(),
            ),
            (
                "[ } ]",
                "[ ]",
                [(Kind::Unexpected, "unexpected `}`")].as_slice(),
            ),
        ] {
            let (tokens, diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: expected,
                found: tokens.iter().join(" "),
                "expected balancing `{s}` to produce `{expected}`",
            );
            similar_asserts::assert_eq!(
                expected: expected_diagnostics
                    .iter()
                    .map(|&(kind, message)| (kind.code(), message))
                    .collect_vec(),
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (diagnostic.id.code, diagnostic.message.as_str()))
                    .collect_vec(),
                "expected balancing `{s}` to emit a diagnostic for each delimiter inserted or removed",
            );
        }
    }

    #[test]
    fn lists() {
        for (s, expected) in [
            ("foo [ 0 @ bar", "foo [ 0 ] @ bar"),
            ("foo [ 0 { field }", "foo [ 0 ] { field }"),
            ("foo [ { 0 }, 1 field", "foo [ { 0 } , 1 ] field"),
        ] {
            let (tokens, diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: expected,
                found: tokens.iter().join(" "),
                "expected balancing `{s}` to close the list before the first token a list cannot contain",
            );
            similar_asserts::assert_eq!(
                expected: vec!["unclosed `[`"],
                found: diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect_vec(),
                "expected balancing `{s}` to emit a single diagnostic, for the unclosed list",
            );
        }
    }

    #[test]
    fn indentation() {
        for (s, expected, expected_diagnostic) in [
            (
                "foo {\n    bar {\n        baz\n}",
                "foo { bar { baz } }",
                ("unclosed `{`", 14..15),
            ),
            (
                "foo {\n    bar {\n        baz\n    bang {\n    }\n}",
                "foo { bar { baz bang { } } }",
                ("unclosed `{`", 14..15),
            ),
            (
                "foo {\n    bar\n    }\n    baz\n}",
                "foo { bar baz }",
                ("unexpected `}`", 18..19),
            ),
        ] {
            let (tokens, diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: expected,
                found: tokens.iter().join(" "),
                "expected balancing {s:?} to produce `{expected}`",
            );
            similar_asserts::assert_eq!(
                expected: vec![expected_diagnostic],
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (
                        diagnostic.message.as_str(),
                        diagnostic.occurrences[0].primary_label.span.range()
                    ))
                    .collect_vec(),
                "expected balancing {s:?} to emit a single diagnostic, labelling the delimiter whose indentation has \
                 no counterpart",
            );
        }
    }

    #[test]
    fn irregular_indentation() {
        for s in [
            "foo {\n    bar {\n}\n    }",
            "foo {\n  bar {\n} }",
            "foo {\n    }",
        ] {
            let (.., diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: Vec::<&str>::new(),
                found: diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect_vec(),
                "expected balancing {s:?} to emit no diagnostics, as the delimiters are balanced regardless of their \
                 indentation",
            );
        }
    }

    #[test]
    fn spans() {
        for (s, token_spans, label_spans) in [
            ("{", [0..1, 1..1].as_slice(), (0..1, 1..1)),
            ("{ [ }", [0..1, 2..3, 4..4, 4..5].as_slice(), (2..3, 4..5)),
            ("[ foo @", [0..1, 2..5, 6..6, 6..7].as_slice(), (0..1, 6..7)),
        ] {
            let (tokens, diagnostics) = lex(s);

            similar_asserts::assert_eq!(
                expected: token_spans.to_vec(),
                found: tokens.iter().map(|token| token.span.range()).collect_vec(),
                "expected balancing `{s}` to insert a closing delimiter with an empty span where it was expected",
            );
            similar_asserts::assert_eq!(
                expected: vec![label_spans],
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (
                        diagnostic.occurrences[0].primary_label.span.range(),
                        diagnostic.occurrences[0].supporting_labels[0].span.range()
                    ))
                    .collect_vec(),
                "expected the diagnostic emitted by balancing `{s}` to label the opening delimiter, and where the \
                 closing delimiter was expected",
            );
        }
    }
}
