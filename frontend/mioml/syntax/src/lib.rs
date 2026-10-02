//! The syntax of the MIOML language.

#![deny(missing_docs)]

pub mod ast;
pub mod delimiter;
pub mod diagnostic;
pub mod lexer;
pub mod parser;
pub mod token;
pub mod util;

mod validation;

use chumsky::{input::Input as _, prelude::*};

use crate::{
    ast::File,
    diagnostic::Diagnostics,
    token::Token,
    util::{SourceId, Span, Spanned},
};

/// [Lex](lexer) the source text of a file, producing the tokens in the order they were written.
pub fn lex(text: &str, source: SourceId) -> Vec<Spanned<Token<'_>>> {
    lexer::lexer()
        .parse(text.with_context(source))
        .into_output()
        .expect("expected lexing to be infallible")
}

/// Parse the source text of a file, [lexing](lexer), [balancing its delimiters](delimiter), and [parsing](parser)
/// it, then, where the delimiters were already balanced, validate the qualifiers, properties, and children of the
/// declarations the file contains.
///
/// *Note: The produced file does not contain the [comments](Token::Comment) of the source text.*
pub fn parse(text: &str, source: SourceId) -> (File<'_>, Diagnostics) {
    let end = Span {
        source,
        start: text.len(),
        end: text.len(),
    };

    let tokens = lex(text, source)
        .into_iter()
        .filter(|token| !matches!(**token, Token::Comment(..)))
        .collect::<Vec<_>>();

    let (tokens, mut diagnostics) = delimiter::balance(text, &tokens, end);
    let balanced = diagnostics.is_empty();

    let (file, failures) = parser::parser()
        .parse(tokens.split_spanned(end))
        .into_output_errors();

    diagnostics.extend(failures.into_iter().map(|failure| {
        let index = tokens.partition_point(|token| token.span.start < failure.span.start);

        failure.into_diagnostic(text, tokens[..index].last().copied())
    }));

    let file = file.expect("file parsing is infallible");

    // note: where delimiters are unbalanced, which declaration contains another is only a guess
    if balanced {
        diagnostics.extend(validation::validate(&file));
    }

    (file, diagnostics)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ::diagnostic::Kind as _;

    use crate::{diagnostic::Kind, parse};

    #[test]
    fn sources() {
        for (s, expected, expected_diagnostics) in [
            (
                "import foo\n\nregister bar @ 0x0",
                "import foo\n\nregister bar @ 0x0",
                [].as_slice(),
            ),
            (
                "register foo { field bar",
                "register foo {\n    field bar\n}",
                [(Kind::Unclosed, "unclosed `{`")].as_slice(),
            ),
            (
                "register foo {\n    field bar\n\nregister baz",
                "register foo {\n    field bar\n    register baz\n}",
                [(Kind::Unclosed, "unclosed `{`")].as_slice(),
            ),
            (
                "register foo { field bar @ , }",
                "register foo {\n    field bar\n        <error>\n}",
                [(Kind::Unexpected, "expected value, found `,`")].as_slice(),
            ),
            (
                "register foo } { field bar @ ,",
                "register foo {\n    field bar\n        <error>\n}",
                [
                    (Kind::Unexpected, "unexpected `}`"),
                    (Kind::Unclosed, "unclosed `{`"),
                    (Kind::Unexpected, "expected value, found `,`"),
                ]
                .as_slice(),
            ),
        ] {
            let (file, diagnostics) = parse(s, 0);

            similar_asserts::assert_eq!(
                expected: expected,
                found: file.to_string(),
                "expected the file parsed from {s:?} to display as {expected:?}",
            );
            similar_asserts::assert_eq!(
                expected: expected_diagnostics
                    .iter()
                    .map(|&(kind, message)| (kind.code(), message))
                    .collect::<Vec<_>>(),
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (diagnostic.id.code, diagnostic.message.as_str()))
                    .collect::<Vec<_>>(),
                "expected parsing {s:?} to emit the diagnostics of each stage, in order",
            );
        }
    }

    #[test]
    fn source() {
        let (file, diagnostics) = parse("register foo {", 7);

        similar_asserts::assert_eq!(
            expected: BTreeSet::from([7]),
            found: file
                .items
                .iter()
                .map(|item| item.span.source)
                .chain(
                    diagnostics
                        .iter()
                        .flat_map(|diagnostic| &diagnostic.occurrences)
                        .map(|occurrence| occurrence.primary_label.span.source),
                )
                .collect::<BTreeSet<_>>(),
            "expected the spans produced by parsing source `7` to point into source `7`",
        );
    }
}
