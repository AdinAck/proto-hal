//! Rich diagnostics emitted by multiple stages of the MIOML language.
//!
//! # Children
//!
//! A diagnostic may contain *children*, which are diagnostics detailing why the parent was emitted. A child keeps a
//! separate [`Id`], but is emitted only as part of the parent, so a child is not counted as a separate diagnostic.
//!
//! *Note: Children are nested one level deep, so a child contains no children.*
//!
//! # Occurrences
//!
//! A diagnostic contains one or more *occurrences*, each labelling a place in the source text the diagnostic originates
//! from. For example, a diagnostic stating that fields `foo` and `bar` have no reset contains an occurrence for each
//! field. An occurrence has a *primary label*, spanning the place itself, and *supporting labels*, spanning the items
//! it implicates. A place labelled more than once, such as the definition of an array with several erroneous elements,
//! is a single occurrence, with the supporting labels of each.
//!
//! When a diagnostic contains more than three occurrences, [rendering](Diagnostic::render) the diagnostic shows only
//! the first two and notes how many are elided, as a [conjunction] of more than three items does.
//!
//! # Severity
//!
//! The severity of a diagnostic is part of its type. A [`Diagnostic<Error>`](Error) is an error, and a
//! [`Diagnostic<Warning>`](Warning) is a warning, so a function states the severity of the diagnostics it takes and
//! produces in its signature. [`Diagnostics`] contain diagnostics of both severities, so each is
//! [degraded](Diagnostic::degrade) to a plain [`Diagnostic`], whose [`Severity`] is known only at run time.

#![deny(missing_docs)]

mod render;

use std::fmt::Display;

use derive_more::{Deref, DerefMut, Display, IntoIterator};
use source::Span;

/// The diagnostics emitted during evaluation, in the order they were emitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deref, DerefMut, IntoIterator)]
#[into_iterator(owned, ref)]
pub struct Diagnostics(Vec<Diagnostic>);

impl Diagnostics {
    /// Add the provided diagnostic.
    pub fn push(&mut self, diagnostic: Diagnostic<impl Into<Severity>>) {
        self.0.push(diagnostic.degrade());
    }

    /// Add the provided diagnostics.
    pub fn extend(
        &mut self,
        diagnostics: impl IntoIterator<Item = Diagnostic<impl Into<Severity>>>,
    ) {
        self.0
            .extend(diagnostics.into_iter().map(Diagnostic::degrade));
    }

    /// Emit the provided error, producing the proof of its emission.
    pub fn emit_error(&mut self, error: Diagnostic<Error>) -> ErrorEmitted {
        self.push(error);

        ErrorEmitted(())
    }

    /// Determine whether the diagnostics contain errors or not.
    pub fn contain_errors(&self) -> bool {
        self.iter()
            .any(|diagnostic| diagnostic.id.severity == Severity::Error)
    }

    /// A summary of how many errors and warnings the diagnostics contain, such as "2 errors, 1 warning". A severity
    /// with no diagnostics is left out.
    pub fn summary(&self) -> String {
        [(Severity::Error, "error"), (Severity::Warning, "warning")]
            .into_iter()
            .filter_map(|(severity, name)| {
                let count = self
                    .iter()
                    .filter(|diagnostic| diagnostic.id.severity == severity)
                    .count();

                match count {
                    0 => None,
                    1 => Some(format!("1 {name}")),
                    _ => Some(format!("{count} {name}s")),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Proof that an error was emitted, which only [emitting an error](Diagnostics::emit_error) produces.
///
/// What cannot be produced because of an error is represented by the proof in its place, so whatever depends on it can
/// tell that the cause is already reported.
///
/// *Note: Inspired by [`ErrorGuaranteed`] from the Rust compiler.*
///
/// [`ErrorGuaranteed`]: https://doc.rust-lang.org/nightly/nightly-rustc/rustc_errors/struct.ErrorGuaranteed.html
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ErrorEmitted(());

/// A diagnostic of [severity](crate#severity) `S`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic<S = Severity> {
    /// The diagnostic's [`Id`].
    pub id: Id<S>,
    /// The diagnostic's message.
    pub message: String,
    /// The diagnostic's [occurrences](crate#occurrences), of which there is at least one.
    pub occurrences: Vec<Occurrence>,
    /// The diagnostic's notes.
    pub notes: Vec<String>,
    /// The diagnostic's [children](crate#children).
    pub children: Vec<Diagnostic>,
}

impl Diagnostic<Error> {
    /// Create an error diagnostic with the provided occurrence, which may be a primary label alone.
    pub fn error(
        kind: impl Kind,
        message: impl Into<String>,
        occurrence: impl Into<Occurrence>,
    ) -> Self {
        Self::new(kind, Error, message, occurrence)
    }
}

impl Diagnostic<Warning> {
    /// Create a warning diagnostic with the provided occurrence, which may be a primary label alone.
    pub fn warning(
        kind: impl Kind,
        message: impl Into<String>,
        occurrence: impl Into<Occurrence>,
    ) -> Self {
        Self::new(kind, Warning, message, occurrence)
    }
}

impl<S> Diagnostic<S> {
    fn new<K: Kind>(
        kind: K,
        severity: S,
        message: impl Into<String>,
        occurrence: impl Into<Occurrence>,
    ) -> Self {
        Self {
            id: Id {
                severity,
                class: K::CLASS,
                code: kind.code(),
            },
            message: message.into(),
            occurrences: vec![occurrence.into()],
            notes: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Attach an occurrence to the diagnostic. If the diagnostic already contains an occurrence with the same primary
    /// label, the supporting labels that occurrence lacks are attached to it instead.
    pub fn occurrence(mut self, occurrence: Occurrence) -> Self {
        let existing = self
            .occurrences
            .iter_mut()
            .find(|existing| existing.primary_label == occurrence.primary_label);

        match existing {
            Some(existing) => {
                for label in occurrence.supporting_labels {
                    if !existing.supporting_labels.contains(&label) {
                        existing.supporting_labels.push(label);
                    }
                }
            }
            None => self.occurrences.push(occurrence),
        }

        self
    }

    /// Attach a supporting label to the first occurrence of the diagnostic.
    pub fn supporting_label(mut self, label: Label) -> Self {
        self.occurrences
            .first_mut()
            .expect("expected the diagnostic to contain at least one occurrence")
            .supporting_labels
            .push(label);
        self
    }

    /// Attach a note to the diagnostic.
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Attach a [child](crate#children) to the diagnostic.
    ///
    /// # Panics
    ///
    /// If the provided child contains children.
    pub fn child(mut self, child: Diagnostic<impl Into<Severity>>) -> Self {
        let child = child.degrade();

        assert!(
            child.children.is_empty(),
            "children may be nested at most one level deep"
        );

        self.children.push(child);
        self
    }

    /// Determine whether the diagnostic is of the provided kind or not.
    pub fn is<K: Kind>(&self, kind: K) -> bool {
        self.id.class == K::CLASS && self.id.code == kind.code()
    }
}

impl<S: Into<Severity>> Diagnostic<S> {
    /// Degrade the diagnostic to a type-erased [severity](crate#severity).
    pub fn degrade(self) -> Diagnostic {
        Diagnostic {
            id: Id {
                severity: self.id.severity.into(),
                class: self.id.class,
                code: self.id.code,
            },
            message: self.message,
            occurrences: self.occurrences,
            notes: self.notes,
            children: self.children,
        }
    }
}

/// Denotes a specific diagnostic message template.
pub trait Kind: Copy {
    /// The kind's class.
    const CLASS: Class;

    /// The kind's code within its class.
    fn code(self) -> Code;
}

/// A place in the source text a diagnostic originates from. (*See [occurrences](crate#occurrences)*)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Occurrence {
    /// The occurrence's primary label.
    pub primary_label: Label,
    /// The occurrence's supporting labels.
    pub supporting_labels: Vec<Label>,
}

impl Occurrence {
    /// Create an occurrence with the provided primary label.
    pub fn new(primary_label: Label) -> Self {
        Self {
            primary_label,
            supporting_labels: Vec::new(),
        }
    }

    /// Attach a supporting label to the occurrence.
    pub fn supporting_label(mut self, label: Label) -> Self {
        self.supporting_labels.push(label);
        self
    }
}

impl From<Label> for Occurrence {
    fn from(primary_label: Label) -> Self {
        Self::new(primary_label)
    }
}

/// A message attached to a source span.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Label {
    /// The label's message.
    pub message: String,
    /// The labelled span.
    pub span: Span,
}

impl Label {
    /// Create a diagnostic label.
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }
}

/// A diagnostic's identifier, such as `E1003`, encoding its severity, class, and code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display)]
#[display("{severity}{}{code}", *class as u8)]
pub struct Id<S = Severity> {
    /// The diagnostic's severity.
    pub severity: S,
    /// The diagnostic's class.
    pub class: Class,
    /// The diagnostic's code within its class.
    pub code: Code,
}

/// The diagnostic severity level, when known only at run time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display)]
pub enum Severity {
    /// An error diagnostic.
    #[display("{Error}")]
    Error,
    /// A warning diagnostic.
    #[display("{Warning}")]
    Warning,
}

impl From<Error> for Severity {
    fn from(_: Error) -> Self {
        Self::Error
    }
}

impl From<Warning> for Severity {
    fn from(_: Warning) -> Self {
        Self::Warning
    }
}

/// The [severity](crate#severity) of an error diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display)]
#[display("E")]
pub struct Error;

/// The [severity](crate#severity) of a warning diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display)]
#[display("W")]
pub struct Warning;

/// Indicates which stage of evaluation emitted the [diagnostic](Diagnostic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// Diagnostics emitted by lexing and parsing.
    Syntax = 1,
    /// Diagnostics emitted by device elaboration.
    Elaboration = 2,
    /// Diagnostics emitted by the validation of a device model.
    Validation = 3,
    /// Diagnostics emitted by the generation of a device interface.
    Codegen = 4,
}

/// A diagnostic code, pertaining to the diagnostic [`Kind`].
///
/// *Note: Codes are limited to three digits.*
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deref, Display)]
#[display("{_0:03}")]
pub struct Code(u16);

impl Code {
    /// Create a diagnostic code from an integer.
    ///
    /// # Panics
    ///
    /// If the provided code has more than three digits.
    ///
    /// Can be used in `const` contexts for compile-time validation:
    /// ```compile_fail
    /// # use proto_hal_diagnostic::Code;
    /// const { Code::new(1000) };
    /// ```
    pub const fn new(code: u16) -> Self {
        assert!(code <= 999, "codes may not exceed three digits");

        Self(code)
    }
}

/// Find the candidate closest in spelling to `found`, if any is close enough for `found` to likely be its misspelling.
///
/// *Note: As in rustc, a misspelling is within an edit distance of a third of its length, and at least one. A
/// transposition of adjacent characters is a single edit.*
pub fn closest<T: AsRef<str>>(found: &str, candidates: impl IntoIterator<Item = T>) -> Option<T> {
    let threshold = found.chars().count().max(3) / 3;

    candidates
        .into_iter()
        .map(|candidate| (strsim::osa_distance(found, candidate.as_ref()), candidate))
        .filter(|(distance, ..)| *distance <= threshold)
        .min_by_key(|(distance, ..)| *distance)
        .map(|(.., candidate)| candidate)
}

/// Join the provided items into a list with "and", for use in diagnostic messages, such as "`a`, `b`, and `c`". A list
/// of more than three items names only the first two, such as "`a`, `b`, and 2 others".
pub fn conjunction(items: impl IntoIterator<Item = impl Display>) -> String {
    let items = items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();

    let shown = abbreviate(&items);
    let elided = items.len() - shown.len();
    let others = (elided > 0).then(|| format!("{elided} others"));
    let items = shown.iter().cloned().chain(others).collect::<Vec<_>>();

    list(&items, "and")
}

/// Join the provided items into a list with "or", for use in diagnostic messages, such as "`a`, `b`, or `c`".
pub fn disjunction(items: impl IntoIterator<Item = impl Display>) -> String {
    let items = items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();

    list(&items, "or")
}

/// The items to show of those provided, namely all of them, or the first two if there are more than three.
fn abbreviate<T>(items: &[T]) -> &[T] {
    match items {
        [_, _, _, _, ..] => &items[..2],
        items => items,
    }
}

/// Join the provided items into a list with `word`, separating three or more with commas.
fn list(items: &[String], word: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} {word} {second}"),
        [rest @ .., last] => format!("{}, {word} {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use source::Span;

    use crate::{
        Class, Code, Diagnostic, Diagnostics, Id, Label, Occurrence, Severity, closest,
        conjunction, disjunction,
    };

    #[derive(Debug, Clone, Copy)]
    pub(super) enum Kind {
        Foo = 7,
        Bar,
    }

    impl crate::Kind for Kind {
        const CLASS: Class = Class::Syntax;

        fn code(self) -> Code {
            Code::new(self as _)
        }
    }

    #[test]
    fn diagnostic_id() {
        let error = Diagnostic::error(Kind::Foo, "foo", label(0));
        let warning = Diagnostic::warning(Kind::Foo, "foo", label(0));

        for (found, expected) in [
            (error.id.to_string(), "E1007"),
            (warning.id.to_string(), "W1007"),
            (error.degrade().id.to_string(), "E1007"),
            (warning.degrade().id.to_string(), "W1007"),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: found,
                "expected the id of a diagnostic of kind `Foo` to display as `{expected}`, whether or not its severity \
                 is part of its type",
            );
        }
    }

    #[test]
    fn kind_comparison() {
        let diagnostic = Diagnostic::error(Kind::Foo, "foo", label(0));

        similar_asserts::assert_eq!(
            expected: (true, false),
            found: (diagnostic.is(Kind::Foo), diagnostic.is(Kind::Bar)),
            "expected a diagnostic created with kind `Foo` to be of kind `Foo`, and not of kind `Bar`",
        );
    }

    #[test]
    fn occurrences() {
        let [foo, bar, baz, qux] = [0, 1, 2, 3].map(label);

        similar_asserts::assert_eq!(
            expected: vec![
                Occurrence {
                    primary_label: foo.clone(),
                    supporting_labels: vec![baz.clone()],
                },
                Occurrence {
                    primary_label: bar.clone(),
                    supporting_labels: vec![baz.clone(), qux.clone()],
                },
            ],
            found: Diagnostic::error(Kind::Foo, "foo", foo)
                .supporting_label(baz.clone())
                .occurrence(Occurrence::new(bar.clone()).supporting_label(baz.clone()))
                .occurrence(
                    Occurrence::new(bar)
                        .supporting_label(baz)
                        .supporting_label(qux),
                )
                .occurrences,
            "expected the label attached to the diagnostic to support its first occurrence, and the two occurrences \
             with primary label `bar` to be merged, containing each supporting label once",
        );
    }

    #[test]
    fn children() {
        let child = diagnostic(Kind::Bar);

        similar_asserts::assert_eq!(
            expected: vec![child.clone()],
            found: diagnostic(Kind::Foo).child(child).children,
            "expected a diagnostic to contain the child attached to it",
        );
    }

    #[test]
    #[should_panic(expected = "children may be nested at most one level deep")]
    fn grandchildren() {
        diagnostic(Kind::Foo).child(diagnostic(Kind::Bar).child(diagnostic(Kind::Bar)));
    }

    #[test]
    fn emit_error() {
        let mut diagnostics = Diagnostics::default();
        let error = Diagnostic::error(Kind::Foo, "foo", label(0));

        diagnostics.emit_error(error.clone());

        similar_asserts::assert_eq!(
            expected: vec![error.degrade()],
            found: diagnostics.into_iter().collect::<Vec<_>>(),
            "expected the diagnostics to contain the emitted error",
        );
    }

    #[test]
    fn contain_errors() {
        let error = diagnostic(Kind::Foo);
        let warning = Diagnostic::warning(Kind::Bar, "bar", label(0)).degrade();

        for (description, diagnostics, expected) in [
            ("no diagnostics", vec![], false),
            ("a warning", vec![warning.clone()], false),
            ("a warning and an error", vec![warning, error], true),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: Diagnostics(diagnostics).contain_errors(),
                "expected diagnostics to contain errors only when one of them is an error, given {description}",
            );
        }
    }

    #[test]
    fn summary() {
        let error = diagnostic(Kind::Foo);
        let warning = Diagnostic::warning(Kind::Bar, "bar", label(0)).degrade();

        for (diagnostics, expected) in [
            (vec![], ""),
            (vec![warning.clone()], "1 warning"),
            (vec![error.clone().child(error.clone())], "1 error"),
            (vec![error.clone(), warning, error], "2 errors, 1 warning"),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: Diagnostics(diagnostics).summary(),
                "expected the summary to count the diagnostics of each severity, without their children",
            );
        }
    }

    #[test]
    fn id() {
        for (id, expected) in [
            (
                Id {
                    severity: Severity::Error,
                    class: Class::Syntax,
                    code: Code::new(3),
                },
                "E1003",
            ),
            (
                Id {
                    severity: Severity::Warning,
                    class: Class::Syntax,
                    code: Code::new(42),
                },
                "W1042",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: id.to_string(),
                "expected display impl for {id:?} to produce `{expected}`",
            );
        }
    }

    #[test]
    fn three_digits() {
        similar_asserts::assert_eq!(
            expected: 999,
            found: *Code::new(999),
            "expected a code created from 999 to dereference to 999",
        );
    }

    #[test]
    #[should_panic(expected = "codes may not exceed three digits")]
    fn four_digits() {
        Code::new(1000);
    }

    #[test]
    fn misspellings() {
        for (found, expected) in [
            ("reed", Some("read")),
            ("regster", Some("register")),
            ("raed", Some("read")),
            ("rad", Some("read")),
            ("foo", None),
            ("ab", None),
        ] {
            similar_asserts::assert_eq!(
                expected: expected,
                found: closest(found, ["read", "write", "register"]),
                "expected `{found}` to be matched to the candidate it misspells, if any",
            );
        }
    }

    #[test]
    fn lists() {
        for (items, conjoined, disjoined) in [
            ([].as_slice(), "", ""),
            (["a"].as_slice(), "a", "a"),
            (["a", "b"].as_slice(), "a and b", "a or b"),
            (["a", "b", "c"].as_slice(), "a, b, and c", "a, b, or c"),
            (
                ["a", "b", "c", "d"].as_slice(),
                "a, b, and 2 others",
                "a, b, c, or d",
            ),
            (
                ["a", "b", "c", "d", "e"].as_slice(),
                "a, b, and 3 others",
                "a, b, c, d, or e",
            ),
        ] {
            similar_asserts::assert_eq!(
                expected: (conjoined.to_string(), disjoined.to_string()),
                found: (conjunction(items), disjunction(items)),
                "expected {items:?} to be joined into a conjunction and a disjunction",
            );
        }
    }

    pub(super) fn diagnostic(kind: Kind) -> Diagnostic {
        Diagnostic::error(kind, "foo", label(0)).degrade()
    }

    /// Create a label within the provided source.
    pub(super) fn label(source: usize) -> Label {
        Label::new(
            "label",
            Span {
                source,
                start: 0,
                end: 0,
            },
        )
    }
}
