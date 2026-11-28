//! Smoke tests against Ballista `BVM2` + Lighthouse v2 built from source: template upload & 128B
//! header v3 + `CapabilityManifest`, `CloseTemplate` & `TEMPLATE_FLAG_IMMUTABLE`, `Run`,
//! `RunChecked`, `RunInline`, caller-attached `PostConditionTrailer`, 48-byte `BEV2` run events,
//! and template-attributed 2-slice `OP_EMIT` logs.

use {
    ballista_protocol_tests::{
        decode_hex,
        snapshot::add_ballista,
        template::{close, upload, upload_immutable},
        tx::{self, BallistaOutput, RunOrigin},
        wallet::{fund, keypair, SOL},
    },
    ballista_sdk::{
        ballista_common::template::{
            TemplateAccount, INLINE_EMIT_ORIGIN, TEMPLATE_ACCOUNT_VERSION,
        },
        find_template_pda, run_checked_instruction, run_inline_instruction,
        run_inline_instruction_with_trailer, run_instruction, run_instruction_with_trailer,
        template_hash, PostConditionBuilder, RunInputs, CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE,
        CAP_ZERO_CPI, SYSTEM_PROGRAM_ID,
    },
    litesvm::LiteSVM,
    solana_address::Address,
    solana_instruction::AccountMeta,
    solana_signer::Signer,
};

/// `system-transfer`: accounts `[systemProgram, source, destination]`, input `amount: u64`.
const SYSTEM_TRANSFER_HEX: &str = include_str!("../../../fixtures/system-transfer.hex");
/// `event-flag`: same as `system-transfer` with `PROGRAM_FLAG_EMIT_EVENT` (`BEV2`).
const EVENT_FLAG_HEX: &str = include_str!("../../../fixtures/event-flag.hex");
/// `output`: accounts `[systemProgram, payer]` + row `[recipient]`, inputs `[amount: u64, memo:
/// bytes(16)]`; emits `PAID` per row and `MEMO` after the loop, and sets return data.
const OUTPUT_HEX: &str = include_str!("../../../fixtures/output.hex");

const TEMPLATE_ID: u16 = 1;
const AMOUNT: u64 = 1_000_000;

fn transfer_accounts(source: Address, destination: Address) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        AccountMeta::new(source, true),
        AccountMeta::new(destination, false),
    ]
}

#[test]
fn uploads_and_runs_the_system_transfer_template() {
    let mut svm = LiteSVM::new();
    add_ballista(&mut svm);

    let creator = keypair(b"ballista-protocol-tests-creator1");
    let source = keypair(b"ballista-protocol-tests-sender-1");
    let destination = keypair(b"ballista-protocol-tests-receiver").pubkey();
    for key in [creator.pubkey(), source.pubkey(), destination] {
        fund(&mut svm, &key, 10 * SOL);
    }

    let payload = decode_hex(SYSTEM_TRANSFER_HEX);
    let template = upload(&mut svm, &creator, TEMPLATE_ID, &payload);
    assert_eq!(
        template,
        find_template_pda(&creator.pubkey(), TEMPLATE_ID).0
    );
    let stored = svm
        .get_account(&template)
        .expect("the template account exists");
    assert_eq!(stored.owner, ballista_sdk::ID);
    let parsed = TemplateAccount::parse(&stored.data).expect("v3 template header parses");
    assert_eq!(parsed.header().version(), TEMPLATE_ACCOUNT_VERSION);
    assert_eq!(parsed.header().as_bytes().len(), 128);
    assert!(!parsed.header().is_immutable());
    assert_eq!(parsed.header().payload_hash(), &template_hash(&payload));
    assert_ne!(
        parsed.header().manifest().cap_flags() & CAP_ALL_PROGRAMS_PINNED,
        0
    );

    let run = run_instruction(
        template,
        transfer_accounts(source.pubkey(), destination),
        &RunInputs::new().u64(AMOUNT).finish(),
    );
    let outcome = tx::send(&mut svm, &source, &[], &[run], &[]).unwrap();
    assert!(!outcome.logs_truncated());

    assert_eq!(svm.get_balance(&destination), Some(10 * SOL + AMOUNT));
    assert_eq!(
        svm.get_balance(&source.pubkey()),
        Some(10 * SOL - AMOUNT - outcome.fee)
    );
}

#[test]
fn close_template_reclaims_rent_and_immutable_refuses_close() {
    let mut svm = LiteSVM::new();
    add_ballista(&mut svm);
    let creator = keypair(b"ballista-protocol-tests-creator1");
    fund(&mut svm, &creator.pubkey(), 10 * SOL);
    let payload = decode_hex(SYSTEM_TRANSFER_HEX);

    let closable = upload(&mut svm, &creator, 10, &payload);
    let rent = svm.get_account(&closable).unwrap().lamports;
    let before_close = svm.get_balance(&creator.pubkey()).unwrap();
    let outcome = close(&mut svm, &creator, closable).unwrap();
    assert!(svm.get_account(&closable).is_none_or(|a| a.lamports == 0));
    assert_eq!(
        svm.get_balance(&creator.pubkey()),
        Some(before_close + rent - outcome.fee)
    );

    let immutable = upload_immutable(&mut svm, &creator, 11, &payload);
    let stored = svm.get_account(&immutable).unwrap();
    let parsed = TemplateAccount::parse(&stored.data).unwrap();
    assert!(parsed.header().is_immutable());
    assert_ne!(parsed.header().manifest().cap_flags() & CAP_IMMUTABLE, 0);
    let failure = close(&mut svm, &creator, immutable).unwrap_err();
    assert_eq!(tx::ballista_error(&failure), Some(("TemplateImmutable", 0)));
}

#[test]
fn run_checked_run_inline_and_post_condition_trailer_enforce_invariants() {
    let mut svm = LiteSVM::new();
    add_ballista(&mut svm);
    let creator = keypair(b"ballista-protocol-tests-creator1");
    let source = keypair(b"ballista-protocol-tests-sender-1");
    let destination = keypair(b"ballista-protocol-tests-receiver").pubkey();
    for key in [creator.pubkey(), source.pubkey(), destination] {
        fund(&mut svm, &key, 10 * SOL);
    }

    let payload = decode_hex(SYSTEM_TRANSFER_HEX);
    let hash = template_hash(&payload);
    let template = upload_immutable(&mut svm, &creator, 20, &payload);
    let accounts = transfer_accounts(source.pubkey(), destination);
    let inputs = RunInputs::new().u64(AMOUNT).finish();

    // RunChecked: matching hash & capabilities land.
    let ok = run_checked_instruction(
        template,
        accounts.clone(),
        hash,
        CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE,
        &inputs,
    );
    tx::send(&mut svm, &source, &[], &[ok], &[]).unwrap();
    assert_eq!(svm.get_balance(&destination), Some(10 * SOL + AMOUNT));

    // RunChecked: wrong hash fails with HashMismatch; unsatisfied capability fails with
    // CapabilityMismatch.
    let bad_hash = run_checked_instruction(template, accounts.clone(), [0xab; 32], 0, &inputs);
    let failure = tx::send(&mut svm, &source, &[], &[bad_hash], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&failure), Some(("HashMismatch", 0)));

    let bad_cap = run_checked_instruction(template, accounts.clone(), hash, CAP_ZERO_CPI, &inputs);
    let failure = tx::send(&mut svm, &source, &[], &[bad_cap], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&failure), Some(("CapabilityMismatch", 0)));

    // Post-condition trailer rolls back when violated and lands when satisfied.
    let bad_trailer = PostConditionBuilder::new()
        .sol_max_debit(1u8, AMOUNT - 1)
        .encode(Some(accounts.len()))
        .unwrap();
    let ix = run_instruction_with_trailer(template, accounts.clone(), &inputs, &bad_trailer);
    let failure = tx::send(&mut svm, &source, &[], &[ix], &[]).unwrap_err();
    assert_eq!(tx::ballista_error(&failure), Some(("PostConditionFailed", 0)));
    assert_eq!(svm.get_balance(&destination), Some(10 * SOL + AMOUNT));

    let good_trailer = PostConditionBuilder::new()
        .sol_max_debit(1u8, AMOUNT)
        .sol_min_delta(2u8, AMOUNT as i64)
        .encode(Some(accounts.len()))
        .unwrap();
    let inline =
        run_inline_instruction_with_trailer(accounts, &payload, &inputs, &good_trailer);
    tx::send(&mut svm, &source, &[], &[inline], &[]).unwrap();
    assert_eq!(svm.get_balance(&destination), Some(10 * SOL + 2 * AMOUNT));
}

/// Verifies `BVM2`'s 48-byte `BEV2` run event and 2-slice `OP_EMIT` (`[template_address, payload]`
/// for stored runs and `["INLINE", payload]` for `RunInline`) under mainnet's 10 KiB log cap.
#[test]
fn bev2_run_event_and_two_slice_emit_carry_origin_for_stored_and_inline_runs() {
    let mut svm = LiteSVM::new();
    add_ballista(&mut svm);
    let creator = keypair(b"ballista-protocol-tests-creator1");
    let source = keypair(b"ballista-protocol-tests-sender-1");
    let destination = keypair(b"ballista-protocol-tests-receiver").pubkey();
    for key in [creator.pubkey(), source.pubkey(), destination] {
        fund(&mut svm, &key, 10 * SOL);
    }

    // 1. 48-byte BEV2 run event: stored vs inline.
    let event_payload = decode_hex(EVENT_FLAG_HEX);
    let event_template = upload(&mut svm, &creator, 30, &event_payload);
    let accounts = transfer_accounts(source.pubkey(), destination);
    let inputs = RunInputs::new().u64(1_000).finish();

    let stored_out = tx::send(
        &mut svm,
        &source,
        &[],
        &[run_instruction(event_template, accounts.clone(), &inputs)],
        &[],
    )
    .unwrap();
    assert!(!stored_out.logs_truncated());
    let events = stored_out.run_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, 1);
    assert_eq!(events[0].1.version, 2);
    assert_eq!(events[0].1.origin, RunOrigin::Stored);
    assert_eq!(events[0].1.template_address, Some(event_template));
    assert_eq!(events[0].1.expanded, 1);
    assert_eq!(events[0].1.executed, 1);

    let inline_out = tx::send(
        &mut svm,
        &source,
        &[],
        &[run_inline_instruction(accounts, &event_payload, &inputs)],
        &[],
    )
    .unwrap();
    assert!(!inline_out.logs_truncated());
    let events = inline_out.run_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1.version, 2);
    assert_eq!(events[0].1.origin, RunOrigin::Inline);
    assert_eq!(events[0].1.template_address, None);
    assert_eq!(events[0].1.origin_id, [0u8; 32]);
    assert_eq!(events[0].1.expanded, 1);
    assert_eq!(events[0].1.executed, 1);

    // 2. 2-slice OP_EMIT: stored carries template_address, inline carries b"INLINE".
    let output_payload = decode_hex(OUTPUT_HEX);
    let output_template = upload(&mut svm, &creator, 31, &output_payload);
    let out_accounts = vec![
        AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        AccountMeta::new(source.pubkey(), true),
        AccountMeta::new(destination, false),
    ];
    let out_inputs = RunInputs::new().u64(500).bytes(b"bvm2-smoke").finish();

    let stored_emit_out = tx::send(
        &mut svm,
        &source,
        &[],
        &[run_instruction(
            output_template,
            out_accounts.clone(),
            &out_inputs,
        )],
        &[],
    )
    .unwrap();
    assert!(!stored_emit_out.logs_truncated());
    let lines = tx::program_data(&stored_emit_out.logs);
    let emits: Vec<_> = lines
        .iter()
        .filter_map(|line| match line.ballista_output(&ballista_sdk::ID)? {
            BallistaOutput::Emit(emit) => Some((line, emit)),
            BallistaOutput::RunEvent(_) => None,
        })
        .collect();
    assert_eq!(emits.len(), 2);
    assert_eq!(emits[0].1.origin, RunOrigin::Stored);
    assert_eq!(emits[0].1.template_address, Some(output_template));
    assert!(emits[0].1.data.starts_with(b"PAID"));
    assert_eq!(emits[1].1.origin, RunOrigin::Stored);
    assert_eq!(emits[1].1.template_address, Some(output_template));
    assert_eq!(emits[1].1.data, b"MEMObvm2-smoke");

    let inline_emit_out = tx::send(
        &mut svm,
        &source,
        &[],
        &[run_inline_instruction(
            out_accounts,
            &output_payload,
            &out_inputs,
        )],
        &[],
    )
    .unwrap();
    assert!(!inline_emit_out.logs_truncated());
    let lines = tx::program_data(&inline_emit_out.logs);
    let emits: Vec<_> = lines
        .iter()
        .filter_map(|line| match line.ballista_output(&ballista_sdk::ID)? {
            BallistaOutput::Emit(emit) => Some((line, emit)),
            BallistaOutput::RunEvent(_) => None,
        })
        .collect();
    assert_eq!(emits.len(), 2);
    assert_eq!(emits[0].0.fields[0].as_slice(), &INLINE_EMIT_ORIGIN);
    assert_eq!(emits[0].1.origin, RunOrigin::Inline);
    assert_eq!(emits[0].1.template_address, None);
    assert!(emits[0].1.data.starts_with(b"PAID"));
    assert_eq!(emits[1].0.fields[0].as_slice(), &INLINE_EMIT_ORIGIN);
    assert_eq!(emits[1].1.origin, RunOrigin::Inline);
    assert_eq!(emits[1].1.template_address, None);
    assert_eq!(emits[1].1.data, b"MEMObvm2-smoke");
}
