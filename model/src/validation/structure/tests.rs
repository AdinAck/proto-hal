use ::diagnostic::{Code, Diagnostics, Kind as _, Label, Occurrence, Severity};
use source::{Span, Spanned};

use crate::{
    Model, Word,
    diagnostic::Structure,
    field::{Field, access_modality},
    peripheral::Peripheral,
    register::{Access, Register},
    tests::{SPAN, accesses, field, peripheral, register, schema, spanned, variant},
    validation::tests::{inert, labels, read, summary, write},
};

#[test]
fn duplicate_names() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    model.add_peripheral(peripheral("foo", 0x1000));
    let bar = model.add_register(foo, register("bar", 0x0));
    model.add_register(foo, register("bar", 0x4));
    model.add_field(bar, field("baz", (0, 0), None));
    model.add_field(bar, field("baz", (1, 1), None));

    let qux = model.add_schema(schema(Some("qux")));
    model.add_variant(qux, variant("A", 0));
    model.add_variant(qux, write(variant("A", 1)));
    model.add_field(
        bar,
        Field {
            access_modality: spanned(access_modality::ReadWrite),
            ..field("bang", (2, 2), Some(qux))
        },
    );

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::Duplicate.code(), "peripheral `foo` is defined more than once"),
            (Structure::Duplicate.code(), "register `bar` is defined more than once"),
            (Structure::Duplicate.code(), "field `baz` is defined more than once"),
            (Structure::Duplicate.code(), "variant `A` is defined more than once"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for each duplicate definition of `foo`, `bar`, `baz`, and `A`",
    );
}

#[test]
fn siblings() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_peripheral(peripheral("bar", 0x1000));
    model.add_register(foo, register("baz", 0x0));
    model.add_register(bar, register("baz", 0x0));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: Vec::<(Code, &str)>::new(),
        found: summary(&diagnostics),
        "expected no diagnostics to be emitted for registers in different peripherals with a shared name",
    );
}

#[test]
fn schemas() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let foo = model.add_schema(schema(Some("foo")));
    let bar = model.add_schema(schema(Some("bar")));
    model.add_variant(bar, variant("A", 0));
    let baz = model.add_schema(schema(None));
    let qux = model.add_schema(schema(None));
    model.add_variant(qux, variant("B", 0));
    model.add_field(r, field("bang", (0, 0), Some(foo)));
    model.add_field(r, field("boom", (1, 1), Some(baz)));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::EmptySchema.code(), "assumed schema `foo` has no variants"),
            (Structure::EmptySchema.code(), "inherent schema of field `boom` has no variants"),
            (Structure::UnusedSchema.code(), "schema `bar` is never used"),
            (Structure::UnusedSchema.code(), "inherent schema is never used"),
            (
                Structure::NoReadableVariants.code(),
                "field `bang` supports read access but exposes no readable variants",
            ),
            (
                Structure::NoReadableVariants.code(),
                "field `boom` supports read access but exposes no readable variants",
            ),
            (
                Structure::NoWritableVariants.code(),
                "field `bang` supports write access but exposes no writable variants",
            ),
            (
                Structure::NoWritableVariants.code(),
                "field `boom` supports write access but exposes no writable variants",
            ),
        ],
        found: summary(&diagnostics),
        "expected an empty schema diagnostic for assumed schema `foo` and for the inherent schema of field \
         `boom`, an unused schema diagnostic for `bar` and for an inherent schema exposed by no field, and \
         missing variant diagnostics for the store fields `bang` and `boom` exposing empty schemas",
    );
}

#[test]
fn variant_overlaps() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    let baz = model.add_schema(schema(Some("baz")));
    model.add_field(
        bar,
        Field {
            access_modality: spanned(access_modality::ReadWrite),
            ..field("qux", (2, 0), Some(baz))
        },
    );

    model.add_variant(baz, variant("A", 0));
    model.add_variant(baz, variant("B", 0));
    model.add_variant(baz, read(variant("C", 1)));
    model.add_variant(baz, write(variant("D", 1)));
    model.add_variant(baz, read(variant("E", 2)));
    model.add_variant(baz, write(variant("F", 2)));
    model.add_variant(baz, variant("G", 2));
    model.add_variant(baz, read(variant("H", 3)));
    model.add_variant(baz, read(variant("I", 3)));
    model.add_variant(baz, write(variant("J", 3)));
    model.add_variant(baz, variant("K", 4));
    model.add_variant(baz, variant("L", 4));
    model.add_variant(baz, read(variant("M", 4)));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                "variants `A` and `B` overlap, occupying discriminant `0x0`",
                vec!["`A` assigned here", "`B` assigned here"],
            ),
            (
                "variants `E` and `G` overlap, occupying read discriminant `0x2`",
                vec!["`E` assigned here", "`G` assigned here"],
            ),
            (
                "variants `H` and `I` overlap, occupying read discriminant `0x3`",
                vec!["`H` assigned here", "`I` assigned here"],
            ),
            (
                "variants `K`, `L`, and `M` overlap, occupying read discriminant `0x4`",
                vec!["`K` assigned here", "`L` assigned here", "`M` assigned here"],
            ),
            (
                "variants `F` and `G` overlap, occupying write discriminant `0x2`",
                vec!["`F` assigned here", "`G` assigned here"],
            ),
            (
                "variants `K` and `L` overlap, occupying write discriminant `0x4`",
                vec!["`K` assigned here", "`L` assigned here"],
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.message.as_str(), labels(diagnostic)))
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for each read and write discriminant at which variants defined by \
         schema `baz` overlap, naming the access space unless the same variants overlap in both access spaces",
    );
}

#[test]
fn inert_read_variants() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    let baz = model.add_schema(schema(Some("baz")));
    model.add_variant(baz, inert(variant("A", 0)));
    model.add_variant(baz, read(inert(variant("B", 1))));
    model.add_variant(baz, read(variant("C", 2)));
    model.add_variant(baz, write(inert(variant("D", 3))));
    model.add_field(
        bar,
        Field {
            access_modality: spanned(access_modality::ReadWrite),
            ..field("qux", (1, 0), Some(baz))
        },
    );

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(Structure::InertReadVariant.code(), "read variant `B` cannot be inert")],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the inert read variant `B` alone",
    );
}

#[test]
fn out_of_range_discriminants() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let foo = model.add_schema(schema(Some("foo")));
    model.add_variant(foo, variant("A", 3));
    model.add_variant(foo, variant("B", 4));
    model.add_field(r, field("bar", (1, 0), Some(foo)));
    model.add_field(r, field("baz", (4, 2), Some(foo)));

    let qux = model.add_register(p, register("qux", 0x4));
    let bang = model.add_schema(schema(Some("bang")));
    model.add_variant(bang, variant("C", 0x1_0000_0000));
    model.add_field(qux, field("boom", (31, 0), Some(bang)));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: (
            vec![
                (
                    Structure::DiscriminantOutOfRange.code(),
                    "variant `B` with discriminant `0x4` exceeds field `bar` of width `2`",
                ),
                (
                    Structure::DiscriminantOutOfRange.code(),
                    "variant `C` with discriminant `0x1_0000_0000` exceeds field `boom` of width `32`",
                ),
            ],
            vec![
                "discriminant `0x4` does not satisfy `discriminant <= 0x3`",
                "discriminant `0x1_0000_0000` does not satisfy `discriminant <= 0xffff_ffff`",
            ],
        ),
        found: (
            summary(&diagnostics),
            diagnostics
                .iter()
                .flat_map(|diagnostic| &diagnostic.notes)
                .map(String::as_str)
                .collect::<Vec<_>>(),
        ),
        "expected a diagnostic to be emitted for variant `B` of shared schema `foo` exceeding field `bar` but not \
         `baz`, and for variant `C` exceeding field `boom`",
    );
}

#[test]
fn inexposable_variants() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));

    for (name, modality, bit, variants) in [
        (
            "baz",
            Read,
            0,
            vec![
                variant("A", 0),
                write(variant("B", 1)),
                inert(variant("C", 2)),
            ],
        ),
        (
            "qux",
            Write,
            2,
            vec![read(variant("D", 0)), variant("I", 1)],
        ),
        (
            "bang",
            Store,
            4,
            vec![
                read(variant("E", 0)),
                write(variant("F", 1)),
                inert(variant("J", 2)),
            ],
        ),
        (
            "boom",
            ReadWrite,
            6,
            vec![read(variant("G", 0)), write(variant("H", 1))],
        ),
    ] {
        let schema = model.add_schema(schema(None));

        for variant in variants {
            model.add_variant(schema, variant);
        }

        model.add_field(
            bar,
            Field {
                access_modality: spanned(modality),
                ..field(name, (bit + 1, bit), Some(schema))
            },
        );
    }

    let (.., diagnostics) = model.validate();

    let read_note =
        "variants that imply write access cannot be exposed by fields with modality `read`";
    let write_note =
        "variants that imply read access cannot be exposed by fields with modality `write`";
    let store_note = "access-specific variants cannot be exposed by fields with modality `store`";
    let store_inert_note = "inert variants cannot be exposed by fields with modality `store`";

    similar_asserts::assert_eq!(
        expected: vec![
            (
                "write variant `B` cannot be exposed by field `baz` with modality `read`",
                "write qualifier",
                vec![read_note],
            ),
            (
                "inert variant `C` cannot be exposed by field `baz` with modality `read`",
                "inert qualifier",
                vec![read_note],
            ),
            (
                "read variant `D` cannot be exposed by field `qux` with modality `write`",
                "read qualifier",
                vec![write_note],
            ),
            (
                "read variant `E` cannot be exposed by field `bang` with modality `store`",
                "read qualifier",
                vec![store_note],
            ),
            (
                "write variant `F` cannot be exposed by field `bang` with modality `store`",
                "write qualifier",
                vec![store_note],
            ),
            (
                "inert variant `J` cannot be exposed by field `bang` with modality `store`",
                "inert qualifier",
                vec![store_inert_note],
            ),
        ],
        found: diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is(Structure::InexposableVariant))
            .map(|diagnostic| {
                (
                    diagnostic.message.as_str(),
                    diagnostic.occurrences[0].primary_label.message.as_str(),
                    diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for each variant of the inherent schemas of fields \
         `baz`, `qux`, and `bang` that the field cannot expose, labelling the responsible qualifier, and \
         none for field `boom`",
    );
}

#[test]
fn incompatible_fields() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    let baz = model.add_schema(schema(Some("baz")));
    model.add_variant(baz, read(variant("A", 0)));
    model.add_variant(baz, read(variant("B", 1)));
    model.add_variant(baz, write(variant("C", 1)));
    model.add_variant(baz, inert(variant("D", 2)));

    for (name, modality, bit) in [("qux", Read, 0), ("bang", ReadWrite, 2)] {
        model.add_field(
            bar,
            Field {
                access_modality: spanned(modality),
                ..field(name, (bit + 1, bit), Some(baz))
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            "field `qux` with modality `read` cannot assume schema `baz`",
            "incompatible schema",
            vec![
                ("write variant `C` cannot be exposed by field `qux` with modality `read`", "write qualifier"),
                ("inert variant `D` cannot be exposed by field `qux` with modality `read`", "inert qualifier"),
            ],
        )],
        found: diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.message.as_str(),
                    diagnostic.occurrences[0].primary_label.message.as_str(),
                    diagnostic
                        .children
                        .iter()
                        .map(|child| (child.message.as_str(), child.occurrences[0].primary_label.message.as_str()))
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        "expected one diagnostic to be emitted for field `qux` assuming schema `baz`, containing a child for each \
         variant defined by `baz` that `qux` cannot expose, and none for field `bang`",
    );
}

#[test]
fn missing_variants() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_schema(schema(Some("s")));
    model.add_variant(s, write(variant("A", 0)));
    let t = model.add_schema(schema(Some("t")));
    model.add_variant(t, read(variant("B", 0)));
    let u = model.add_schema(schema(None));
    model.add_variant(u, write(variant("C", 0)));

    for (name, modality, schema, bit) in [
        ("foo", ReadWrite, s, 0),
        ("bar", Write, s, 1),
        ("baz", Read, t, 2),
        ("qux", ReadWrite, t, 3),
        ("bang", ReadWrite, u, 4),
    ] {
        model.add_field(
            r,
            Field {
                access_modality: spanned(modality),
                ..field(name, (bit, bit), Some(schema))
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Severity::Warning,
                "field `foo` supports read access but exposes no readable variants",
                vec!["assumed schema `s` defines no readable variants"],
            ),
            (
                Severity::Warning,
                "field `bang` supports read access but exposes no readable variants",
                vec![],
            ),
            (
                Severity::Warning,
                "field `qux` supports write access but exposes no writable variants",
                vec!["assumed schema `t` defines no writable variants"],
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.id.severity,
                    diagnostic.message.as_str(),
                    diagnostic.notes.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>(),
        "expected a warning to be emitted for each field supporting an access but exposing no variants \
         participating in that access, noting the assumed schema where there is one, and none for `bar` and \
         `baz`",
    );
}

#[test]
fn out_of_range_resets() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    let baz = model.add_register(foo, register("baz", 0x4));

    for (register, name, domain, value) in [
        (bar, "qux", (1, 0), 0x4),
        (bar, "bang", (3, 2), 0x3),
        (baz, "boom", (31, 0), 0x1_0000_0000),
    ] {
        model.add_field(
            register,
            Field {
                access_modality: spanned(access_modality::Store),
                reset: Some(spanned(value)),
                ..field(name, domain, None)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: (
            vec![
                (Structure::ResetOutOfRange.code(), "reset `0x4` exceeds field `qux` of width `2`"),
                (
                    Structure::ResetOutOfRange.code(),
                    "reset `0x1_0000_0000` exceeds field `boom` of width `32`",
                ),
            ],
            vec![
                "reset `0x4` does not satisfy `reset <= 0x3`",
                "reset `0x1_0000_0000` does not satisfy `reset <= 0xffff_ffff`",
            ],
        ),
        found: (
            summary(&diagnostics),
            diagnostics
                .iter()
                .flat_map(|diagnostic| &diagnostic.notes)
                .map(String::as_str)
                .collect::<Vec<_>>(),
        ),
        "expected a diagnostic to be emitted for the resets of fields `qux` and `boom` exceeding the field, and \
         none for field `bang`",
    );
}

#[test]
fn unidentified_resets() {
    use access_modality::*;

    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_schema(schema(Some("s")));
    model.add_variant(s, variant("A", 0));
    model.add_variant(s, variant("B", 1));

    for (name, modality, bit, schema, reset) in [
        ("foo", Store, 0, Some(s), 0x2),
        ("bar", Store, 2, Some(s), 0x1),
        ("baz", Store, 4, None, 0x3),
        ("qux", Store, 6, Some(s), 0x0),
        ("bang", Read, 8, Some(s), 0x3),
        ("boom", Store, 10, Some(s), 0x4),
    ] {
        model.add_field(
            r,
            Field {
                access_modality: spanned(modality),
                reset: Some(spanned(reset)),
                ..field(name, (bit + 1, bit), schema)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                Structure::UnidentifiedReset.code(),
                "reset `0x2` has no corresponding variant exposed by field `foo`",
            ),
            (
                Structure::UnidentifiedReset.code(),
                "reset `0x4` has no corresponding variant exposed by field `boom`",
            ),
            (
                Structure::IgnoredReset.code(),
                "reset of field `bang` is ignored",
            ),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the resets of the enumerated store fields `foo` and `boom` \
         identifying no variant of `s`, and none for the numeric field `baz` or the reset of `qux`, which \
         identifies variant `A`",
    );
}

/// In this model, `foo` and `bar` share the reset `0x1` but expose different schemas, demonstrating that a reset
/// corresponds only to a variant of the schema its field exposes.
#[test]
fn unidentified_resets_across_schemas() {
    let mut model = Model::new(spanned(4));

    let p = model.add_peripheral(peripheral("p", 0x0));
    let r = model.add_register(p, register("r", 0x0));
    let s = model.add_schema(schema(Some("s")));
    model.add_variant(s, variant("A", 0));
    model.add_variant(s, variant("B", 1));
    let t = model.add_schema(schema(Some("t")));
    model.add_variant(t, variant("C", 0));

    for (name, bit, schema) in [("foo", 0, s), ("bar", 2, t)] {
        model.add_field(
            r,
            Field {
                access_modality: spanned(access_modality::Store),
                reset: Some(spanned(0x1)),
                ..field(name, (bit + 1, bit), Some(schema))
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![(
            Structure::UnidentifiedReset.code(),
            "reset `0x1` has no corresponding variant exposed by field `bar`",
        )],
        found: summary(&diagnostics),
        "expected a diagnostic to be emitted for the reset of `bar` alone, as `0x1` identifies a variant of `s` \
         but not of `t`",
    );
}

#[test]
fn placement() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_peripheral(peripheral("bar", 0x4));
    let p = model.add_peripheral(peripheral("p", 0x1002));
    let baz = model.add_register(foo, register("baz", 0x0));
    model.add_register(foo, register("qux", 0x4));
    model.add_register(foo, register("bang", 0x4));
    model.add_register(bar, register("boom", 0x0));
    model.add_register(p, register("r", 0x2));
    model.add_field(baz, field("a", (3, 0), None));
    model.add_field(baz, field("b", (5, 2), None));
    model.add_field(baz, field("c", (35, 32), None));
    model.add_field(baz, field("d", (4, 3), None));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::AddressUnaligned.code(), "peripheral address must be word aligned"),
            (Structure::AddressUnaligned.code(), "register address must be word aligned"),
            (
                Structure::PeripheralOverlap.code(),
                "peripherals `foo` and `bar` overlap, occupying bytes `0x0000_0004..0x0000_0008`",
            ),
            (
                Structure::RegisterOverlap.code(),
                "registers `qux` and `bang` overlap, occupying bytes `0x0000_0004..0x0000_0008`",
            ),
            (
                Structure::ExceedsDomain.code(),
                "field `c` with domain `35:32` exceeds parent register with domain `31:0`",
            ),
            (Structure::FieldOverlap.code(), "fields `a` and `b` overlap, occupying bits `2:2`"),
            (Structure::FieldOverlap.code(), "fields `a`, `b`, and `d` overlap, occupying bits `3:3`"),
            (Structure::FieldOverlap.code(), "fields `b` and `d` overlap, occupying bits `4:4`"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic for each unaligned address, overlap region, and exceeding field domain",
    );
    similar_asserts::assert_eq!(
        expected: vec![
            "`foo` placed here",
            "`bar` placed here",
            "register `foo::qux` overlaps",
            "register `foo::bang` overlaps",
            "register `bar::boom` overlaps",
        ],
        found: labels(&diagnostics[2]),
        "expected the overlap diagnostic of `foo` and `bar` to label the registers occupying the overlap region",
    );
}

#[test]
fn overlap_participants() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x0));
    model.add_field(bar, field("a", (7, 5), None));
    model.add_field(bar, field("b", (6, 0), None));
    model.add_field(bar, field("c", (5, 2), None));
    model.add_field(bar, field("d", (5, 5), None));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (
                "fields `b` and `c` overlap, occupying bits `4:2`",
                vec!["`b` placed here", "`c` placed here"],
            ),
            (
                "fields `a`, `b`, and 2 others overlap, occupying bits `5:5`",
                vec!["`a` placed here", "`b` placed here", "`c` placed here", "`d` placed here"],
            ),
            (
                "fields `a` and `b` overlap, occupying bits `6:6`",
                vec!["`a` placed here", "`b` placed here"],
            ),
        ],
        found: diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.message.as_str(), labels(diagnostic)))
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for each region of register `bar` occupied by more than one field, \
         naming and labelling the fields in the order they were added",
    );
}

#[test]
fn word_size() {
    let mut model = Model::new(spanned(2));

    let foo = model.add_peripheral(peripheral("foo", 0x0));
    let bar = model.add_register(foo, register("bar", 0x2));
    model.add_register(foo, register("baz", 0x3));
    model.add_field(bar, field("qux", (16, 0), None));

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::AddressUnaligned.code(), "register address must be word aligned"),
            (
                Structure::RegisterOverlap.code(),
                "registers `bar` and `baz` overlap, occupying bytes `0x0003..0x0004`",
            ),
            (
                Structure::ExceedsDomain.code(),
                "field `qux` with domain `16:0` exceeds parent register with domain `15:0`",
            ),
        ],
        found: summary(&diagnostics),
        "expected registers and fields to be placed according to word size `2`",
    );
}

#[test]
fn invalid_word_sizes() {
    for word_size in [0, 9] {
        let mut model = Model::new(spanned(word_size));

        let foo = model.add_peripheral(peripheral("foo", 0x1));
        model.add_register(foo, register("bar", 0x0));
        model.add_register(foo, register("bar", 0x1));

        let (.., diagnostics) = model.validate();

        let note = format!("word size `{word_size}` does not satisfy `1 <= word size <= 8`");

        similar_asserts::assert_eq!(
            expected: (
                vec![
                    (Structure::Duplicate.code(), "register `bar` is defined more than once"),
                    (Structure::InvalidWordSize.code(), "word size must be from 1 to 8 bytes"),
                ],
                vec![note.as_str()],
            ),
            found: (
                summary(&diagnostics),
                diagnostics
                    .iter()
                    .flat_map(|diagnostic| &diagnostic.notes)
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            "expected word size `{word_size}` to be rejected with a note, and placement to be skipped",
        );
    }
}

#[test]
fn address_space() {
    for (word_size, peripherals, expected) in [
        (
            2,
            [("foo", 0x2_0000, 0x0), ("bar", 0xfff0, 0x10)].as_slice(),
            [
                "address `0x0002_0000` does not satisfy `address <= 0xffff`",
                "address `0x0001_0000` does not satisfy `address <= 0xffff`",
            ]
            .as_slice(),
        ),
        (
            8,
            [("foo", 0xffff_ffff_ffff_fff8, 0x8)].as_slice(),
            ["address `0x0001_0000_0000_0000_0000` does not satisfy `address <= 0xffff_ffff_ffff_ffff`"]
                .as_slice(),
        ),
    ] {
        let mut model = Model::new(spanned(word_size));

        for &(name, address, offset) in peripherals {
            let peripheral = model.add_peripheral(peripheral(name, address));
            model.add_register(peripheral, register("baz", offset));
        }

        let (.., diagnostics) = model.validate();

        similar_asserts::assert_eq!(
            expected: expected
                .iter()
                .map(|&note| (Structure::AddressOutOfRange.code(), note))
                .collect::<Vec<_>>(),
            found: diagnostics
                .iter()
                .flat_map(|diagnostic| {
                    diagnostic
                        .notes
                        .iter()
                        .map(|note| (diagnostic.id.code, note.as_str()))
                })
                .collect::<Vec<_>>(),
            "expected an out-of-range diagnostic for each peripheral or register outside the address space of word \
             size `{word_size}`, skipping registers of out-of-range peripherals",
        );
    }
}

#[test]
fn access_widths() {
    let diagnostics =
        validate_accesses(&[(3, None)], &[(1, None), (2, None), (4, None), (0, None)]);

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::InvalidAccessWidth.code(), "access width `3` does not divide the word size `4`"),
            (Structure::InvalidAccessWidth.code(), "access width `0` does not divide the word size `4`"),
        ],
        found: summary(&diagnostics),
        "expected an invalid access width diagnostic for each access width of `foo` and `bar` that does not divide \
         the word size",
    );
}

#[test]
fn access_positions() {
    let diagnostics = validate_accesses(
        &[],
        &[(1, Some(3)), (2, Some(1)), (2, Some(4)), (3, Some(1))],
    );

    similar_asserts::assert_eq!(
        expected: vec![
            (Structure::InvalidAccessWidth.code(), "access width `3` does not divide the word size `4`"),
            (Structure::UnalignedAccess.code(), "access `2 @ 1` must be aligned to its width"),
            (Structure::AccessPositionOutOfRange.code(), "access `2 @ 4` must reside within the register"),
        ],
        found: summary(&diagnostics),
        "expected a diagnostic for each access of `bar` that is unaligned or exceeds the register, where the alignment \
         of an access with an invalid width is not validated",
    );
}

#[test]
fn extraneous_access_positions() {
    for (accesses, expected) in [
        ([(1, Some(0)), (2, Some(0)), (4, None)].as_slice(), None),
        (
            &[(2, Some(0)), (2, Some(2))],
            Some("access width `2` has extraneous positions"),
        ),
        (
            &[(1, None), (1, Some(0))],
            Some("access width `1` has extraneous positions"),
        ),
        (
            &[(4, Some(0))],
            Some("access width `4` has extraneous positions"),
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: expected
                .map(|message| (Structure::ExtraneousAccessPosition.code(), message))
                .into_iter()
                .collect::<Vec<_>>(),
            found: summary(&validate_accesses(&[], accesses)),
            "expected positions of `bar` to be extraneous only when their width permits the same accesses without \
             them, given widths and positions {accesses:?}",
        );
    }
}

#[test]
fn duplicate_accesses() {
    for (inherited, own, expected) in [
        (
            [(4, None), (4, None)].as_slice(),
            [].as_slice(),
            Some("peripheral `foo` specifies access `4` more than once"),
        ),
        (
            &[],
            &[(1, None), (2, None), (1, None)],
            Some("register `bar` specifies access `1` more than once"),
        ),
        (
            &[],
            &[(2, Some(2)), (2, Some(2))],
            Some("register `bar` specifies access `2 @ 2` more than once"),
        ),
        (&[], &[(1, Some(0)), (1, Some(2)), (2, None)], None),
    ] {
        similar_asserts::assert_eq!(
            expected: expected
                .map(|message| (Structure::DuplicateAccess.code(), message))
                .into_iter()
                .collect::<Vec<_>>(),
            found: summary(&validate_accesses(inherited, own)),
            "expected a diagnostic to be emitted only for an access with the same width and position as an earlier \
             access of the same item, given widths and positions {inherited:?} of `foo` and {own:?} of `bar`",
        );
    }
}

#[test]
fn extraneous_accesses() {
    for (inherited, own, expected) in [
        ([(2, None)].as_slice(), [(4, None)].as_slice(), None),
        (
            &[(2, None), (4, None)],
            &[(4, None)],
            Some("access `4` of register `bar` is extraneous"),
        ),
        (
            &[(1, None)],
            &[(1, Some(0))],
            Some("access `1 @ 0` of register `bar` is extraneous"),
        ),
        (&[(1, Some(0))], &[(1, None)], None),
    ] {
        similar_asserts::assert_eq!(
            expected: expected
                .map(|message| (Structure::ExtraneousAccess.code(), message))
                .into_iter()
                .collect::<Vec<_>>(),
            found: summary(&validate_accesses(inherited, own)),
            "expected widths and positions {own:?} of `bar` to be extraneous only when {inherited:?}, which `bar` \
             inherits, permits the same accesses",
        );
    }
}

/// In this model, registers contained by two peripherals specify accesses the peripherals already permit, demonstrating
/// that extraneous accesses are [coalesced](crate::diagnostic#coalescing) only when they are equal, and specified by
/// siblings.
#[test]
fn coalesced_extraneous_accesses() {
    let mut model = Model::new(spanned(4));

    for (name, address, registers) in [
        (
            "foo",
            0x0,
            [("a", 2), ("b", 4), ("c", 4), ("d", 2), ("e", 4), ("f", 4)].as_slice(),
        ),
        ("bar", 0x1000, &[("g", 4)]),
    ] {
        let parent = model.add_peripheral(Peripheral {
            access: accesses(&[(2, None), (4, None)]),
            ..peripheral(name, address)
        });

        for (&(name, width), offset) in registers.iter().zip((0..).step_by(4)) {
            model.add_register(
                parent,
                Register {
                    access: accesses(&[(width, None)]),
                    ..register(name, offset)
                },
            );
        }
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: vec![
            "access `2` of registers `a` and `d` is extraneous",
            "access `4` of registers `b`, `c`, and 2 others is extraneous",
            "access `4` of register `g` is extraneous",
        ],
        found: diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is(Structure::ExtraneousAccess))
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        "expected a diagnostic to be emitted for each access extraneous in the registers of `foo`, and another for \
         register `g`, which `bar` contains",
    );
}

/// In this model, two registers are written separately, and the others are the elements of an array, which share the
/// spans of its definition, demonstrating that a coalesced diagnostic contains one
/// [occurrence](::diagnostic#occurrences) for each definition.
#[test]
fn coalesced_occurrences() {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(Peripheral {
        access: accesses(&[(4, None)]),
        ..peripheral("foo", 0x0)
    });

    let [bar, baz, qux] = [0, 1, 2].map(|start| Span {
        start,
        end: start + 1,
        ..SPAN
    });

    for (name, offset, span) in [
        ("bar", 0x0, bar),
        ("baz", 0x4, baz),
        ("qux0", 0x8, qux),
        ("qux1", 0xc, qux),
    ] {
        model.add_register(
            foo,
            Register {
                access: vec![Access {
                    width: Spanned { inner: 4, span },
                    position: None,
                }],
                ..register(name, offset)
            },
        );
    }

    let (.., diagnostics) = model.validate();

    similar_asserts::assert_eq!(
        expected: [bar, baz, qux].map(|span| Occurrence::new(Label::new("extraneous access", span))).to_vec(),
        found: diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is(Structure::ExtraneousAccess))
            .flat_map(|diagnostic| &diagnostic.occurrences)
            .cloned()
            .collect::<Vec<_>>(),
        "expected an occurrence for the access of `bar`, of `baz`, and of the array defining `qux0` and `qux1`",
    );
}

#[test]
fn inaccessible_fields() {
    for (inherited, own, domain, expected) in [
        ([].as_slice(), [].as_slice(), (11, 4), None),
        (&[], &[(1, None)], (7, 4), None),
        (
            &[],
            &[(1, None)],
            (11, 4),
            Some((
                Structure::InaccessibleField.code(),
                "field `baz`, occupying bits `11:4` of register `bar` with access `{1}`, cannot be covered by a \
                 single access",
            )),
        ),
        (&[(2, None)], &[(1, None)], (11, 4), None),
        (
            &[(1, None)],
            &[(2, Some(2))],
            (11, 4),
            Some((
                Structure::InaccessibleField.code(),
                "field `baz`, occupying bits `11:4` of register `bar` with access `{1, 2 @ 2}`, cannot be covered by \
                 a single access",
            )),
        ),
        (
            &[],
            &[(1, None), (3, None)],
            (11, 4),
            Some((
                Structure::InvalidAccessWidth.code(),
                "access width `3` does not divide the word size `4`",
            )),
        ),
        (
            &[],
            &[(1, None)],
            (32, 31),
            Some((
                Structure::ExceedsDomain.code(),
                "field `baz` with domain `32:31` exceeds parent register with domain `31:0`",
            )),
        ),
    ] {
        let mut model = Model::new(spanned(4));
        let foo = model.add_peripheral(Peripheral {
            access: accesses(inherited),
            ..peripheral("foo", 0x0)
        });
        let bar = model.add_register(
            foo,
            Register {
                access: accesses(own),
                ..register("bar", 0x0)
            },
        );
        model.add_field(bar, field("baz", domain, None));

        let (.., diagnostics) = model.validate();

        similar_asserts::assert_eq!(
            expected: expected.into_iter().collect::<Vec<_>>(),
            found: summary(&diagnostics),
            "expected `baz` with domain `{domain:?}` to be inaccessible only when its domain exceeds each access of \
             widths and positions {own:?} and {inherited:?}, which `bar` inherits, unless an access is invalid or \
             `baz` exceeds `bar`",
        );
    }
}

/// Validate a model with a word size of 4 bytes, where peripheral `foo` and register `bar` have accesses of the
/// provided widths and positions, producing the diagnostics to be emitted.
fn validate_accesses(
    peripheral_accesses: &[(Word, Option<Word>)],
    register_accesses: &[(Word, Option<Word>)],
) -> Diagnostics {
    let mut model = Model::new(spanned(4));

    let foo = model.add_peripheral(Peripheral {
        access: accesses(peripheral_accesses),
        ..peripheral("foo", 0x0)
    });
    model.add_register(
        foo,
        Register {
            access: accesses(register_accesses),
            ..register("bar", 0x0)
        },
    );

    let (.., diagnostics) = model.validate();

    diagnostics
}
