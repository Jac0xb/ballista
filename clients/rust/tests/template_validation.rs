//! Compiler validation, lowering, typed-bank register allocation, and rejection tests for `BVM2`,
//! mirroring `clients/js/src/compiler.test.ts` and `clients/js/src/register-reuse.test.ts`.

use ballista_sdk::ballista_common::kernel::instruction_word_len;
use ballista_sdk::ballista_common::template::{self as wire, ProgramView};
use ballista_sdk::template::prelude::*;
use ballista_sdk::template::Ed25519Signature;
use ballista_sdk::{
    anchor_account_discriminator, ASSOCIATED_TOKEN_PROGRAM_ID, INSTRUCTIONS_SYSVAR_ID,
    SYSTEM_PROGRAM_ID, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ID,
};

const TAG: &[u8] = b"TAG1";

fn address(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

fn compile(template: Template) -> CompiledTemplate {
    match template.compile() {
        Ok(compiled) => compiled,
        Err(error) => panic!("expected the template to compile: {error}"),
    }
}

#[track_caller]
fn fails(template: Template, message: &str) {
    match template.compile() {
        Ok(_) => panic!("expected a failure containing {message:?}, but the template compiled"),
        Err(error) => assert!(
            error.message().contains(message),
            "expected a failure containing {message:?}, got {:?}",
            error.message()
        ),
    }
}

fn verify(compiled: &CompiledTemplate) -> wire::CapabilityManifest {
    let view = ProgramView::parse(&compiled.bytes).expect("payload parses");
    let manifest = view
        .verify(
            &ID.to_bytes(),
            0,
            Some(&|data| solana_sha256_hasher::hashv(data).to_bytes()),
        )
        .expect("payload verifies");
    assert_eq!(manifest, compiled.manifest);
    manifest
}

fn opcodes(compiled: &CompiledTemplate) -> Vec<u8> {
    let view = ProgramView::parse(&compiled.bytes).expect("payload parses");
    let mut out = Vec::new();
    let mut pc = 0usize;
    while pc < view.code.len() {
        let word = u32::from_le_bytes(view.code[pc]);
        let op = (word & 0xff) as u8;
        let width = instruction_word_len(word).expect("valid instruction");
        out.push(op);
        pc += width;
    }
    out
}

fn transfer() -> Template {
    Template::new()
        .input("amount", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("source", account::signer().writable())
        .account("destination", account::writable())
        .step(system_transfer(
            "systemProgram",
            "source",
            "destination",
            input("amount"),
        ))
}

// ---------------------------------------------------------------------------- BVM2 compiler core

mod bvm2_compiler {
    use super::*;

    #[test]
    fn compiles_the_system_transfer_and_verifies() {
        let compiled = compile(transfer());
        assert_eq!(&compiled.bytes[0..4], b"BVM2");
        assert_eq!(compiled.bytes[4], 2);
        assert_eq!(compiled.stats.cpis, 1);
        assert_eq!(compiled.stats.banks.w64, 1);
        assert_eq!(compiled.stats.banks.w128, 0);
        assert_eq!(compiled.stats.banks.pk, 0);
        assert_eq!(compiled.stats.banks.bytes, 0);
        assert_eq!(compiled.stats.batch_min_iterations, 0);
        assert!(!compiled.stats.emit_event);
        assert_eq!(
            opcodes(&compiled),
            [wire::OP_LOAD_INPUT, wire::OP_INVOKE]
        );
        verify(&compiled);
    }

    #[test]
    fn compiles_a_constant_size_30_recipient_batch_template() {
        let compiled = compile(
            Template::new()
                .input("amount", Type::U64)
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account("source", account::signer().writable())
                .batch(Batch::new(30).account("recipient", account::writable()))
                .step(step::for_each().step(system_transfer(
                    "systemProgram",
                    "source",
                    account::iteration("recipient"),
                    input("amount"),
                ))),
        );
        assert_eq!(compiled.stats.batch_stride, 1);
        assert_eq!(compiled.stats.batch_max_iterations, 30);
        assert_eq!(compiled.stats.max_expanded_cpis, 30);
        assert_eq!(compiled.stats.cpis, 1);
        assert!(compiled.bytes.len() < 180);
        verify(&compiled);
    }

    #[test]
    fn guards_non_idempotent_associated_token_creation_on_account_emptiness() {
        let compiled = compile(
            Template::new()
                .account(
                    "associatedTokenProgram",
                    account::program(ASSOCIATED_TOKEN_PROGRAM_ID),
                )
                .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account(
                    "mint",
                    account::readonly()
                        .address(address(4))
                        .owner(TOKEN_PROGRAM_ID)
                        .min_data_length(82),
                )
                .account(
                    "payer",
                    account::signer().writable().owner(SYSTEM_PROGRAM_ID),
                )
                .account("owner", account::readonly())
                .account("associatedTokenAccount", account::writable())
                .step(ensure_associated_token_account(AtaAccounts {
                    associated_token_program: "associatedTokenProgram".into(),
                    payer: "payer".into(),
                    associated_token_account: "associatedTokenAccount".into(),
                    owner: "owner".into(),
                    mint: "mint".into(),
                    system_program: "systemProgram".into(),
                    token_program: "tokenProgram".into(),
                })),
        );
        assert_eq!(compiled.stats.cpis, 1);
        assert_eq!(compiled.stats.max_expanded_cpis, 1);
        assert_eq!(
            opcodes(&compiled),
            [wire::OP_ACCOUNT_META, wire::OP_INVOKE]
        );
        verify(&compiled);
    }

    #[test]
    fn keeps_named_snapshots_and_rejects_unknown_or_duplicate_variables() {
        let compiled = compile(
            Template::new()
                .input("amount", Type::U64)
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account("source", account::signer().writable())
                .account("destination", account::writable())
                .step(step::snapshot("before", lamports("source")))
                .step(system_transfer(
                    "systemProgram",
                    "source",
                    "destination",
                    input("amount"),
                ))
                .step(step::snapshot("after", lamports("source")))
                .step(step::require(
                    snapshot("after").eq(snapshot("before") - input("amount")),
                )),
        );
        verify(&compiled);
        fails(
            Template::new().step(step::require(snapshot("missing"))),
            "Unknown variable: missing",
        );
        fails(
            Template::new()
                .step(step::let_("value", bool(true)))
                .step(step::let_("value", bool(false)))
                .step(step::require(var("value"))),
            "Variable already defined: value",
        );
    }

    #[test]
    fn compiles_canonical_pda_and_ata_assertions() {
        let compiled = compile(
            Template::new()
                .account(
                    "associatedTokenProgram",
                    account::program(ASSOCIATED_TOKEN_PROGRAM_ID),
                )
                .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
                .account("owner", account::readonly())
                .account("mint", account::readonly())
                .account("associatedTokenAccount", account::readonly())
                .step(assert_ata(
                    "associatedTokenAccount",
                    "owner",
                    "mint",
                    "tokenProgram",
                    "associatedTokenProgram",
                )),
        );
        assert!(opcodes(&compiled).contains(&wire::OP_DERIVE_PDA));
        verify(&compiled);

        let with_bump = compile(
            Template::new()
                .input("bump", Type::U8)
                .account(
                    "associatedTokenProgram",
                    account::program(ASSOCIATED_TOKEN_PROGRAM_ID),
                )
                .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
                .account("owner", account::readonly())
                .account("mint", account::readonly())
                .account("ata", account::readonly())
                .step(
                    assert_ata(
                        "ata",
                        "owner",
                        "mint",
                        "tokenProgram",
                        "associatedTokenProgram",
                    )
                    .bump(input("bump")),
                ),
        );
        assert!(opcodes(&with_bump).contains(&wire::OP_CREATE_PDA));
        verify(&with_bump);

        fails(
            Template::new()
                .input("seed", Type::Bytes(33))
                .account("program", account::program(address(9)))
                .account("candidate", account::readonly())
                .step(step::require(
                    key("candidate").eq(pda("program", [input("seed")])),
                )),
            "PDA seed can exceed 32 bytes",
        );
        fails(
            Template::new()
                .account("program", account::readonly())
                .account("candidate", account::readonly())
                .step(step::require(
                    key("candidate").eq(pda("program", [bytes([1])])),
                )),
            "PDA program account must require executable=true",
        );
    }

    #[test]
    fn requires_pins_and_validates_v2_account_constraints() {
        fails(
            Template::new()
                .account("program", account::executable())
                .step(step::invoke("program")),
            "Invoke program account program must pin an address",
        );
        fails(
            Template::new()
                .account("holder", account::readonly())
                .step(step::require(
                    account_data("holder", 64, ReadType::U64).eq(u64(1)),
                )),
            "unsafe_unpinned()",
        );
        // 2-owner pin satisfies pinning requirement without unsafe_unpinned!
        let dual_owner = compile(
            Template::new()
                .account(
                    "holder",
                    account::readonly()
                        .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                        .min_data_length(165),
                )
                .step(step::require(
                    account_data("holder", 64, ReadType::U64).eq(u64(1)),
                )),
        );
        let view = ProgramView::parse(&dual_owner.bytes).unwrap();
        assert_ne!(view.accounts[0].owner_a_index, wire::NO_INDEX);
        assert_ne!(view.accounts[0].owner_b_index, wire::NO_INDEX);
        assert_ne!(
            view.accounts[0].owner_a_index,
            view.accounts[0].owner_b_index
        );
        verify(&dual_owner);

        // Duplicate owners rejected.
        fails(
            Template::new()
                .account(
                    "holder",
                    account::readonly().owners([TOKEN_PROGRAM_ID, TOKEN_PROGRAM_ID]),
                )
                .step(step::require(bool(true))),
            "distinct",
        );
        // More than 2 owners rejected.
        fails(
            Template::new()
                .account(
                    "holder",
                    account::readonly().owners([
                        TOKEN_PROGRAM_ID,
                        TOKEN_2022_PROGRAM_ID,
                        SYSTEM_PROGRAM_ID,
                    ]),
                )
                .step(step::require(bool(true))),
            "1 or 2",
        );
        // Mutability modes are mutually exclusive.
        fails(
            Template::new()
                .account("a", account::writable().dynamic_writable())
                .step(step::require(bool(true))),
            "At most one of writable, dynamicWritable, or strictReadonly",
        );
        fails(
            Template::new()
                .account("a", account::writable().strict_readonly())
                .step(step::require(bool(true))),
            "At most one of writable, dynamicWritable, or strictReadonly",
        );
        fails(
            Template::new()
                .account("a", account::dynamic_writable().strict_readonly())
                .step(step::require(bool(true))),
            "At most one of writable, dynamicWritable, or strictReadonly",
        );
        // Discriminator length bounds (1..=8).
        fails(
            Template::new()
                .account("a", account::readonly().discriminator([]))
                .step(step::require(bool(true))),
            "1 to 8",
        );
        fails(
            Template::new()
                .account("a", account::readonly().discriminator([1u8; 9]))
                .step(step::require(bool(true))),
            "1 to 8",
        );
        // Valid 8-byte Anchor discriminator raises minDataLength floor automatically.
        let disc = anchor_account_discriminator("Position");
        let with_disc = compile(
            Template::new()
                .account(
                    "pos",
                    account::readonly()
                        .owner(address(5))
                        .discriminator_at(4, disc),
                )
                .step(step::require(
                    account_data("pos", 12, ReadType::U64).eq(u64(1)),
                )),
        );
        let view = ProgramView::parse(&with_disc.bytes).unwrap();
        assert_eq!(view.accounts[0].disc_offset(), 4);
        assert_eq!(view.accounts[0].disc_len, 8);
        assert_eq!(view.accounts[0].min_data_len(), 20);
        verify(&with_disc);
    }

    #[test]
    fn enforces_loop_carry_and_if_assign_rules() {
        // Assign outside loop and outside if/else fails.
        fails(
            Template::new()
                .step(step::let_("total", u64(0)))
                .step(step::assign("total", u64(1))),
            "assign is only valid inside a loop or if/else block",
        );
        // Assign inside if/else IS valid without carry!
        let if_assign = compile(
            Template::new()
                .input("flag", Type::Bool)
                .step(step::let_("x", u64(1)))
                .step(step::if_else(
                    input("flag"),
                    [step::assign("x", u64(2))],
                    [step::assign("x", u64(3))],
                ))
                .step(step::require(var("x").gte(u64(2)))),
        );
        verify(&if_assign);

        // Assign inside loop must be listed in carry.
        fails(
            Template::new()
                .batch(Batch::new(1).account("recipient", account::readonly()))
                .step(step::let_("total", u64(0)))
                .step(step::for_each().step(step::assign("total", u64(1)))),
            "must be listed in the loop's carry",
        );
        // Carried variable must keep its type.
        fails(
            Template::new()
                .batch(Batch::new(1).account("recipient", account::readonly()))
                .step(step::let_("total", u64(0)))
                .step(
                    step::for_each()
                        .step(step::assign("total", bool(true)))
                        .carry("total"),
                ),
            "must keep its u64 type",
        );
        // breakIf outside loop fails.
        fails(
            Template::new().step(step::break_if(bool(true))),
            "breakIf is only valid inside a loop",
        );
        // If nesting depth > 4 fails.
        let mut inner = vec![step::require(bool(true))];
        for _ in 0..5 {
            inner = vec![step::if_(bool(true), inner)];
        }
        fails(Template::new().steps(inner), "exceeds maximum depth of 4");
    }

    #[test]
    fn enforces_capture_return_data_and_legacy_return_data_placement() {
        let captured = compile(
            Template::new()
                .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
                .account(
                    "mint",
                    account::readonly()
                        .owner(TOKEN_PROGRAM_ID)
                        .min_data_length(82),
                )
                .step(
                    step::invoke("tokenProgram")
                        .readonly("mint")
                        .data(data::literal([21])),
                )
                .step(step::capture_return_data_from("ret", "tokenProgram"))
                .step(step::require(
                    read_bytes(var("ret"), 0u32, ReadType::U64).eq(u64(165)),
                )),
        );
        assert!(opcodes(&captured).contains(&wire::OP_CAPTURE_RETURN_DATA));
        assert!(opcodes(&captured).contains(&wire::OP_READ_BYTES));
        verify(&captured);

        // Legacy return_data helper still lowers cleanly to CAPTURE_RETURN_DATA + READ_BYTES.
        let legacy = compile(
            Template::new()
                .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
                .account(
                    "mint",
                    account::readonly()
                        .owner(TOKEN_PROGRAM_ID)
                        .min_data_length(82),
                )
                .step(
                    step::invoke("tokenProgram")
                        .readonly("mint")
                        .data(data::literal([21])),
                )
                .step(step::let_("size", return_data(ReadType::U64)))
                .step(step::require(var("size").eq(u64(165)))),
        );
        assert!(opcodes(&legacy).contains(&wire::OP_CAPTURE_RETURN_DATA));
        verify(&legacy);

        fails(
            Template::new().step(step::let_("size", return_data(ReadType::U64))),
            "returnData requires a prior unconditional invoke",
        );
        fails(
            Template::new()
                .input("go", Type::Bool)
                .account("program", account::executable().unsafe_unpinned())
                .step(step::invoke("program").when(input("go")))
                .step(step::let_("size", return_data(ReadType::U64))),
            "returnData requires a prior unconditional invoke",
        );
    }

    #[test]
    fn enforces_account_data_bytes_strict_readonly_with_cpis() {
        // Without CPIs, readonly account_data_bytes compiles.
        let no_cpi = compile(
            Template::new()
                .account("mint", account::readonly().owner(TOKEN_PROGRAM_ID))
                .step(step::require(
                    account_data_bytes("mint", 44, 1).eq(bytes([6])),
                )),
        );
        verify(&no_cpi);

        // With CPIs, non-strict-readonly account_data_bytes fails verification/validation.
        fails(
            Template::new()
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account("payer", account::signer().writable())
                .account("dest", account::writable())
                .account("mint", account::readonly().owner(TOKEN_PROGRAM_ID))
                .step(step::let_("raw", account_data_bytes("mint", 44, 1)))
                .step(system_transfer("systemProgram", "payer", "dest", u64(1)))
                .step(step::require(var("raw").eq(bytes([6])))),
            "strictReadonly",
        );

        // With strict_readonly(), account_data_bytes + CPIs compiles and verifies!
        let strict = compile(
            Template::new()
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account("payer", account::signer().writable())
                .account("dest", account::writable())
                .account(
                    "mint",
                    account::strict_readonly().owner(TOKEN_PROGRAM_ID),
                )
                .step(step::let_("raw", account_data_bytes("mint", 44, 1)))
                .step(system_transfer("systemProgram", "payer", "dest", u64(1)))
                .step(step::require(var("raw").eq(bytes([6])))),
        );
        verify(&strict);
    }

    #[test]
    fn enforces_emit_and_set_return_data_rules() {
        let with_steps = |steps: Vec<Step>| {
            Template::new()
                .input("amount", Type::U64)
                .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
                .account("payer", account::signer().writable())
                .batch(Batch::new(2).account("recipient", account::writable()))
                .steps(steps)
        };
        // Reserved BEV prefix rejected.
        for bad in [&b"BEV1"[..], b"BEV2", b"BEV\0", b"BEVERAGE"] {
            fails(
                with_steps(vec![
                    step::for_each().step(step::require(bool(true))).into(),
                    step::emit([data::literal(bad), data::u64(input("amount"))]),
                ]),
                "reserved for Ballista's run event",
            );
        }
        // Too-short tag rejected.
        fails(
            with_steps(vec![
                step::for_each().step(step::require(bool(true))).into(),
                step::emit([data::literal(b"TAG"), data::u64(input("amount"))]),
            ]),
            "at least 4 bytes",
        );
        // setReturnData inside loop rejected.
        fails(
            with_steps(vec![step::for_each()
                .step(step::set_return_data([data::literal([1])]))
                .into()]),
            "setReturnData is not allowed inside a loop",
        );
        // Valid emit + setReturnData after loop verifies.
        let ok = compile(with_steps(vec![
            step::for_each()
                .step(step::emit([data::literal(TAG), data::u64(loop_index())]))
                .into(),
            step::set_return_data([data::u64(input("amount"))]),
        ]));
        verify(&ok);
    }
}

// ------------------------------------------------------------------------------ ed25519Signature

mod ed25519 {
    use super::*;

    fn quote() -> Ed25519Signature {
        ed25519_signature(
            "instructions",
            current_instruction_index("instructions") - u64(1),
            key("maker"),
            40,
        )
        .name("quote")
    }

    fn with_steps(steps: Vec<Step>) -> Template {
        Template::new()
            .account(
                "instructions",
                account::readonly().address(INSTRUCTIONS_SYSVAR_ID),
            )
            .account("maker", account::signer())
            .steps(steps)
    }

    #[test]
    fn compiles_and_verifies_ed25519_signature_steps() {
        let q = quote();
        let mut steps = q.steps();
        steps.push(step::require(q.field(0, ReadType::U64).gt(u64(0))).label("pricePositive"));
        let compiled = compile(with_steps(steps));
        verify(&compiled);
    }

    #[test]
    fn rejects_untrusted_signer_expressions_including_nested_select_and_variables() {
        for bad_signer in [
            input("maker"),
            row_input("maker"),
            var("attacker"),
            select(bool(true), key("maker"), input("maker")),
        ] {
            let sig = ed25519_signature("instructions", u64(0), bad_signer, 40);
            fails(
                with_steps(sig.steps())
                    .input("maker", Type::Pubkey)
                    .step(step::let_("attacker", key("maker"))),
                "builder cannot choose",
            );
        }
    }

    #[test]
    fn rejects_field_reads_past_message_length() {
        let q = quote();
        let mut steps = q.steps();
        steps.push(step::let_("x", q.field(33, ReadType::U64)));
        fails(with_steps(steps), "inside the 40-byte signed message");
    }
}

// -------------------------------------------------------------------- typed-bank register reuse

mod register_allocation {
    use super::*;

    #[test]
    fn linear_scan_reuses_dead_w64_registers_unconditionally() {
        let checks: Vec<Step> = (0..30)
            .map(|i| {
                step::require(lamports("left").lte(lamports("right"))).label(format!("check{i}"))
            })
            .collect();
        let compiled = compile(
            Template::new()
                .account("left", account::readonly())
                .account("right", account::readonly())
                .steps(checks),
        );
        // 30 independent comparisons reuse just 3 w64 slots!
        assert!(
            compiled.stats.banks.w64 <= 4,
            "expected <= 4 w64 regs, got {}",
            compiled.stats.banks.w64
        );
        verify(&compiled);
    }

    #[test]
    fn partitions_loop_carried_registers_below_carry_limit() {
        let compiled = compile(
            Template::new()
                .input("passes", Type::U64)
                .step(step::let_("total", u64(0)))
                .step(
                    step::repeat(input("passes"), 4)
                        .step(step::snapshot("before", var("total")))
                        .step(step::assign("total", var("total") + u64(1)))
                        .step(
                            step::require((snapshot("before") + u64(1)).eq(var("total")))
                                .label("grewByOne"),
                        )
                        .carry("total"),
                )
                .step(step::set_return_data([data::u64(var("total"))])),
        );
        let view = ProgramView::parse(&compiled.bytes).unwrap();
        assert!(view.header.carry_limit_w64() >= 1);
        assert!(view.header.regs_w64() > view.header.carry_limit_w64());
        verify(&compiled);
    }

    fn balanced_sum(mut terms: Vec<Expr>) -> Expr {
        while terms.len() > 1 {
            let mut next = Vec::with_capacity(terms.len().div_ceil(2));
            let mut iter = terms.into_iter();
            while let Some(a) = iter.next() {
                match iter.next() {
                    Some(b) => next.push(a + b),
                    None => next.push(a),
                }
            }
            terms = next;
        }
        terms.pop().unwrap()
    }

    #[test]
    fn rejects_exceeding_64_simultaneously_live_w64_or_32_w128_registers() {
        let mut w64_overflow = Template::new();
        for i in 0..65 {
            w64_overflow = w64_overflow.step(step::let_(format!("v{i}"), clock_slot()));
        }
        let sum64 = balanced_sum((0..65).map(|i| var(format!("v{i}"))).collect());
        fails(
            w64_overflow.step(step::require(sum64.gt(u64(0)))),
            "register",
        );

        let mut w128_overflow = Template::new();
        for i in 0..33 {
            w128_overflow = w128_overflow.step(step::let_(
                format!("w{i}"),
                clock_slot().cast(Type::U128),
            ));
        }
        let sum128 = balanced_sum((0..33).map(|i| var(format!("w{i}"))).collect());
        fails(
            w128_overflow.step(step::require(sum128.gt(u128(0)))),
            "register",
        );
    }
}
