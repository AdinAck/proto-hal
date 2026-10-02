//! Rendering [diagnostics](Diagnostic) as text for a terminal.

use std::iter;

use annotate_snippets::{AnnotationKind, Group, Level, Renderer, Snippet, Title};
use indexmap::IndexMap;
use source::{SourceId, Sources};

use crate::{Diagnostic, Label, Severity, abbreviate};

impl Diagnostic {
    /// Render the diagnostic as styled text for a terminal, quoting the labelled lines of the provided sources.
    ///
    /// # Panics
    ///
    /// If a label spans a file the provided sources do not contain.
    pub fn render(&self, sources: &Sources) -> String {
        Renderer::styled().render(&self.report(sources))
    }

    /// The diagnostic and its [children](crate#children), in the form the renderer accepts.
    fn report<'a>(&'a self, sources: &'a Sources) -> Vec<Group<'a>> {
        let level = match self.id.severity {
            Severity::Error => Level::ERROR,
            Severity::Warning => Level::WARNING,
        };

        let children = self
            .children
            .iter()
            .map(|child| child.group(Level::INFO.secondary_title(&child.message), sources));

        iter::once(self.group(level.primary_title(&self.message), sources))
            .chain(children)
            .collect()
    }

    /// The labels and notes of the diagnostic, beneath the provided title.
    fn group<'a>(&'a self, title: Title<'a>, sources: &'a Sources) -> Group<'a> {
        let snippets = self.labels().into_iter().map(|(source, labels)| {
            let file = &sources[source];
            let annotations = labels
                .into_iter()
                .map(|(kind, label)| kind.span(label.span.range()).label(&label.message));

            Snippet::source(&file.text)
                .path(file.path.to_string_lossy())
                .annotations(annotations)
        });
        let elision = self.elision().map(|note| Level::NOTE.message(note));
        let notes = self.notes.iter().map(|note| Level::NOTE.message(note));

        Group::with_title(title.id(self.id.to_string()))
            .elements(snippets)
            .elements(elision)
            .elements(notes)
    }

    /// The map corresponding the labelled files to the labels spanning them, starting with the file of the first
    /// primary label. Of more than three [occurrences](crate#occurrences), only the labels of the first two are
    /// included.
    fn labels(&self) -> IndexMap<SourceId, Vec<(AnnotationKind, &Label)>> {
        let occurrences = abbreviate(&self.occurrences).iter().flat_map(|occurrence| {
            let primary = (AnnotationKind::Primary, &occurrence.primary_label);
            let supporting = occurrence
                .supporting_labels
                .iter()
                .map(|label| (AnnotationKind::Context, label));

            iter::once(primary).chain(supporting)
        });
        let mut labels = IndexMap::<_, Vec<_>>::new();

        for (kind, label) in occurrences {
            labels
                .entry(label.span.source)
                .or_default()
                .push((kind, label));
        }

        labels
    }

    /// The note stating how many [occurrences](crate#occurrences) are elided, such as "2 other occurrences elided".
    /// If no occurrences are elided, returns `None`.
    fn elision(&self) -> Option<String> {
        let elided = self.occurrences.len() - abbreviate(&self.occurrences).len();

        (elided > 0).then(|| format!("{elided} other occurrences elided"))
    }
}

#[cfg(test)]
mod tests {
    use annotate_snippets::AnnotationKind;

    use crate::{
        Diagnostic, Occurrence,
        tests::{Kind, diagnostic, label},
    };

    /// In this diagnostic, the primary label and the last supporting label span one file, and the first supporting
    /// label spans another, demonstrating that labels are grouped by the file they span.
    #[test]
    fn labels() {
        let foo = label(0);
        let bar = label(1);
        let diagnostic = diagnostic(Kind::Foo)
            .supporting_label(bar.clone())
            .supporting_label(foo.clone());

        similar_asserts::assert_eq!(
            expected: vec![
                (
                    0,
                    vec![
                        (AnnotationKind::Primary, &foo),
                        (AnnotationKind::Context, &foo),
                    ],
                ),
                (1, vec![(AnnotationKind::Context, &bar)]),
            ],
            found: diagnostic.labels().into_iter().collect::<Vec<_>>(),
            "expected the labels to be grouped by file, starting with the file of the primary label",
        );
    }

    #[test]
    fn elided_occurrences() {
        for (occurrences, rendered, note) in [
            (1, 1, None),
            (3, 3, None),
            (4, 2, Some("2 other occurrences elided")),
            (5, 2, Some("3 other occurrences elided")),
        ] {
            let diagnostic = (1..occurrences)
                .map(|source| Occurrence::new(label(source)))
                .fold(diagnostic(Kind::Foo), Diagnostic::occurrence);

            similar_asserts::assert_eq!(
                expected: ((0..rendered).collect::<Vec<_>>(), note),
                found: (
                    diagnostic.labels().into_keys().collect::<Vec<_>>(),
                    diagnostic.elision().as_deref(),
                ),
                "expected the first {rendered} of {occurrences} occurrences, each in a file of its own, to be \
                 rendered, with a note only when the others are elided",
            );
        }
    }
}
