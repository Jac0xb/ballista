//! Comprehensive `BVM2` + Lighthouse v2 feature coverage for `ballista-sdk`:
//! - Round-trip compilation through `ProgramView::parse` + `verify` (including TS fixture parity)
//! - `IF/ELSE`, `BREAK_IF`, `READ_BYTES`/`SLICE_BYTES`, `CAPTURE_RETURN_DATA`, `SIGNED_DELTA`,
//!   `REVALIDATE_ACCOUNT`, `SHA256`, `VERIFY_MERKLE`, `GUARD_SIGNER_GROUP`
//! - Compile-time module inlining (`TemplateModule`, `inline_module`, `step::inline`, protocol adapters)
//! - `CreateTemplate`/`BeginTemplate` (`immutable`), `CloseTemplate`, `RunChecked`, `RunInline`
//! - Lighthouse v2 Post-Condition Trailer builder & wire round-trip (all 7 assertion kinds)
//! - `CapabilityManifest`, `inspect_template`, `disassemble_template`
//! - `explain_run_error` (fixed/row inputs, `CpiAccountLimitExceeded`, post-conditions, `F9` nested height)

use ballista_sdk::ballista_common::instruction::*;
use ballista_sdk::ballista_common::template::{
    PostCondition, PostConditionTrailer, ProgramView, CAP_ALL_PROGRAMS_PINNED,
    CAP_ALL_READS_DISCRIMINATED, CAP_ALL_READS_PINNED, CAP_FORWARDS_UNSCANNED_GROUP,
    CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_NO_SELF_REENTRY, CAP_NO_UNSCANNED_GROUPS, CAP_ZERO_CPI,
};
use ballista_sdk::template::prelude::*;
use ballista_sdk::{
    close_template_instruction, create_template_instruction, disassemble_template,
    find_template_pda, inspect_template, inspect_template_with_options, run_checked_instruction,
    run_inline_instruction, run_inline_instruction_with_trailer, RunInputs, ID,
};
use solana_program::instruction::AccountMeta;

fn decode_hex(text: &str) -> Vec<u8> {
    let trimmed = text.trim();
    (0..trimmed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&trimmed[i..i + 2], 16).unwrap())
        .collect()
}

fn verify_bytes(bytes: &[u8], template_flags: u8) -> ballista_sdk::CapabilityManifest {
    let view = ProgramView::parse(bytes).expect("ProgramView::parse");
    view.verify(
        &ID.to_bytes(),
        template_flags,
        Some(&|slices| solana_sha256_hasher::hashv(slices).to_bytes()),
    )
    .expect("ProgramView::verify")
}

// --------------------------------------------------------------------------- 1. Control flow

#[test]
fn if_else_nested_and_outer_assign_round_trips_and_verifies() {
    let compiled = Template::new()
        .input("mode", Type::U8)
        .input("amount", Type::U64)
        .step(step::let_("out", u64(0)))
        .step(
            step::if_else(
                input("mode").eq(u64(0)),
                [step::assign("out", input("amount") + u64(10))],
                [step::if_else(
                    input("mode").eq(u64(1)),
                    [step::assign("out", input("amount") * u64(2))],
                    [step::assign("out", input("amount"))],
                )],
            )
            .label("branchOnMode"),
        )
        .step(step::require(var("out").gte(input("amount"))).label("monotonic"))
        .step(step::set_return_data([data::u64(var("out"))]))
        .compile()
        .unwrap();

    let manifest = verify_bytes(&compiled.bytes, 0);
    assert_eq!(manifest, compiled.manifest);
    assert_ne!(manifest.cap_flags() & CAP_ZERO_CPI, 0);
    assert_ne!(manifest.cap_flags() & CAP_NO_SELF_REENTRY, 0);
    let asm = disassemble_template(&compiled.bytes, Some(&manifest)).unwrap();
    assert!(asm.contains("IF "));
    assert!(asm.contains("ELSE "));
    assert!(asm.contains("ENDIF"));
}

#[test]
fn break_if_inside_foreach_and_repeat_round_trips_and_verifies() {
    let compiled = Template::new()
        .input("cap", Type::U64)
        .batch(Batch::new(8).min_iterations(1).account("acct", account::readonly()))
        .step(step::let_("sum", u64(0)))
        .step(
            step::for_each()
                .step(step::assign(
                    "sum",
                    var("sum") + lamports(account::iteration("acct")),
                ))
                .step(step::break_if(var("sum").gte(input("cap"))).label("hitCap"))
                .carry("sum"),
        )
        .step(
            step::repeat(u64(3), 4)
                .step(step::assign("sum", var("sum") + loop_index()))
                .step(step::break_if(loop_index().eq(u64(2))))
                .carry("sum"),
        )
        .step(step::set_return_data([data::u64(var("sum"))]))
        .compile()
        .unwrap();

    let manifest = verify_bytes(&compiled.bytes, 0);
    let asm = disassemble_template(&compiled.bytes, Some(&manifest)).unwrap();
    assert!(asm.contains("FOREACH"));
    assert!(asm.contains("REPEAT"));
    assert!(asm.contains("BREAK_IF"));
}

// --------------------------------------------------------------------------- 2. Bytes & Crypto

#[test]
fn read_bytes_and_slice_bytes_static_and_dynamic_verify() {
    let compiled = Template::new()
        .input("blob", Type::Bytes(256))
        .input("off", Type::U16)
        .input("len", Type::U16)
        .step(step::let_("n", bytes_length(input("blob"))))
        .step(step::require(var("n").gte(u64(24))))
        .step(step::let_("staticU64", read_bytes(input("blob"), 0u32, ReadType::U64)))
        .step(step::let_("dynI32", read_bytes(input("blob"), input("off"), ReadType::I32)))
        .step(step::let_("staticSlice", slice_bytes(input("blob"), 0u32, 8u32)))
        .step(step::let_("dynSlice", slice_bytes(input("blob"), input("off"), input("len"))))
        .step(step::require(bytes_length(var("staticSlice")).eq(u64(8))))
        .step(step::require(var("staticU64").gte(u64(0))))
        .step(step::require(neg(var("dynI32")).eq(i64(0) - var("dynI32"))))
        .step(step::require(abs(var("dynI32")).gte(u64(0))))
        .step(step::set_return_data([data::bytes(var("dynSlice"))]))
        .compile()
        .unwrap();

    let manifest = verify_bytes(&compiled.bytes, 0);
    let asm = disassemble_template(&compiled.bytes, Some(&manifest)).unwrap();
    assert!(asm.contains("READ_BYTES"));
    assert!(asm.contains("SLICE_BYTES"));
}

#[test]
fn verify_merkle_tree_builder_and_merkle_allowlist_helper() {
    let members = [
        Pubkey::new_from_array([1; 32]),
        Pubkey::new_from_array([2; 32]),
        Pubkey::new_from_array([3; 32]),
        Pubkey::new_from_array([4; 32]),
    ];
    let leaves: Vec<[u8; 32]> = members
        .iter()
        .map(|k| hash_merkle_leaf(k.as_ref()))
        .collect();
    let tree = build_merkle_tree(&leaves, MerkleMode::Sorted).unwrap();
    assert_eq!(tree.leaf_count(), 4);
    let proof_0 = tree.proof_for(0);
    assert_eq!(proof_0.len(), 64); // 2 levels * 32B

    let pos_tree = build_merkle_tree(&leaves, MerkleMode::Positional).unwrap();
    let pos_proof_0 = pos_tree.proof_for(0);
    assert_eq!(pos_proof_0.len(), 66); // 2 levels * 33B

    // Sorted-pair merkle_allowlist + positional verify_merkle both compile & verify.
    let compiled = Template::new()
        .input("sortedProof", Type::Bytes(256))
        .input("posProof", Type::Bytes(264))
        .account("caller", account::signer())
        .step(
            merkle_allowlist(account_key("caller"), tree.root(), input("sortedProof"))
                .label("sortedMember"),
        )
        .step(step::let_(
            "leaf",
            sha256([
                data::literal(MERKLE_LEAF_DOMAIN),
                data::pubkey(account_key("caller")),
            ]),
        ))
        .step(
            step::require(verify_merkle_positional(
                var("leaf"),
                pubkey(pos_tree.root()),
                input("posProof"),
            ))
            .label("posMember"),
        )
        .compile()
        .unwrap();

    verify_bytes(&compiled.bytes, 0);

    // Non-constant root in merkle_allowlist must be rejected!
    let err = Template::new()
        .input("root", Type::Pubkey)
        .input("proof", Type::Bytes(256))
        .account("caller", account::signer())
        .step(merkle_allowlist(
            account_key("caller"),
            input("root"),
            input("proof"),
        ))
        .compile()
        .unwrap_err();
    assert!(err.message().contains("template constant"), "got: {err}");
}

// --------------------------------------------------------------------------- 3. Guard & SignedDelta

#[test]
fn guard_signer_group_sets_capability_manifest_safety_bit() {
    let base = |with_guard: bool| {
        let mut t = Template::new()
            .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
            .account("payer", account::signer().writable())
            .account("dest", account::writable())
            .account_group("route");
        if with_guard {
            t = t.step(
                step::guard_signer_group("route", "payer")
                    .allow("dest")
                    .require_sorted_unique()
                    .label("guardRoute"),
            );
        }
        t.step(
            step::invoke("systemProgram")
                .writable_signer("payer")
                .writable("dest")
                .account_group("route")
                .data(data::literal([2, 0, 0, 0]))
                .data(data::u64(u64(1))),
        )
        .compile()
        .unwrap()
    };

    let guarded = base(true);
    let unguarded = base(false);

    let g_manifest = verify_bytes(&guarded.bytes, 0);
    let u_manifest = verify_bytes(&unguarded.bytes, 0);

    assert_ne!(g_manifest.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_eq!(g_manifest.cap_flags() & CAP_FORWARDS_UNSCANNED_GROUP, 0);

    assert_eq!(u_manifest.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_ne!(u_manifest.cap_flags() & CAP_FORWARDS_UNSCANNED_GROUP, 0);
}

#[test]
fn signed_delta_revalidate_clock_epoch_and_dynamic_writable_verify() {
    let compiled = Template::new()
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("payer", account::signer().writable())
        .account(
            "target",
            account::dynamic_writable()
                .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                .discriminator(anchor_account_discriminator("Vault"))
                .min_data_length(165),
        )
        .step(step::require(clock_epoch().gte(u64(0))))
        .step(step::let_("before", lamports("payer")))
        .step(step::if_(
            is_writable("target"),
            [
                step::invoke("systemProgram")
                    .writable_signer("payer")
                    .dynamic_writable("target")
                    .data(data::literal([2, 0, 0, 0]))
                    .data(data::u64(u64(10)))
                    .into(),
                step::revalidate_account("target"),
            ],
        ))
        .step(step::let_(
            "delta64",
            signed_delta_i64(lamports("payer"), var("before")),
        ))
        .step(step::let_(
            "delta128",
            signed_delta_i128(lamports("payer").cast(Type::U128), var("before").cast(Type::U128)),
        ))
        .step(step::require(var("delta64").lte(i64(0))))
        .step(step::require(var("delta128").lte(i128(0))))
        .compile()
        .unwrap();

    verify_bytes(&compiled.bytes, 0);
    // Test dynamic_writable override in Run builder.
    let template = Pubkey::new_unique();
    let ix_ro = compiled
        .run(template)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("payer", Pubkey::new_unique())
        .account("target", Pubkey::new_unique())
        .instruction()
        .unwrap();
    assert!(!ix_ro.accounts[3].is_writable);

    let ix_rw = compiled
        .run(template)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("payer", Pubkey::new_unique())
        .account_writable("target", Pubkey::new_unique(), true)
        .instruction()
        .unwrap();
    assert!(ix_rw.accounts[3].is_writable);
}

// --------------------------------------------------------------------------- 4. Module inlining

#[test]
fn compile_time_module_inlining_and_builtin_protocol_adapters() {
    // 1. Standalone TemplateModule + inline_module + Template::inline_module + step::inline
    let fee_guard = TemplateModule::new()
        .input("maxFee", Type::U16)
        .account(
            "vault",
            account::readonly()
                .owner(TOKEN_PROGRAM_ID)
                .min_data_length(165),
        )
        .step(step::let_("bal", account_data("vault", 64, ReadType::U64)))
        .step(step::require(var("bal").gt(u64(0))).label("nonZeroVault"))
        .step(step::require(input("maxFee").lte(u64(100))).label("feeOk"))
        .export("bal");

    let frag = inline_module(
        &fee_guard,
        &InlineModuleOptions::new()
            .prefix("leg1")
            .bind_account("vault", "sourceAta")
            .bind_input("maxFee", "feeCap"),
    );
    assert_eq!(
        frag.exported_vars.get("bal").map(String::as_str),
        Some("leg1_bal")
    );
    assert_eq!(frag.steps.len(), 3);

    // Inline via Template::inline_module (zero extra CPIs!)
    let compiled = Template::new()
        .input("feeCap", Type::U16)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("payer", account::signer().writable())
        .account("dest", account::writable())
        .account(
            "sourceAta",
            account::readonly()
                .owner(TOKEN_PROGRAM_ID)
                .min_data_length(165),
        )
        .inline_module(
            fee_guard,
            InlineModuleOptions::new()
                .prefix("m1")
                .bind_account("vault", "sourceAta")
                .bind_input("maxFee", "feeCap"),
        )
        .step(system_transfer(
            "systemProgram",
            "payer",
            "dest",
            var("m1_bal"),
        ))
        .compile()
        .unwrap();

    let manifest = verify_bytes(&compiled.bytes, 0);
    // Only 1 CPI (system_transfer) — module inlining adds 0 CPI frames!
    assert_eq!(manifest.max_expanded_cpis, 1);

    // 2. Built-in protocol adapters (Pyth + Orca + Jupiter) compile cleanly when inlined.
    let pyth = pyth_price_adapter(None, None, true);
    let orca = orca_position_adapter();
    let jup = jupiter_route_adapter(0, 531);

    let pyth_compiled = Template::new()
        .input("feedId", Type::Pubkey)
        .input("maxAge", Type::I64)
        .account(
            "pyth",
            account::readonly()
                .owner(pubkey!("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ"))
                .discriminator(anchor_account_discriminator("PriceUpdateV2"))
                .min_data_length(134),
        )
        .step(step::inline(
            pyth,
            InlineModuleOptions::new()
                .prefix("oracle")
                .bind_account("priceUpdate", "pyth")
                .bind_input("feedId", "feedId")
                .bind_input("maximumAge", "maxAge"),
        ))
        .step(step::require(var("oracle_price").gt(i64(0))))
        .compile()
        .unwrap();
    verify_bytes(&pyth_compiled.bytes, 0);

    let orca_compiled = Template::new()
        .account(
            "pos",
            account::writable()
                .owner(pubkey!("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc"))
                .discriminator(anchor_account_discriminator("Position"))
                .min_data_length(216),
        )
        .inline_module(
            orca,
            InlineModuleOptions::new()
                .prefix("lp")
                .bind_account("position", "pos"),
        )
        .step(step::require(var("lp_hasLiquidity")))
        .compile()
        .unwrap();
    verify_bytes(&orca_compiled.bytes, 0);

    let jup_compiled = Template::new()
        .input("route", Type::Bytes(531))
        .inline_module(
            jup,
            InlineModuleOptions::new()
                .prefix("jup")
                .bind_input("routeArgs", "route"),
        )
        .step(step::require(var("jup_inAmount").gt(u64(0))))
        .compile()
        .unwrap();
    verify_bytes(&jup_compiled.bytes, 0);
}

// --------------------------------------------------------------------------- 5. Instructions & Trailers

#[test]
fn close_template_run_checked_run_inline_and_lighthouse_trailer_round_trip() {
    let creator = Pubkey::new_unique();
    let (template_pda, _) = find_template_pda(&creator, 9);

    let compiled = Template::new()
        .input("amount", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("payer", account::signer().writable())
        .account("dest", account::writable())
        .account("srcAta", account::writable().owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]))
        .account("dstAta", account::writable().owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]))
        .step(system_transfer(
            "systemProgram",
            "payer",
            "dest",
            input("amount"),
        ))
        .compile()
        .unwrap();

    // CreateTemplate with immutable = true
    let create_imm = create_template_instruction(creator, 9, true, &compiled.bytes);
    assert_eq!(create_imm.data[0], IX_CREATE_TEMPLATE);
    assert_eq!(create_imm.data[3], 1); // TEMPLATE_FLAG_IMMUTABLE

    // CloseTemplate (rent reclaimed to creator)
    let close_ix = close_template_instruction(creator, template_pda);
    assert_eq!(close_ix.data, [IX_CLOSE_TEMPLATE]);
    assert_eq!(close_ix.accounts.len(), 2);
    assert!(close_ix.accounts[0].is_signer);
    assert!(close_ix.accounts[0].is_writable);
    assert!(close_ix.accounts[1].is_writable);

    // Build a Lighthouse v2 trailer covering ALL 7 assertion kinds!
    let expected_owner = Pubkey::new_unique();
    let trailer = PostConditionBuilder::new()
        .sol_min_delta("dest", 1_000)
        .sol_max_debit("payer", 5_000)
        .token_min_delta("dstAta", 100)
        .token_max_debit("srcAta", 500)
        .token_authority_unchanged("srcAta")
        .account_owner_is("dstAta", expected_owner)
        .account_data_eq("dest", 8, vec![0xDE, 0xAD, 0xBE, 0xEF]);

    let payer = Pubkey::new_unique();
    let dest = Pubkey::new_unique();
    let src_ata = Pubkey::new_unique();
    let dst_ata = Pubkey::new_unique();

    // 1. Run with Lighthouse trailer
    let run_ix = compiled
        .run(template_pda)
        .input("amount", 1_000u64)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("payer", payer)
        .account("dest", dest)
        .account("srcAta", src_ata)
        .account("dstAta", dst_ata)
        .trailer(trailer.clone())
        .instruction()
        .unwrap();
    assert_eq!(run_ix.data[0], IX_RUN);
    assert_eq!(run_ix.data[1], RUN_FLAG_HAS_TRAILER);
    // Input data is 8 bytes (`u64`) starting at byte 2; trailer follows at byte 10.
    let parsed_trailer = PostConditionTrailer::parse_for_accounts(&run_ix.data[10..], 5).unwrap();
    let decoded: Vec<PostCondition<'_>> = parsed_trailer.iter().collect();
    assert_eq!(
        decoded,
        [
            PostCondition::SolMinDelta {
                account_index: 2,
                min_delta: 1_000,
            },
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 5_000,
            },
            PostCondition::TokenMinDelta {
                account_index: 4,
                min_delta: 100,
            },
            PostCondition::TokenMaxDebit {
                account_index: 3,
                max_debit: 500,
            },
            PostCondition::TokenAuthorityUnchanged { account_index: 3 },
            PostCondition::AccountOwnerIs {
                account_index: 4,
                expected_owner: &expected_owner.to_bytes(),
            },
            PostCondition::AccountDataEq {
                account_index: 2,
                offset: 8,
                expected: &[0xDE, 0xAD, 0xBE, 0xEF],
            },
        ]
    );

    // 2. RunChecked with required_cap_flags + trailer
    let req_caps = CAP_ALL_PROGRAMS_PINNED | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK;
    let checked_ix = compiled
        .run(template_pda)
        .input("amount", 1_000u64)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("payer", payer)
        .account("dest", dest)
        .account("srcAta", src_ata)
        .account("dstAta", dst_ata)
        .trailer(trailer.clone())
        .checked_instruction(req_caps)
        .unwrap();
    assert_eq!(checked_ix.data[0], IX_RUN_CHECKED);
    assert_eq!(checked_ix.data[1], RUN_FLAG_HAS_TRAILER);
    assert_eq!(&checked_ix.data[2..34], &compiled.hash);
    assert_eq!(
        u32::from_le_bytes(checked_ix.data[34..38].try_into().unwrap()),
        req_caps
    );
    let raw_checked = run_checked_instruction(
        template_pda,
        checked_ix.accounts[1..].to_vec(),
        compiled.hash,
        req_caps,
        &RunInputs::new().u64(1_000).finish(),
    );
    assert_eq!(raw_checked.data[0], IX_RUN_CHECKED);
    assert_eq!(raw_checked.data[1], 0);

    // 3. RunInline (no template account!) with trailer
    let inline_ix = compiled
        .run_inline()
        .input("amount", 1_000u64)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("payer", payer)
        .account("dest", dest)
        .account("srcAta", src_ata)
        .account("dstAta", dst_ata)
        .trailer(trailer)
        .inline_instruction()
        .unwrap();
    assert_eq!(inline_ix.data[0], IX_RUN_INLINE);
    assert_eq!(inline_ix.data[1], RUN_FLAG_HAS_TRAILER);
    assert_eq!(inline_ix.accounts.len(), 5); // NO template PDA account!
    let payload_len = u16::from_le_bytes([inline_ix.data[2], inline_ix.data[3]]) as usize;
    assert_eq!(payload_len, compiled.bytes.len());
    assert_eq!(&inline_ix.data[4..4 + payload_len], compiled.bytes.as_slice());

    let raw_inline = run_inline_instruction(
        inline_ix.accounts.clone(),
        &compiled.bytes,
        &RunInputs::new().u64(1_000).finish(),
    );
    assert_eq!(raw_inline.data[0], IX_RUN_INLINE);
    assert_eq!(raw_inline.data[1], 0);
    let raw_inline_t = run_inline_instruction_with_trailer(
        inline_ix.accounts.clone(),
        &compiled.bytes,
        &RunInputs::new().u64(1_000).finish(),
        &run_ix.data[10..],
    );
    assert_eq!(raw_inline_t.data, inline_ix.data);
}

// --------------------------------------------------------------------------- 6. Inspection & Manifest

#[test]
fn inspect_template_and_capability_manifest_flags() {
    let compiled = Template::new()
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account(
            "vault",
            account::readonly()
                .owner(TOKEN_PROGRAM_ID)
                .discriminator(anchor_account_discriminator("Vault"))
                .min_data_length(72),
        )
        .step(step::require(
            account_data("vault", 64, ReadType::U64).gt(u64(0)),
        ))
        .compile()
        .unwrap();

    let insp = inspect_template(&compiled.bytes).unwrap();
    assert_eq!(insp.manifest, compiled.manifest);
    assert_ne!(insp.manifest.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
    assert_ne!(insp.manifest.cap_flags() & CAP_ALL_READS_PINNED, 0);
    assert_ne!(insp.manifest.cap_flags() & CAP_ALL_READS_DISCRIMINATED, 0);
    assert_ne!(insp.manifest.cap_flags() & CAP_ZERO_CPI, 0);
    assert_eq!(insp.manifest.cap_flags() & CAP_IMMUTABLE, 0);
    let asm = disassemble_template(&compiled.bytes, Some(&insp.manifest)).unwrap();
    assert!(asm.contains("; BVM2 v2"));

    // With immutable flag set, CAP_IMMUTABLE is set in the verified manifest!
    let imm_insp = inspect_template_with_options(&compiled.bytes, &ID, true).unwrap();
    assert_ne!(imm_insp.manifest.cap_flags() & CAP_IMMUTABLE, 0);
}

// --------------------------------------------------------------------------- 7. explain_run_error + F9

#[test]
fn explain_run_error_covers_inputs_cpi_limit_post_conditions_and_nested_height_f9() {
    let compiled = Template::new()
        .input("budget", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("payer", account::signer().writable())
        .batch(
            Batch::new(4)
                .min_iterations(1)
                .account("recipient", account::writable())
                .input("share", Type::U32),
        )
        .step(
            step::for_each().step(
                system_transfer(
                    "systemProgram",
                    "payer",
                    account::iteration("recipient"),
                    row_input("share"),
                )
                .label("payRow"),
            ),
        )
        .compile()
        .unwrap();

    // Fixed input 0 (`budget`)
    assert_eq!(
        compiled.explain_error(6010).as_deref(),
        Some("InvalidRunInputs: input budget could not be decoded")
    );
    // Row input 0 (`share`) -> index 1
    assert_eq!(
        compiled.explain_error((1 << 16) | 6010).as_deref(),
        Some("InvalidRunInputs: row input share in row 0 could not be decoded")
    );
    // Framing error 0xFFFF
    assert_eq!(
        compiled.explain_error((0xffff << 16) | 6010).as_deref(),
        Some("InvalidRunInputs: malformed group prefix, trailing input bytes, or input overflow")
    );
    // CpiAccountLimitExceeded (6024)
    assert_eq!(
        compiled.explain_error((65 << 16) | 6024).as_deref(),
        Some("CpiAccountLimitExceeded: CPI attempted to pass 65 accounts (maximum is 64)")
    );
    // PostConditionFailed (6032) & InvalidPostCondition (6031)
    assert_eq!(
        compiled.explain_error((2 << 16) | 6032).as_deref(),
        Some("PostConditionFailed: post-condition #2 failed")
    );
    assert_eq!(
        compiled.explain_error((0 << 16) | 6031).as_deref(),
        Some("InvalidPostCondition: post-condition #0 is invalid")
    );
    // Nested-run height F9 check: inner Ballista at height [2] failed, outer template expects height 1!
    let nested_logs = vec![
        format!("Program {ID} invoke [1]"),
        format!("Program {ID} invoke [2]"),
        format!("Program {ID} failed: custom program error: 0x1782"),
    ];
    let outer_expl = explain_run_error(
        6018,
        &compiled,
        ExplainRunErrorOptions {
            logs: Some(&nested_logs),
            expected_height: 1,
            program_id: ID,
        },
    )
    .unwrap();
    assert_eq!(
        outer_expl.nested_height,
        Some(2),
        "F9: error raised by nested inner Ballista at height 2 must flag nested_height=2 and omit outer step"
    );
    assert!(outer_expl.step.is_none());
    assert!(outer_expl.message.contains("nested Ballista invocation at height 2"));

    let inner_expl = explain_run_error(
        6018,
        &compiled,
        ExplainRunErrorOptions {
            logs: Some(&nested_logs),
            expected_height: 2,
            program_id: ID,
        },
    )
    .unwrap();
    assert_eq!(inner_expl.nested_height, None);

    let _meta = AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false);
}

// --------------------------------------------------------------------------- 8. TS hex fixture parity

#[test]
fn new_bvm2_ts_fixtures_parse_verify_and_disassemble() {
    let fixtures: [(&str, &str); 7] = [
        ("system-transfer", include_str!("../../../fixtures/system-transfer.hex")),
        ("guard-signer-group", include_str!("../../../fixtures/guard-signer-group.hex")),
        ("if-else-branch", include_str!("../../../fixtures/if-else-branch.hex")),
        ("merkle-allowlist", include_str!("../../../fixtures/merkle-allowlist.hex")),
        ("capture-return-data", include_str!("../../../fixtures/capture-return-data.hex")),
        ("signed-delta", include_str!("../../../fixtures/signed-delta.hex")),
        ("revalidate-account", include_str!("../../../fixtures/revalidate-account.hex")),
    ];
    for (name, hex_text) in fixtures {
        let bytes = decode_hex(hex_text);
        let insp = inspect_template(&bytes)
            .unwrap_or_else(|err| panic!("{name}: inspect_template failed: {err}"));
        let asm = disassemble_template(&bytes, Some(&insp.manifest)).unwrap();
        assert!(
            asm.contains("; BVM2 v2"),
            "{name}: missing BVM2 header in disassembly"
        );
    }
}
