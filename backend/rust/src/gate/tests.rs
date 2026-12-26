use std::num::NonZero;

use indexmap::IndexMap;
use model::{
    Model, Word,
    field::{Domain, Field, FieldId, access_modality::*},
    register::{Access, Register, RegisterId},
    schema::{Schema, SchemaId},
    variant::{AccessQualifier, Inert, Variant},
};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Result;

use super::{
    Gate, GateBuilder, Input, Interaction, Mutation, Output, Ownership, Requirement, Stasis,
    Transaction, Value, input::Entry, try_modify, try_read, try_write,
};
use crate::{
    entitlement::{AFFORDANCE, HARDWARE_AFFORDANCE, STATEWISE},
    tests::{SPAN, field, peripheral, register, space, spanned, variant},
};

/// In this model, fields `baz` and `boom` reside in register `bar`, and field `bang` in register `qux`,
/// demonstrating that a gate reads a register once, however many of its fields the gate reads.
#[test]
fn reads() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let qux = model.add_register(foo, register("qux", 4));
    model.add_field(bar, field("baz", 0, Read));
    model.add_field(bar, field("boom", 1, Read));
    model.add_field(qux, field("bang", 0, Read));

    let entries = entries(
        quote! { foo { bar::baz(&mut a), bar::boom(&mut b), qux::bang(&mut c) } },
        &model,
    );
    let interactions = interactions(&entries, &model);

    similar_asserts::assert_eq!(
        expected: Gate {
            interactions: &interactions,
            reads: vec![transaction(bar, 31, 0), transaction(qux, 31, 0)],
            writes: Vec::new(),
            requirements: Vec::new(),
        },
        found: GateBuilder::new(&interactions).build(&model).expect("expected the entries to be valid"),
        "expected the reads of `baz` and `boom` to share the read of `bar`, preceding the read of `qux`",
    );
}

/// In this model, numeric field `baz` occupies bits `5:2` of its register, and field `boom` exposes variant `A`,
/// demonstrating how the value of a field is obtained from the value read from the register of the field.
#[test]
fn read_values() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(
        bar,
        Field {
            domain: spanned(Domain::new(5, 2).expect("expected `5:2` to be a valid domain")),
            ..field("baz", 2, Read)
        },
    );
    model.add_field(
        bar,
        Field {
            schema: Some(spanned(schema)),
            ..field("boom", 0, Read)
        },
    );

    let entries = entries(quote! { foo::bar { baz(&mut a), boom(&mut b) } }, &model);
    let interactions = interactions(&entries, &model);

    for (interaction, expected) in interactions.iter().zip([
        quote! { (foo__bar >> 2u8) & 15 },
        quote! { unsafe { foo::bar::boom::ReadVariant::from_bits((foo__bar >> 0u8) & 1) } },
    ]) {
        similar_asserts::assert_eq!(
            expected: expected.to_string(),
            found: interaction.read_value(&model).to_string(),
            "expected the value of field `{}` to consist of only the bits the field occupies, as a variant if the \
             field is enumerated",
            *model[interaction.field].name,
        );
    }
}

/// In this model, fields `baz` and `boom` reside in register `bar`, and field `bang` in register `qux`,
/// demonstrating that the values a gate reads are nested by peripheral and register, without the outermost
/// structures that would contain a single item.
#[test]
fn output() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let qux = model.add_register(foo, register("qux", 4));
    model.add_field(bar, field("baz", 0, Read));
    model.add_field(bar, field("boom", 1, Read));
    model.add_field(qux, field("bang", 0, Read));

    for (input, expected) in [
        (quote! { foo::bar::baz(&mut a) }, "u32"),
        (
            quote! { foo::bar { baz(&mut a), boom(&mut b) } },
            "Output__foo__bar { baz: u32, boom: u32 }",
        ),
        (
            quote! { foo { bar::baz(&mut a), qux::bang(&mut b) } },
            "Output__foo { bar: Output__foo__bar { baz: u32 }, qux: Output__foo__qux { bang: u32 } }",
        ),
    ] {
        let entries = entries(input.clone(), &model);
        let interactions = interactions(&entries, &model);
        let output =
            Output::new(&interactions, &model).expect("expected the entries to read a field");

        similar_asserts::assert_eq!(
            expected: expected,
            found: describe(&output),
            "expected the output of `{input}` to omit the outermost structures that would contain a single item",
        );
    }
}

/// In this model, store fields `baz` and `boom` reside in register `bar` with read field `bang` and write field
/// `qux`, whose variant `B` is inert, demonstrating that a write contains the value of each field software can
/// write to, provided by a transition or a view, or by an inert variant.
#[test]
fn writes() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));
    let b = model.add_variant(
        schema,
        Variant {
            inert: Some(spanned(Inert)),
            ..variant("B", 1)
        },
    );

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let baz = model.add_field(bar, field("baz", 0, Store));
    let boom = model.add_field(bar, field("boom", 1, Store));
    model.add_field(bar, field("bang", 2, Read));
    let qux = model.add_field(
        bar,
        Field {
            schema: Some(spanned(schema)),
            ..field("qux", 3, Write)
        },
    );

    let entries = entries(quote! { foo::bar { boom(&a), baz(&mut b) => c } }, &model);
    let interactions = interactions(&entries, &model);

    similar_asserts::assert_eq!(
        expected: Gate {
            interactions: &interactions,
            reads: Vec::new(),
            writes: vec![super::Write {
                transaction: transaction(bar, 31, 0),
                values: IndexMap::from([
                    (baz, Value::Provided(&interactions[1])),
                    (boom, Value::Provided(&interactions[0])),
                    (qux, Value::Inert(b)),
                ]),
                preserved: None,
            }],
            requirements: Vec::new(),
        },
        found: GateBuilder::new(&interactions).build(&model)
            .expect("expected the entries to be valid"),
        "expected the write to `bar` to contain the transition of `baz`, the view of `boom`, and variant `B` of \
         `qux`",
    );
}

/// In this model, enumerated store field `baz` and numeric store fields `qux` and `bang` reside in register `bar`
/// with write field `boom`, demonstrating how a gate accepts the resource of a field, and which bits it writes to
/// the field, for each way of providing the value.
#[test]
fn written_values() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 1));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(
        bar,
        Field {
            schema: Some(spanned(schema)),
            ..field("baz", 0, Store)
        },
    );
    model.add_field(
        bar,
        Field {
            domain: spanned(Domain::new(5, 2).expect("expected `5:2` to be a valid domain")),
            ..field("qux", 2, Store)
        },
    );
    model.add_field(bar, field("bang", 6, Store));
    model.add_field(bar, field("boom", 7, Write));

    let entries = entries(
        quote! { foo::bar { baz(a) => A, qux(b) => 9, bang(&c), boom(&mut d) => e } },
        &model,
    );
    let interactions = interactions(&entries, &model);

    for (interaction, (resource, bits)) in interactions.iter().zip([
        (
            quote! { foo::bar::baz::Baz<State__foo__bar__baz> },
            quote! {
                <foo::bar::baz::A as foo::bar::baz::State>::VALUE as u32
            },
        ),
        (
            quote! { foo::bar::qux::Qux<State__foo__bar__qux> },
            quote! {
                const {
                    let value =
                        <::proto_hal::stasis::UInt8<{ 9 }> as foo::bar::qux::State>::VALUE as u32;
                    assert!(value <= 15, "value exceeds field `qux`");
                    value
                }
            },
        ),
        (
            quote! { &foo::bar::bang::Bang<State__foo__bar__bang> },
            quote! {
                <State__foo__bar__bang as foo::bar::bang::State>::VALUE as u32
            },
        ),
        (
            quote! { &mut foo::bar::boom::Boom },
            quote! { foo__bar__boom & 1 },
        ),
    ]) {
        let name = &*model[interaction.field].name;

        similar_asserts::assert_eq!(
            expected: resource.to_string(),
            found: interaction.resource_ty(&model).to_string(),
            "expected the gate to borrow the resource of field `{name}`, unless the gate transitions the field",
        );
        similar_asserts::assert_eq!(
            expected: bits.to_string(),
            found: interaction.write_bits(&model).to_string(),
            "expected the bits written to field `{name}` to be known at compile time only if the field is static",
        );
    }
}

/// In this model, a gate transitions field `baz` to an inferred state, demonstrating that a generic parameter of
/// the gate represents the state.
#[test]
fn inferred_states() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(bar, field("baz", 0, Store));

    let entries = entries(quote! { foo::bar::baz(a) => _ }, &model);
    let interactions = interactions(&entries, &model);
    let interaction = &interactions[0];

    similar_asserts::assert_eq!(
        expected: vec!["State__foo__bar__baz", "Destination__foo__bar__baz"],
        found: interaction
            .generics(&model)
            .map(|generic| generic.to_string())
            .collect::<Vec<_>>(),
        "expected the gate to be generic over the state `baz` inhabits as passed, and the inferred state",
    );
    similar_asserts::assert_eq!(
        expected: Some(quote! { foo::bar::baz::Baz<Destination__foo__bar__baz> }.to_string()),
        found: interaction
            .produced_ty(&model)
            .map(|ty| ty.to_string()),
        "expected the gate to produce the resource of `baz` inhabiting the inferred state",
    );
    similar_asserts::assert_eq!(
        expected: quote! {
            const {
                let value = <Destination__foo__bar__baz as foo::bar::baz::State>::VALUE as u32;
                assert!(value <= 1, "value exceeds field `baz`");
                value
            }
        }
        .to_string(),
        found: interaction.write_bits(&model).to_string(),
        "expected the gate to write the value of the inferred state to `baz`",
    );
}

/// In this model, store fields `baz` and `boom` reside in register `bar`, and write field `qux` in register `bang`,
/// demonstrating that a gate preserves the store fields it does not transition, along with the bits left unoccupied
/// by any field, and reads only the registers with bits to preserve.
#[test]
fn preservation() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let baz = model.add_field(bar, field("baz", 0, Store));
    model.add_field(bar, field("boom", 1, Store));
    let bang = model.add_register(foo, register("bang", 4));
    let qux = model.add_field(bang, field("qux", 0, Write));

    let entries = entries(
        quote! { foo { bar::baz(&mut a) => c, bang::qux(&mut b) => c } },
        &model,
    );
    let interactions = interactions(&entries, &model);

    similar_asserts::assert_eq!(
        expected: Gate {
            interactions: &interactions,
            reads: vec![transaction(bar, 31, 0)],
            writes: vec![
                super::Write {
                    transaction: transaction(bar, 31, 0),
                    values: IndexMap::from([(baz, Value::Provided(&interactions[0]))]),
                    preserved: NonZero::new(0xffff_fffe),
                },
                super::Write {
                    transaction: transaction(bang, 31, 0),
                    values: IndexMap::from([(qux, Value::Provided(&interactions[1]))]),
                    preserved: None,
                },
            ],
            requirements: Vec::new(),
        },
        found: GateBuilder::new(&interactions).preserve().build(&model)
            .expect("expected the entries to be valid"),
        "expected the gate to preserve the bits of `bar` apart from that of `baz`, and no bits of `bang`",
    );
}

/// In this model, register `bar` may be accessed at widths of 1, 2, and 4 bytes, and hosts fields `baz`, `boom`,
/// and `bang` in its first three bytes, demonstrating that a gate performs the narrowest permitted access
/// covering the fields the gate writes to.
#[test]
fn subword_writes() {
    let model = subword_model();

    for (input, expected) in [
        (quote! { foo::bar { boom(&mut a) => b } }, "15:8"),
        (
            quote! { foo::bar { baz(&mut a) => b, boom(&mut c) => d } },
            "15:0",
        ),
        (
            quote! { foo::bar { baz(&a), boom(&mut b) => c, bang(&mut d) => e } },
            "31:0",
        ),
    ] {
        let entries = entries(input.clone(), &model);
        let interactions = interactions(&entries, &model);
        let gate = GateBuilder::new(&interactions)
            .build(&model)
            .expect("expected the entries to be valid");

        similar_asserts::assert_eq!(
            expected: vec![expected.to_string()],
            found: gate
                .writes
                .iter()
                .map(|write| write.transaction.domain.to_string())
                .collect::<Vec<_>>(),
            "expected `{input}` to write to the narrowest aligned domain covering the fields",
        );
    }
}

/// In this model, software may access the first byte of register `bar`, or its first two, demonstrating that a gate
/// writing to field `boom` in the second byte must contain field `baz` in the first.
#[test]
fn positioned_writes() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(
        foo,
        Register {
            access: vec![access(1, Some(0)), access(2, Some(0))],
            ..register("bar", 0)
        },
    );
    model.add_field(bar, field("baz", 0, Write));
    model.add_field(bar, field("boom", 8, Write));

    for (input, expected) in [
        (quote! { foo::bar::baz(&mut a) => b }, None),
        (
            quote! { foo::bar::boom(&mut a) => b },
            Some(
                "expected gate to contain `baz`, as the gate writes to bits `15:0` of register `bar`",
            ),
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: expected.map(ToString::to_string),
            found: try_write(input.clone(), &model)
                .err()
                .map(|error| error.to_string()),
            "expected `{input}` to be accepted only if a permitted access covers no other fields",
        );
    }
}

/// In the same model as [`subword_writes`], a gate reads field `baz` and writes to field `boom`, demonstrating that
/// a gate preserves only bits it writes to, and that the read covers these bits along with the fields read.
#[test]
fn subword_preservation() {
    let model = subword_model();
    let entries = entries(
        quote! { foo::bar { baz(&mut a), boom(&mut b) => c } },
        &model,
    );
    let interactions = interactions(&entries, &model);
    let gate = GateBuilder::new(&interactions)
        .preserve()
        .build(&model)
        .expect("expected the entries to be valid");
    let bar = model.parent(entries[0].0);

    similar_asserts::assert_eq!(
        expected: vec![transaction(bar, 15, 0)],
        found: gate.reads,
        "expected the read of `bar` to cover `baz` and the byte containing `boom`",
    );
    similar_asserts::assert_eq!(
        expected: vec![(transaction(bar, 15, 8), NonZero::new(0xfe00))],
        found: gate
            .writes
            .iter()
            .map(|write| (write.transaction, write.preserved))
            .collect::<Vec<_>>(),
        "expected the gate to write to only the byte containing `boom`, preserving the other bits of the byte",
    );
}

/// A transaction accesses the second byte of register `bar`, demonstrating that the bits accessed are represented
/// at their position within the register.
#[test]
fn subword_transactions() {
    let model = subword_model();
    let bar = model
        .registers(model.peripherals().next().expect("expected a peripheral"))
        .next()
        .expect("expected a register");
    let transaction = transaction(bar, 15, 8);

    similar_asserts::assert_eq!(
        expected: quote! {
            let foo__bar =
                (unsafe { ::core::ptr::read_volatile(1 as *const u8) } as u32) << 8u8;
        }
        .to_string(),
        found: transaction.read(&model).to_string(),
        "expected the read to shift the byte to bits `15:8`",
    );
    similar_asserts::assert_eq!(
        expected: quote! {
            unsafe { ::core::ptr::write_volatile(1 as *mut u8, ((bits) >> 8u8) as u8) };
        }
        .to_string(),
        found: transaction.write(quote! { bits }, &model).to_string(),
        "expected the write to consist of bits `15:8`",
    );
}

/// In this model, software may write to field `bang` only while field `baz` inhabits `A`, or field `boom` inhabits
/// `A`, demonstrating that the gate requires (1) to be satisfied by the states that `baz` and `boom` inhabit
/// immediately before the write to `bang`:
///
/// ```text
/// bang --(1)--> baz.A | boom.A
/// ```
#[test]
fn affordance_requirements() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));
    model.add_variant(schema, variant("B", 1));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let [baz, boom] = [("baz", 0), ("boom", 1)].map(|(name, bit)| {
        model.add_field(
            bar,
            Field {
                schema: Some(spanned(schema)),
                ..field(name, bit, Store)
            },
        )
    });
    let qux = model.add_register(foo, register("qux", 4));
    model.add_field(
        qux,
        Field {
            affordance_entitlements: Some(spanned(space([
                vec![(baz, vec![0])],
                vec![(boom, vec![0])],
            ]))),
            ..field("bang", 0, Store)
        },
    );

    type Expected = for<'a> fn(&'a [Interaction<'a>]) -> [Option<Stasis<'a>>; 2];

    for (input, writer, expected, reason) in [
        (
            quote! { foo { qux::bang(a) => true, bar::baz(&b) } },
            0,
            (|interactions| [Some(Stasis::Unchanged(&interactions[1])), None]) as Expected,
            "`baz` is viewed, and the gate does not contain `boom`",
        ),
        (
            quote! { foo { bar { baz(a) => A, boom(&mut b) => c }, qux::bang(d) => true } },
            2,
            |interactions| {
                [
                    Some(Stasis::Transitioned(&interactions[0])),
                    Some(Stasis::Dynamic),
                ]
            },
            "`baz` enters `A` before the write, and `boom` is dynamic",
        ),
        (
            quote! { foo { qux::bang(a) => true, bar { baz(b) => A, boom(&c) } } },
            0,
            |interactions| {
                [
                    Some(Stasis::Unchanged(&interactions[1])),
                    Some(Stasis::Unchanged(&interactions[2])),
                ]
            },
            "`baz` enters `A` only after the write",
        ),
    ] {
        let entries = entries(input.clone(), &model);
        let interactions = interactions(&entries, &model);
        let [baz_stasis, boom_stasis] = expected(&interactions);

        similar_asserts::assert_eq!(
            expected: vec![Requirement {
                name: AFFORDANCE,
                interaction: &interactions[writer],
                fields: vec![(baz, baz_stasis), (boom, boom_stasis)],
            }],
            found: GateBuilder::new(&interactions).preserve().build(&model)
                .expect("expected the entries to be valid")
                .requirements,
            "expected `{input}` to require (1) of `baz` and `boom` as they are before the write, as {reason}",
        );
    }
}

/// In this model, fields `baz` and `boom` reside in different registers and have the states `A`, `B`, and `C`, and
/// a state of `baz` requires a state of `boom`, demonstrating that the statewise entitlements of `baz` are
/// required after a transition of `baz`, and after a transition of `boom` that may leave them unsatisfied:
///
/// ```text
/// baz.B --(1)--> boom.{A, B}
/// ```
#[test]
fn statewise_requirements() {
    let (model, [baz, boom]) = statewise_model();

    type Expected = for<'a> fn(&'a [Interaction<'a>]) -> Vec<[Option<Stasis<'a>>; 2]>;

    for (input, expected, reason) in [
        (
            quote! { foo { bar::baz(a) => A } },
            (|interactions| vec![[Some(Stasis::Transitioned(&interactions[0])), None]]) as Expected,
            "`baz` is transitioned",
        ),
        (
            quote! { foo { qux::boom(a) => B } },
            |_| vec![],
            "`boom.B` satisfies (1)",
        ),
        (
            quote! { foo { qux::boom(a) => C, bar::baz(&b) } },
            |interactions| {
                vec![[
                    Some(Stasis::Unchanged(&interactions[1])),
                    Some(Stasis::Transitioned(&interactions[0])),
                ]]
            },
            "`boom.C` leaves (1) unsatisfied if `baz` inhabits `B`",
        ),
        (
            quote! { foo { qux::boom(&mut a) => b, bar::baz(&c) } },
            |interactions| {
                vec![[
                    Some(Stasis::Unchanged(&interactions[1])),
                    Some(Stasis::Dynamic),
                ]]
            },
            "`boom` may enter `C`",
        ),
        (
            quote! { foo { qux::boom(a) => C, bar::baz(b) => A } },
            |interactions| {
                vec![
                    [
                        Some(Stasis::Unchanged(&interactions[1])),
                        Some(Stasis::Transitioned(&interactions[0])),
                    ],
                    [
                        Some(Stasis::Transitioned(&interactions[1])),
                        Some(Stasis::Transitioned(&interactions[0])),
                    ],
                ]
            },
            "`boom` enters `C` before `baz` enters `A`",
        ),
    ] {
        let entries = entries(input.clone(), &model);
        let interactions = interactions(&entries, &model);
        let gate = GateBuilder::new(&interactions)
            .preserve()
            .build(&model)
            .expect("expected the entries to be valid");
        let expected = expected(&interactions)
            .into_iter()
            .map(|[baz_stasis, boom_stasis]| Requirement {
                name: STATEWISE,
                interaction: interactions
                    .iter()
                    .find(|interaction| interaction.field == baz)
                    .expect("expected the gate to contain `baz`"),
                fields: vec![(baz, baz_stasis), (boom, boom_stasis)],
            })
            .collect::<Vec<_>>();

        similar_asserts::assert_eq!(
            expected: expected,
            found: gate.requirements,
            "expected `{input}` to require (1) of `baz` and `boom` as they are after the write, as {reason}",
        );
    }
}

/// In this model, hardware may write to field `boom` while field `baz` inhabits `A`, demonstrating that the
/// hardware affordance entitlements of `boom` are required after a static transition of `boom`, and after a
/// transition of `baz` that may satisfy them:
///
/// ```text
/// boom --(1)--> baz.A
/// ```
#[test]
fn hardware_affordance_requirements() {
    let (model, [baz, boom, _]) = volatile_model();

    type Expected = for<'a> fn(&'a [Interaction<'a>]) -> Option<[Option<Stasis<'a>>; 2]>;

    for (input, expected, reason) in [
        (
            quote! { foo { qux::boom(a) => A, bar::baz(&b) } },
            (|interactions| {
                Some([
                    Some(Stasis::Unchanged(&interactions[1])),
                    Some(Stasis::Transitioned(&interactions[0])),
                ])
            }) as Expected,
            "`boom` can be static only if (1) is not satisfied",
        ),
        (
            quote! { foo { bar::baz(a) => A, qux::boom(&b), bang::bang(&c) } },
            |interactions| {
                Some([
                    Some(Stasis::Transitioned(&interactions[0])),
                    Some(Stasis::Unchanged(&interactions[1])),
                ])
            },
            "`baz.A` satisfies (1)",
        ),
        (
            quote! { foo { bar::baz(a) => B } },
            |_| None,
            "`baz.B` does not satisfy (1)",
        ),
    ] {
        let entries = entries(input.clone(), &model);
        let interactions = interactions(&entries, &model);
        let gate = GateBuilder::new(&interactions)
            .preserve()
            .build(&model)
            .expect("expected the entries to be valid");
        let found = gate
            .requirements
            .iter()
            .find(|requirement| requirement.name == HARDWARE_AFFORDANCE)
            .map(|requirement| requirement.fields.clone());

        similar_asserts::assert_eq!(
            expected: expected(&interactions)
                .map(|[baz_stasis, boom_stasis]| vec![(baz, baz_stasis), (boom, boom_stasis)]),
            found: found,
            "expected `{input}` to require (1), if at all, of the fields as they are after the write, as {reason}",
        );
    }
}

/// In this model, hardware may write to field `boom` while field `baz` inhabits `A`, and to field `bang` while
/// `boom` inhabits `B`, demonstrating that a field is considered mutated when hardware may write to the field,
/// which may permit hardware to write to other fields:
///
/// ```text
/// boom --(1)--> baz.A
/// bang --(2)--> boom.B
/// ```
#[test]
fn mutations() {
    let (model, [baz, boom, bang]) = volatile_model();

    for (input, expected, reason) in [
        (
            quote! { foo { bar::baz(a) => B } },
            vec![(baz, Some(1))],
            "`baz.B` does not satisfy (1)",
        ),
        (
            quote! { foo { bar::baz(a) => A } },
            vec![(baz, Some(0)), (boom, None), (bang, None)],
            "`baz.A` satisfies (1), so `boom` may enter `B`, satisfying (2)",
        ),
        (
            quote! { foo { bar::baz(a) => _ } },
            vec![(baz, None), (boom, None), (bang, None)],
            "the inferred state may be `baz.A`, which satisfies (1)",
        ),
        (
            quote! { foo { qux::boom(a) => A } },
            vec![(boom, Some(0))],
            "`boom.A` does not satisfy (2)",
        ),
    ] {
        let entries = entries(input.clone(), &model);

        similar_asserts::assert_eq!(
            expected: expected,
            found: Mutation::entailed_by(&interactions(&entries, &model), &model)
                .iter()
                .map(|mutation| (mutation.field, mutation.value))
                .collect::<Vec<_>>(),
            "expected `{input}` to entail the mutations, as {reason}",
        );
    }
}

/// Create a model with store field `baz`, and volatile store fields `boom` and `bang`, each exposing the variants
/// `A` and `B`, in different registers. Hardware may write to `boom` while `baz` inhabits `A`, and to `bang` while
/// `boom` inhabits `B`.
fn volatile_model() -> (Model, [FieldId; 3]) {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));
    model.add_variant(schema, variant("B", 1));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let fields @ [baz, boom, bang] = [
        ("bar", 0, "baz", Store),
        ("qux", 4, "boom", VolatileStore),
        ("bang", 8, "bang", VolatileStore),
    ]
    .map(|(name, offset, child, access_modality)| {
        let register = model.add_register(foo, register(name, offset));

        model.add_field(
            register,
            Field {
                schema: Some(spanned(schema)),
                ..field(child, 0, access_modality)
            },
        )
    });
    model[boom].hardware_affordance_entitlements = Some(spanned(space([vec![(baz, vec![0])]])));
    model[bang].hardware_affordance_entitlements = Some(spanned(space([vec![(boom, vec![1])]])));

    (model, fields)
}

/// In the first model, state `B` of field `baz` requires field `boom` to inhabit `A` or `B`, and in the second,
/// hardware may write to field `boom` while field `baz` inhabits `A`, demonstrating the errors produced for gates
/// containing too few fields to satisfy entitlements after a transition.
#[test]
fn invalid_requirements() {
    let (statewise, ..) = statewise_model();
    let (volatile, ..) = volatile_model();

    for (model, input, expected) in [
        (
            &statewise,
            quote! { foo { qux::boom(a) => C } },
            vec![
                "transition to `boom.C` implicates field `baz`, which must be provided, as its statewise entitlements \
                 may become unsatisfied",
            ],
        ),
        (
            &statewise,
            quote! { foo { bar::baz(a) => B } },
            vec![
                "transition to `baz.B` implicates field `boom`, which must be provided to satisfy `boom.{A, B}`",
            ],
        ),
        (
            &volatile,
            quote! { foo { bar::baz(a) => A } },
            vec![
                "transition to `baz.A` implicates field `boom`, which must be provided, as it may become volatile",
                "transition to `baz.A` implicates field `bang`, which must be provided, as it may become volatile",
            ],
        ),
        (
            &volatile,
            quote! { foo { bar::baz(&mut a) => A } },
            vec![
                "transition of field `baz` implicates field `boom`, which must be provided, as it may become volatile",
                "transition of field `baz` implicates field `bang`, which must be provided, as it may become volatile",
            ],
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: expected.into_iter().map(str::to_string).collect::<Vec<_>>(),
            found: errors(try_write(input.clone(), model)),
            "expected an error to be produced for each requirement that cannot be satisfied in `{input}`",
        );
    }
}

/// In this model, writing to field `baz` requires either `boom.A`, or both `bang.A` and `qux.A`, demonstrating that the
/// error names the fields omitted from each pattern of the space.
#[test]
fn omitted_implicated_fields() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let [boom, bang, qux] = [("boom", 4), ("bang", 8), ("qux", 12)].map(|(name, offset)| {
        let register = model.add_register(foo, register(name, offset));

        model.add_field(
            register,
            Field {
                schema: Some(spanned(schema)),
                ..field(name, 0, Store)
            },
        )
    });
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(
        bar,
        Field {
            affordance_entitlements: Some(spanned(space([
                vec![(boom, vec![0])],
                vec![(bang, vec![0]), (qux, vec![0])],
            ]))),
            ..field("baz", 0, Write)
        },
    );

    for (input, expected) in [
        (
            quote! { foo { bar::baz(&mut a) => 1 } },
            vec![
                "write to field `baz` implicates field `boom` or fields `bang` and `qux`, which must be provided to \
                 satisfy `boom.A | bang.A & qux.A`",
            ],
        ),
        (
            quote! { foo { bar::baz(&mut a) => 1, qux::qux(&b) } },
            vec![
                "write to field `baz` implicates field `boom` or field `bang`, which must be provided to satisfy \
                 `boom.A | bang.A & qux.A`",
            ],
        ),
        (
            quote! { foo { bar::baz(&mut a) => 1, boom::boom(&b) } },
            vec![],
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: expected.into_iter().map(str::to_string).collect::<Vec<_>>(),
            found: errors(try_write(input.clone(), &model)),
            "expected the error for `{input}` to name only the fields yet to be provided",
        );
    }
}

/// Create a model with store fields `baz` and `boom`, each exposing the variants `A`, `B`, and `C`, in different
/// registers, where `baz.B` requires `boom.{A, B}`.
fn statewise_model() -> (Model, [FieldId; 2]) {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    let [_, b, _] = [("A", 0), ("B", 1), ("C", 2)]
        .map(|(name, discriminant)| model.add_variant(schema, variant(name, discriminant)));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let [baz, boom] = [("bar", 0, "baz"), ("qux", 4, "boom")].map(|(name, offset, child)| {
        let register = model.add_register(foo, register(name, offset));

        model.add_field(
            register,
            Field {
                schema: Some(spanned(schema)),
                domain: spanned(Domain::new(1, 0).expect("expected `1:0` to be a valid domain")),
                ..field(child, 0, Store)
            },
        )
    });
    model[baz].statewise_entitlements = [(b, spanned(space([vec![(boom, vec![0, 1])]])))].into();

    (model, [baz, boom])
}

/// In this model, software may write to field `bang` only while fields `baz` and `boom` inhabit `1`, or field `qux`
/// inhabits `1`, demonstrating the predicate rendered from a requirement.
#[test]
fn predicates() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let [baz, boom, qux] = [("baz", 0), ("boom", 1), ("qux", 2)]
        .map(|(name, bit)| model.add_field(bar, field(name, bit, Store)));
    let bang = model.add_register(foo, register("bang", 4));
    model.add_field(
        bang,
        Field {
            affordance_entitlements: Some(spanned(space([
                vec![(baz, vec![1]), (boom, vec![1])],
                vec![(qux, vec![1])],
            ]))),
            ..field("bang", 0, Store)
        },
    );

    let entries = entries(
        quote! { foo { bar { baz(a) => true, boom(&b) }, bang::bang(c) => true } },
        &model,
    );
    let interactions = interactions(&entries, &model);
    let gate = GateBuilder::new(&interactions)
        .preserve()
        .build(&model)
        .expect("expected the entries to be valid");

    similar_asserts::assert_eq!(
        expected: vec![
            quote! {
                foo::bang::bang::AffordanceResources<
                    ::proto_hal::stasis::Bool<{ true }>, State__foo__bar__boom, ::proto_hal::stasis::Dynamic
                >: foo::bang::bang::Affordance
            }
            .to_string()
        ],
        found: gate
            .requirements
            .iter()
            .map(|requirement| requirement.render(&model).to_string())
            .collect::<Vec<_>>(),
        "expected the predicate to contain the state `baz` enters, the state `boom` inhabits as passed, and `qux` \
         as dynamic, as the gate does not contain `qux`",
    );
}

/// In this model, none of the fields can be read as provided, demonstrating the errors produced for each.
#[test]
fn invalid_reads() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(
        schema,
        Variant {
            access: Some(spanned(AccessQualifier::Write)),
            ..variant("A", 0)
        },
    );

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let boom = model.add_register(foo, register("boom", 4));
    model.add_field(bar, field("baz", 0, Write));
    model.add_field(
        bar,
        Field {
            schema: Some(spanned(schema)),
            ..field("qux", 1, ReadWrite)
        },
    );
    model.add_field(bar, field("bang", 2, Store));
    model.add_field(boom, field("baz", 0, VolatileStore));
    model.add_field(boom, field("qux", 1, Read));

    for (input, expected) in [
        (
            quote! { foo::bar::baz(&mut a) },
            "cannot read field `baz` with modality `write`",
        ),
        (
            quote! { foo::bar::qux(&mut a) },
            "field `qux` exposes no readable variants",
        ),
        (
            quote! { foo::bar::bang(&mut a) },
            "expected `&`, as only software can change the value of field `bang` with modality `store`",
        ),
        (
            quote! { foo::boom::baz(&a) },
            "expected `&mut`, as hardware may change the value of field `baz` with modality `volatile store`",
        ),
        (
            quote! { foo::bar::bang(&mut a) => 1 },
            "unexpected write in `read` gate",
        ),
        (
            quote! { foo::bar { bang(&a), bang(&a) } },
            "duplicate entry for field `bang`",
        ),
        (
            quote! { foo { boom::baz(&mut a), bar::bang(&b), boom::qux(&mut c) } },
            "expected entries of register `boom` to be contiguous, as its fields are read simultaneously",
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: vec![expected.to_string()],
            found: errors(try_read(input.clone(), &model)),
            "expected a single error to be produced for `{input}`",
        );
    }
}

/// In this model, no combination of the fields can be written to as provided, demonstrating the errors produced for
/// each.
#[test]
fn invalid_writes() {
    let mut model = Model::new(spanned(4));
    let schema = schema(&mut model);
    model.add_variant(schema, variant("A", 0));

    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    let baz = model.add_field(
        bar,
        Field {
            schema: Some(spanned(schema)),
            ..field("baz", 0, Store)
        },
    );
    model.add_field(bar, field("qux", 1, Read));
    model.add_field(bar, field("bang", 2, VolatileStore));
    let boom = model.add_register(foo, register("boom", 4));
    model.add_field(boom, field("baz", 0, Write));
    model.add_field(boom, field("bang", 1, Store));
    let qux = model.add_register(foo, register("qux", 8));
    model.add_field(
        qux,
        Field {
            affordance_entitlements: Some(spanned(space([vec![(baz, vec![0])]]))),
            ..field("baz", 0, Store)
        },
    );

    for (input, expected) in [
        (
            quote! { foo::boom::bang(&mut a) },
            "unexpected read in `write` gate",
        ),
        (
            quote! { foo::bar::qux(&mut a) => 1 },
            "cannot write to field `qux` with modality `read`",
        ),
        (
            quote! { foo::bar::qux(&a) },
            "cannot view field `qux` with modality `read`, which has no state",
        ),
        (
            quote! { foo::bar::bang(a) => true },
            "expected `&mut`, as hardware may write to field `bang` with modality `volatile store`",
        ),
        (
            quote! { foo::boom::baz(a) => true },
            "expected `&mut`, as field `baz` with modality `write` has no state",
        ),
        (
            quote! { foo::bar::baz(&a) => A },
            "expected `&mut`, as the gate writes to field `baz`",
        ),
        (
            quote! { foo::bar::baz(a) },
            "expected `&`, as the gate views field `baz`",
        ),
        (
            quote! { foo::bar::baz(a) => b.c },
            "expected name of variant exposed by field `baz`",
        ),
        (
            quote! { foo::bar::baz(a) => B },
            "cannot find variant `B` exposed by field `baz`",
        ),
        (
            quote! { foo::bar::baz(a) => A },
            "expected gate to contain `bang`, as the gate writes to bits `31:0` of register `bar`",
        ),
        (
            quote! { foo { boom::baz(&mut a) => 1, bar::baz(b) => A, boom::bang(c) => true } },
            "expected entries of register `boom` to be contiguous, as its fields are written to simultaneously",
        ),
        (
            quote! { foo { boom { baz(&mut a) => 1, bang(b) => true }, bar::baz(&c) } },
            "unexpected view of unincumbent field `baz`",
        ),
        (
            quote! { foo::qux::baz(a) => true },
            "transition of field `baz` implicates field `baz`, which must be provided to satisfy `baz.A`",
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: vec![expected.to_string()],
            found: errors(try_write(input.clone(), &model)),
            "expected a single error to be produced for `{input}`",
        );
    }
}

/// In this model, store field `baz` resides in register `bar` with fields `boom` and `bang`, which cannot be
/// preserved, and store field `qux` resides in register `boom`, demonstrating the errors produced when the entries
/// cannot be combined as provided.
#[test]
fn invalid_modifications() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(bar, field("baz", 0, Store));
    model.add_field(bar, field("boom", 1, VolatileStore));
    model.add_field(bar, field("bang", 2, ReadWrite));
    let boom = model.add_register(foo, register("boom", 4));
    model.add_field(boom, field("qux", 0, Store));
    model.add_field(boom, field("bang", 1, Read));

    for (input, expected) in [
        (
            quote! { foo::bar::baz(&mut a) => b },
            "expected gate to contain `boom` and `bang`, as the gate writes to bits `31:0` of register `bar`",
        ),
        (
            quote! { foo { boom::qux(a) => true, boom::bang(&mut b) } },
            "expected read of field `bang` to precede writes and transitions",
        ),
        (
            quote! { foo { boom::qux(&a), boom::qux(a) => true } },
            "duplicate entry for field `qux`",
        ),
        (
            quote! { foo { boom::bang(&a), boom::qux(b) => true } },
            "expected `&mut`, as hardware may change the value of field `bang` with modality `read`",
        ),
        (
            quote! { foo { boom::qux(&a) } },
            "unexpected view of unincumbent field `qux`",
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: vec![expected.to_string()],
            found: errors(try_modify(input.clone(), &model)),
            "expected a single error to be produced for `{input}`",
        );
    }
}

/// In this model, register `bar` permits access to two of its four bytes at a time, and contains fields `baz` and
/// `qux` in the first byte and field `boom` in the last, demonstrating that a gate cannot access all three fields.
#[test]
fn inaccessible_fields() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(
        foo,
        Register {
            access: vec![access(2, None)],
            ..register("bar", 0)
        },
    );
    for (name, msb, lsb, modality) in [
        ("baz", 3, 0, VolatileStore),
        ("qux", 7, 4, VolatileStore),
        ("boom", 31, 24, Store),
    ] {
        model.add_field(
            bar,
            Field {
                domain: spanned(Domain::new(msb, lsb).expect("expected the bits to be in order")),
                ..field(name, lsb, modality)
            },
        );
    }

    for (gate, result) in [
        (
            "a read of the fields",
            try_read(
                quote! { foo::bar { baz(&mut a), qux(&mut b), boom(&c) } },
                &model,
            ),
        ),
        (
            "a write to the fields",
            try_write(
                quote! { foo::bar { baz(&mut a) => 1, qux(&mut b) => 2, boom(&mut c) => 3 } },
                &model,
            ),
        ),
        (
            "a read of `baz` and `qux`, and a write to `boom` which preserves bits",
            try_modify(
                quote! { foo::bar { baz(&mut a), qux(&mut b), boom(&mut c) => 1 } },
                &model,
            ),
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: vec![
                "fields `baz`, `qux`, and `boom`, occupying bits `7:0` and `31:24` of register `bar` with access \
                 `{2}`, cannot be covered by a single access"
                    .to_string(),
            ],
            found: errors(result),
            "expected a single error, naming the fields and the regions they occupy, to be produced for {gate}",
        );
    }
}

/// A model of register `bar`, which may be accessed at widths of 1, 2, and 4 bytes, and hosts a field in each of
/// its first three bytes.
fn subword_model() -> Model {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(
        foo,
        Register {
            access: vec![access(1, None), access(2, None), access(4, None)],
            ..register("bar", 0)
        },
    );
    model.add_field(bar, field("baz", 0, VolatileStore));
    model.add_field(bar, field("boom", 8, Store));
    model.add_field(bar, field("bang", 16, Store));

    model
}

/// Create an access of the provided width, optionally at the provided position.
fn access(width: Word, position: Option<Word>) -> Access {
    Access {
        width: spanned(width),
        position: position.map(spanned),
    }
}

/// Create a transaction accessing the provided bits of the provided register.
fn transaction(register: RegisterId, msb: u8, lsb: u8) -> Transaction {
    Transaction {
        register,
        domain: Domain::new(msb, lsb).expect("expected the bits to be in order"),
    }
}

/// In this model, register `bar` contains store fields `baz` and `boom`, and register `qux` contains store field
/// `bang`, demonstrating that the errors of each stage of building a gate are emitted together.
#[test]
fn several_errors() {
    let mut model = Model::new(spanned(4));
    let foo = model.add_peripheral(peripheral("foo", 0));
    let bar = model.add_register(foo, register("bar", 0));
    model.add_field(bar, field("baz", 0, Store));
    model.add_field(bar, field("boom", 1, Store));
    let qux = model.add_register(foo, register("qux", 4));
    model.add_field(qux, field("bang", 0, Store));

    for (input, expected) in [
        (
            quote! { foo { bang::baz(a) => true, bar::bang(&b) } },
            [
                "cannot find register `bang` in peripheral `foo`",
                "cannot find field `bang` in register `bar`",
            ],
        ),
        (
            quote! {
                foo { bar::baz(a) => true, bar::baz(&b), qux::bang(c) => true, bar::boom(d) => true }
            },
            [
                "duplicate entry for field `baz`",
                "expected entries of register `bar` to be contiguous, as its fields are written to simultaneously",
            ],
        ),
        (
            quote! { foo { bar::baz(&a), qux::bang(&b) } },
            [
                "unexpected view of unincumbent field `baz`",
                "unexpected view of unincumbent field `bang`",
            ],
        ),
    ] {
        similar_asserts::assert_eq!(
            expected: expected.map(str::to_string).to_vec(),
            found: errors(try_modify(input.clone(), &model)),
            "expected an error to be produced for each mistake in `{input}`",
        );
    }
}

/// The messages of the errors produced instead of rendering a gate.
fn errors(result: Result<TokenStream>) -> Vec<String> {
    result
        .err()
        .into_iter()
        .flatten()
        .map(|error| error.to_string())
        .collect()
}

/// The entries of a gate with the provided input.
fn entries(input: TokenStream, model: &Model) -> Vec<(FieldId, Entry)> {
    syn::parse2::<Input>(input)
        .and_then(|input| input.resolve(model))
        .expect("expected the paths to resolve")
}

/// The interactions described by the provided entries, with each entry that borrows a resource being a view.
fn interactions<'a>(entries: &'a [(FieldId, Entry)], model: &Model) -> Vec<Interaction<'a>> {
    entries
        .iter()
        .map(
            |(field, entry)| match (&entry.destination, entry.ownership()) {
                (Some(destination), ..) => Interaction::write(*field, entry, destination, model),
                (None, Ownership::MutablyBorrowed) => Interaction::read(*field, entry, model),
                (None, ..) => Interaction::view(*field, entry, model),
            },
        )
        .collect::<Result<_>>()
        .expect("expected the interactions to be valid")
}

/// Describe the provided output by the names and types of the values it contains.
fn describe(output: &Output) -> String {
    match output {
        Output::Value { ty, .. } => ty.to_string(),
        Output::Structure { name, children } => {
            let children = children
                .iter()
                .map(|(name, child)| format!("{name}: {}", describe(child)))
                .collect::<Vec<_>>();

            format!("{name} {{ {} }}", children.join(", "))
        }
    }
}

/// Add an unnamed schema to the provided model, producing its handle.
fn schema(model: &mut Model) -> SchemaId {
    model.add_schema(Schema {
        name: None,
        docs: Vec::new(),
        span: SPAN,
    })
}
