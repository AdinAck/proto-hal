//! Failures emitted by the parser.

use chumsky::{DefaultExpected, error::Error, label::LabelError, util::MaybeRef};
use indexmap::IndexSet;

use crate::{
    diagnostic::{self, Diagnostic, Expected, Found},
    parser::Input,
    token::{Keyword, Token},
    util::{Span, Spanned},
};

/// A parse failure captures the set of expected symbols along with the erroneously encountered symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure<'src> {
    /// The erroneously encountered symbol.
    pub found: Found<'src>,
    /// The list of expected symbols.
    pub expected: IndexSet<Expected<'src>>,
    /// The keywords attempted by previous failed parsers, so that near misses only suggest contextually applicable
    /// keywords.
    ///
    /// *Note: Attempted keywords are retained even during a re-labelling, to keep a record of the applicable keywords.*
    pub keywords: IndexSet<Keyword>,
    /// The span of the erroneously encountered symbol.
    pub span: Span,
}

impl<'src> Failure<'src> {
    /// Create a failure.
    fn new(found: Found<'src>, expected: IndexSet<Expected<'src>>, span: Span) -> Self {
        let keywords = expected
            .iter()
            .filter_map(|expected| match expected {
                Expected::Token(Token::Keyword(keyword)) => Some(*keyword),
                _ => None,
            })
            .collect();

        Self {
            found,
            expected,
            keywords,
            span,
        }
    }

    /// Convert the failure into a [`Diagnostic`], given the source text and the token before the erroneously
    /// encountered symbol, if any.
    ///
    /// The mistake is not always the encountered symbol. For example, parsing the following source text fails at the
    /// second `field`, where a value is expected:
    ///
    /// ```text
    /// field foo @
    /// field bar
    /// ```
    ///
    /// The second `field` correctly starts another declaration, and the mistake is the *incomplete* line before it,
    /// which ends where a value is still expected. The diagnostic therefore labels the end of the incomplete line. In
    /// `field foo @ ,`, the mistake is the comma, so the diagnostic labels the comma.
    pub fn into_diagnostic(
        self,
        text: &str,
        previous: Option<Spanned<Token>>,
    ) -> Diagnostic<diagnostic::Error> {
        match previous.filter(|previous| self.follows_incomplete_line(text, previous.span)) {
            Some(previous) => diagnostic::incomplete(previous, &self.expected),
            None => diagnostic::unexpected(self.span, self.found, &self.expected, &self.keywords),
        }
    }

    /// Given the source text and the span of the token before the encountered symbol, determine whether the encountered
    /// symbol follows an incomplete line or not.
    fn follows_incomplete_line(&self, text: &str, previous: Span) -> bool {
        // note: the end of the input and inserted closing delimiters have empty spans, as they are not written
        let follows_line =
            self.span.range().is_empty() || text[previous.end..self.span.start].contains('\n');
        // an identifier is likely a misspelling of what was expected
        let misspelled = matches!(self.found, Found::Token(Token::Ident(..)));
        // where a node may begin, the line before it is complete
        let complete = self.expected.iter().any(|expected| {
            matches!(
                expected,
                Expected::Property | Expected::Declaration | Expected::Interrupt
            )
        });

        follows_line && !misspelled && !complete
    }
}

impl<'tokens, 'src> Error<'tokens, Input<'tokens, 'src>> for Box<Failure<'src>> {
    fn merge(mut self, other: Self) -> Self {
        // note: `found` must be the same for both failures so no merge is needed

        self.expected.extend(other.expected);
        self.keywords.extend(other.keywords);
        self
    }
}

impl<'tokens, 'src> LabelError<'tokens, Input<'tokens, 'src>, DefaultExpected<'tokens, Token<'src>>>
    for Box<Failure<'src>>
{
    fn expected_found<E: IntoIterator<Item = DefaultExpected<'tokens, Token<'src>>>>(
        expected: E,
        found: Option<MaybeRef<'tokens, Token<'src>>>,
        span: Span,
    ) -> Self {
        Box::new(Failure::new(
            into_found(found),
            expected
                .into_iter()
                .filter_map(|expected| match expected {
                    DefaultExpected::Token(token) => Some(Expected::Token(*token)),
                    DefaultExpected::EndOfInput | DefaultExpected::NothingElse => {
                        Some(Expected::End)
                    }
                    _ => None,
                })
                .collect(),
            span,
        ))
    }
}

impl<'tokens, 'src> LabelError<'tokens, Input<'tokens, 'src>, Expected<'src>>
    for Box<Failure<'src>>
{
    fn expected_found<E: IntoIterator<Item = Expected<'src>>>(
        expected: E,
        found: Option<MaybeRef<'tokens, Token<'src>>>,
        span: Span,
    ) -> Self {
        Box::new(Failure::new(
            into_found(found),
            expected.into_iter().collect(),
            span,
        ))
    }

    fn label_with(&mut self, label: Expected<'src>) {
        // note: replaces the label for the expected symbol, retaining the keywords attempted by previous failed parsers
        self.expected = IndexSet::from([label]);
    }
}

/// Convert what chumsky found into a [`Found`].
fn into_found<'tokens, 'src>(found: Option<MaybeRef<'tokens, Token<'src>>>) -> Found<'src> {
    match found {
        Some(token) => Found::Token(*token),
        None => Found::End,
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        parse,
        parser::{tests::parse, value::value},
    };

    #[test]
    fn into_diagnostic() {
        let failures = parse!(value(), "@").unwrap_err();

        similar_asserts::assert_eq!(
            expected: vec!["expected literal or identifier, found `@`"],
            found: failures
                .into_iter()
                .map(|failure| failure.into_diagnostic("@", None).message)
                .collect::<Vec<_>>(),
            "expected the failures of parsing `@` as a value to merge into a single diagnostic naming each alternative",
        );
    }

    #[test]
    fn incomplete_lines() {
        for (s, message, span) in [
            ("field foo @\nfield bar", "expected value after `@`", 11..11),
            (
                "field foo @ // baz\nfield bar",
                "expected value after `@`",
                11..11,
            ),
            ("field foo @\n", "expected value after `@`", 11..11),
            (
                "field foo requires bar.\nfield baz",
                "expected path segment after `.`",
                23..23,
            ),
            (
                "register foo {\n    store\n}",
                "expected qualifier or declaration kind after `store`",
                24..24,
            ),
        ] {
            let (.., diagnostics) = parse(s, 0);

            similar_asserts::assert_eq!(
                expected: vec![(message, span)],
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (
                        diagnostic.message.as_str(),
                        diagnostic.occurrences[0].primary_label.span.range()
                    ))
                    .collect::<Vec<_>>(),
                "expected parsing {s:?} to emit a diagnostic labelling the end of the incomplete line",
            );
        }
    }

    #[test]
    fn erroneous_tokens() {
        for (s, message, span) in [
            (
                "register reset @ 0x0",
                "expected name, found keyword `reset`",
                9..14,
            ),
            (
                "register foo {\n    field bar @ 0\n    import baz\n}",
                "expected `:`, property, `{`, or declaration, found keyword `import`",
                37..43,
            ),
            (
                "schema foo {\n    /// Bar.\n    varian Bar ~ 0\n}",
                "expected qualifier or declaration kind, found `varian`",
                30..36,
            ),
        ] {
            let (.., diagnostics) = parse(s, 0);

            similar_asserts::assert_eq!(
                expected: vec![(message, span)],
                found: diagnostics
                    .iter()
                    .map(|diagnostic| (
                        diagnostic.message.as_str(),
                        diagnostic.occurrences[0].primary_label.span.range()
                    ))
                    .collect::<Vec<_>>(),
                "expected parsing {s:?} to emit a diagnostic labelling the erroneous token",
            );
        }
    }
}
