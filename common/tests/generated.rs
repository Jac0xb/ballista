//! Generated `BVM2` programs verify by construction. Run with `--features proptest`.

use ballista_common::kernel::{instruction_word_len, is_vault_eligible};
use ballista_common::template::{
    disassemble,
    generate::{any_program, any_vault_policy_program},
    ProgramView, TemplateAccount, TemplateAccountHeader, TemplateError, BALLISTA_PROGRAM_ADDRESS,
    CAP_IMMUTABLE, CAP_USES_DUTCH_BOUNTY, CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING,
    CAP_VAULT_ELIGIBLE, OP_BREAK_IF, OP_DUTCH_BOUNTY, OP_ELSE, OP_EMIT, OP_FOREACH,
    OP_GUARD_SIGNER_GROUP, OP_IF, OP_INVOKE_VAULT_SIGNED, OP_READ_BOUND_PARAM, OP_READ_GRANT_STATE,
    OP_REPEAT, OP_SET_RETURN_DATA, OP_SHA256, OP_SIGNED_DELTA, OP_VERIFY_MERKLE,
    OP_WRITE_GRANT_STATE, TEMPLATE_FLAG_IMMUTABLE,
};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn generated_programs_parse_verify_and_match_fast_path(program in any_program()) {
        let parsed = ProgramView::parse(&program.bytes).expect("generated program parses");
        let manifest = parsed
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("generated program verifies");
        prop_assert_eq!(parsed.header.batch_stride(), program.row_accounts);
        prop_assert_eq!(parsed.header.batch_max_iterations(), program.max_iterations);
        prop_assert_eq!(parsed.header.batch_min_iterations(), program.min_iterations);
        prop_assert_eq!(parsed.header.fixed_account_count(), program.fixed_accounts);
        prop_assert_eq!(parsed.header.row_input_count(), program.row_inputs);
        prop_assert_eq!(parsed.header.account_group_count(), program.account_groups);
        prop_assert_eq!(
            program.run_inputs(program.max_iterations, &vec![0; program.account_groups]).len(),
            program.account_groups + program.fixed_inputs.len() + program.max_iterations * program.row_input_bytes.len()
        );

        let text = disassemble(&parsed, Some(&manifest));
        prop_assert!(text.starts_with("; BVM2 v2 "));

        // Check TemplateAccountHeader v3 (128B) uploading vs finalized fast path.
        let mut header = TemplateAccountHeader::new_uploading(
            [3; 32],
            7,
            254,
            TEMPLATE_FLAG_IMMUTABLE,
            program.bytes.len(),
            [9; 32],
        )
        .expect("header");
        let mut account = header.as_bytes().to_vec();
        account.extend_from_slice(&program.bytes);
        prop_assert!(TemplateAccount::finalized_unchecked(&account).is_none());

        header.set_written_len(program.bytes.len()).expect("written");
        header.finalize(manifest).expect("finalize");
        account[..header.as_bytes().len()].copy_from_slice(header.as_bytes());

        let slow_acct = TemplateAccount::parse(&account).expect("account parses");
        let slow = slow_acct.finalized_program().expect("finalized program parses");
        let (fast_hdr, fast) = TemplateAccount::finalized_unchecked(&account)
            .expect("fast path reads finalized account");
        prop_assert_eq!(fast_hdr.manifest(), &manifest);
        prop_assert!(core::ptr::eq(slow.header, fast.header));
        prop_assert!(core::ptr::eq(slow.accounts, fast.accounts));
        prop_assert!(core::ptr::eq(slow.inputs, fast.inputs));
        prop_assert!(core::ptr::eq(slow.consts_u64, fast.consts_u64));
        prop_assert!(core::ptr::eq(slow.code, fast.code));
        prop_assert!(core::ptr::eq(slow.cpis, fast.cpis));
        prop_assert!(core::ptr::eq(slow.cpi_accounts, fast.cpi_accounts));
        prop_assert!(core::ptr::eq(slow.data_segments, fast.data_segments));
        prop_assert!(core::ptr::eq(slow.pubkeys, fast.pubkeys));
        prop_assert!(core::ptr::eq(slow.blob, fast.blob));
    }

    #[test]
    fn generated_vault_policies_pass_strict_gate_when_immutable_and_reject_when_mutable(
        program in any_vault_policy_program()
    ) {
        let parsed = ProgramView::parse(&program.bytes).expect("generated vault program parses");
        let manifest = parsed
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("immutable vault policy verifies");
        prop_assert!(is_vault_eligible(manifest.cap_flags()));
        prop_assert_ne!(manifest.cap_flags() & CAP_VAULT_ELIGIBLE, 0);
        prop_assert_eq!(
            (manifest.cap_flags() & CAP_USES_VAULT_SIGNING) != 0,
            program.uses_vault_signing
        );
        prop_assert_eq!(
            (manifest.cap_flags() & CAP_USES_GRANT_STATE) != 0,
            program.uses_grant_state
        );
        prop_assert_eq!(
            (manifest.cap_flags() & CAP_USES_DUTCH_BOUNTY) != 0,
            program.uses_dutch_bounty
        );

        // Removing TEMPLATE_FLAG_IMMUTABLE MUST fail the Strict Vault Gate with CAP_IMMUTABLE missing.
        prop_assert_eq!(
            parsed.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None),
            Err(TemplateError::VaultPolicyNotEligible(CAP_IMMUTABLE as u16))
        );

        let text = disassemble(&parsed, Some(&manifest));
        prop_assert!(text.contains("INVOKE_VAULT_SIGNED"));
        prop_assert!(text.contains("VS"));
    }
}

fn opcodes(program: &ProgramView<'_>) -> Vec<u8> {
    let mut ops = Vec::new();
    let mut pc = 0;
    while pc < program.code.len() {
        let w0 = u32::from_le_bytes(program.code[pc]);
        ops.push((w0 & 0xFF) as u8);
        pc += instruction_word_len(w0).unwrap_or(1);
    }
    ops
}

#[test]
fn generated_programs_reach_every_bvm2_shape() {
    let shapes: [(&str, usize, fn(&[u8]) -> bool); 11] = [
        ("hold a REPEAT loop", 32, |ops| ops.contains(&OP_REPEAT)),
        ("hold a FOREACH loop", 32, |ops| ops.contains(&OP_FOREACH)),
        ("hold an IF branch", 32, |ops| ops.contains(&OP_IF)),
        ("hold an IF..ELSE branch", 16, |ops| ops.contains(&OP_ELSE)),
        ("hold a BREAK_IF", 16, |ops| ops.contains(&OP_BREAK_IF)),
        ("log via EMIT", 16, |ops| ops.contains(&OP_EMIT)),
        ("set return data", 64, |ops| {
            ops.contains(&OP_SET_RETURN_DATA)
        }),
        ("hash via SHA256", 16, |ops| ops.contains(&OP_SHA256)),
        ("verify a Merkle proof", 16, |ops| {
            ops.contains(&OP_VERIFY_MERKLE)
        }),
        ("guard a signer group", 8, |ops| {
            ops.contains(&OP_GUARD_SIGNER_GROUP)
        }),
        ("compute a SIGNED_DELTA", 16, |ops| {
            ops.contains(&OP_SIGNED_DELTA)
        }),
    ];
    let mut runner = TestRunner::deterministic();
    let mut seen = [0usize; 11];
    for _ in 0..256 {
        let program = any_program().new_tree(&mut runner).unwrap().current();
        let parsed = ProgramView::parse(&program.bytes).unwrap();
        let ops = opcodes(&parsed);
        for (count, (_, _, reaches)) in seen.iter_mut().zip(&shapes) {
            *count += usize::from(reaches(&ops));
        }
    }
    let short: Vec<String> = seen
        .iter()
        .zip(&shapes)
        .filter(|(count, (_, floor, _))| *count < floor)
        .map(|(count, (what, floor, _))| format!("{count} of 256 programs {what}, under {floor}"))
        .collect();
    assert!(short.is_empty(), "{}", short.join("\n"));
}

#[test]
fn generated_vault_policies_reach_every_phase2_opcode() {
    let shapes: [(&str, usize, fn(&[u8]) -> bool); 5] = [
        ("invoke vault-signed CPI", 256, |ops| {
            ops.contains(&OP_INVOKE_VAULT_SIGNED)
        }),
        ("read bound params", 256, |ops| {
            ops.contains(&OP_READ_BOUND_PARAM)
        }),
        ("read grant state", 100, |ops| {
            ops.contains(&OP_READ_GRANT_STATE)
        }),
        ("write grant state", 100, |ops| {
            ops.contains(&OP_WRITE_GRANT_STATE)
        }),
        ("compute Dutch bounty", 64, |ops| {
            ops.contains(&OP_DUTCH_BOUNTY)
        }),
    ];
    let mut runner = TestRunner::deterministic();
    let mut seen = [0usize; 5];
    for _ in 0..256 {
        let program = any_vault_policy_program()
            .new_tree(&mut runner)
            .unwrap()
            .current();
        let parsed = ProgramView::parse(&program.bytes).unwrap();
        let ops = opcodes(&parsed);
        for (count, (_, _, reaches)) in seen.iter_mut().zip(&shapes) {
            *count += usize::from(reaches(&ops));
        }
    }
    let short: Vec<String> = seen
        .iter()
        .zip(&shapes)
        .filter(|(count, (_, floor, _))| *count < floor)
        .map(|(count, (what, floor, _))| format!("{count} of 256 vault programs {what}, under {floor}"))
        .collect();
    assert!(short.is_empty(), "{}", short.join("\n"));
}
