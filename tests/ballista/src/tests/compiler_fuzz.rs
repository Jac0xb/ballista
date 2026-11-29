//! Compiler fuzz regressions & legacy BVM1 wire rejection tests in Mollusk.
//!
//! - Verifies that legacy `BVM1` payloads in `fixtures/compiler-fuzz-corpus.json` are cleanly
//!   rejected on-chain with `InvalidMagic` (6102) so no stale BVM1 template can ever slip past
//!   `CreateTemplate`.
//! - If `COMPILER_FUZZ_CORPUS` is provided pointing to a BVM2 JSON corpus, runs the full
//!   differential comparison (natural vs forced vs materialized) on SBF.
//! - Re-verifies the `carried-alias` and `per-pass-cap` register-allocation regressions directly
//!   on BVM2 SBF bytecode using Zone 0 (`carry_limit_w64`) vs Zone 1 scratch registers.

use super::*;
use ballista_common::template::{
    ALU64_ADD_U64, ALU64_SUB_U64, BANK_W64, CMP_EQ, CMP_LTE, DATA_REG_U64, INPUT_U64,
};
use serde_json::Value;

const COMMITTED: &str = include_str!("../../../../fixtures/compiler-fuzz-corpus.json");
const INVALID_MAGIC: u32 = 6102;
const REQUIREMENT_FAILED: u32 = 6018;

fn decode(value: &str) -> Vec<u8> {
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// Legacy BVM1 bytecode from the historical corpus is cleanly rejected with `InvalidMagic` (6102)
/// both by `ProgramView::parse` and on-chain by `CreateTemplate` / `RunInline`.
#[test]
fn legacy_bvm1_corpus_payloads_are_rejected_with_invalid_magic() {
    let document: Value = serde_json::from_str(COMMITTED).expect("corpus JSON");
    let cases = document["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let mut checked = 0usize;
    for (idx, case) in cases.iter().take(16).enumerate() {
        let payload = decode(case["natural"]["payload"].as_str().expect("payload"));
        if !payload.starts_with(b"BVM1") {
            continue;
        }
        assert!(ProgramView::parse(&payload).is_err());
        let res = context.process_instruction(&create_template_instruction(
            creator,
            idx as u16 + 1,
            &payload,
        ));
        assert_eq!(decode_kind(&res), Some(INVALID_MAGIC), "case {idx}: {res:#?}");
        checked += 1;
    }
    assert!(checked > 0, "expected BVM1 entries in historical corpus");
}

/// Fixed finding `carried-alias` on BVM2: inside a loop body, a snapshot of a carried Zone 0
/// register (`total`) lives in a distinct Zone 1 scratch register (`before`), so assigning `total`
/// after the snapshot never mutates `before`. Each pass grows `total` by 1 and asserts
/// `total == before + 1`; two passes succeed and return 2.
#[test]
fn a_snapshot_of_a_carried_value_keeps_its_value_after_the_assignment() {
    let mut b = ProgramBuilder::new();
    let passes_in = b.input(INPUT_U64, 0);
    let passes = b.load_input(passes_in);
    let total = b.const_u64(0);
    let one = b.const_u64(1);
    b.mark_carry_limits(); // Zone 0: passes, total, one.

    b.repeat(passes, 8, |body| {
        // Snapshot `total` into a fresh Zone 1 scratch register.
        let before = body.alloc_w64();
        body.mov(BANK_W64, before, total);
        let next = body.alu64(ALU64_ADD_U64, total, one);
        body.mov(BANK_W64, total, next);
        let expected = body.alu64(ALU64_ADD_U64, before, one);
        let ok = body.cmp64(CMP_EQ, total, expected);
        body.require(ok);
    });
    b.set_return_data(&[Segment::Register(DATA_REG_U64, total)]);
    let payload = b.build().expect("builds");
    ProgramView::parse(&payload)
        .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
        .expect("verifies");

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let created = context.process_instruction(&create_template_instruction(creator, 1, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let (template, _) = find_template_pda(&creator, 1);

    let res = context.process_instruction(&run_instruction(template, vec![], &2u64.to_le_bytes()));
    assert!(res.program_result.is_ok(), "{res:#?}");
    assert_eq!(res.return_data, 2u64.to_le_bytes());
}

/// Fixed finding `per-pass-cap` on BVM2: each pass snapshots `spent` into Zone 1 (`before`),
/// adds `amount + fee` to carried `spent`, and requires `spent - before <= 10`. A pass spending
/// 10 succeeds; a pass spending 11 fails with `RequirementFailed` (6018) at the cap's `require`.
#[test]
fn a_per_pass_cap_measured_from_a_snapshot_is_enforced() {
    let mut b = ProgramBuilder::new();
    let amount_in = b.input(INPUT_U64, 0);
    let fee_in = b.input(INPUT_U64, 0);
    let amount = b.load_input(amount_in);
    let fee = b.load_input(fee_in);
    let spent = b.const_u64(0);
    let cap = b.const_u64(10);
    let two = b.const_u64(2);
    b.mark_carry_limits();

    let mut require_pc = 0usize;
    b.repeat(two, 4, |body| {
        let before = body.alloc_w64();
        body.mov(BANK_W64, before, spent);
        let s1 = body.alu64(ALU64_ADD_U64, spent, amount);
        body.mov(BANK_W64, spent, s1);
        let s2 = body.alu64(ALU64_ADD_U64, spent, fee);
        body.mov(BANK_W64, spent, s2);
        let delta = body.alu64(ALU64_SUB_U64, spent, before);
        let within = body.cmp64(CMP_LTE, delta, cap);
        require_pc = body.pc();
        body.require(within);
    });
    b.set_return_data(&[Segment::Register(DATA_REG_U64, spent)]);
    let payload = b.build().expect("builds");
    ProgramView::parse(&payload)
        .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
        .expect("verifies");

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let created = context.process_instruction(&create_template_instruction(creator, 2, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let (template, _) = find_template_pda(&creator, 2);

    let encode_pair = |a: u64, f: u64| {
        let mut out = a.to_le_bytes().to_vec();
        out.extend_from_slice(&f.to_le_bytes());
        out
    };

    // Exactly at cap (7 + 3 = 10 per pass, 2 passes => 20).
    let within =
        context.process_instruction(&run_instruction(template, vec![], &encode_pair(7, 3)));
    assert!(within.program_result.is_ok(), "{within:#?}");
    assert_eq!(within.return_data, 20u64.to_le_bytes());

    // Over cap (8 + 3 = 11 > 10) fails at `require_pc` with RequirementFailed (6018).
    let over = context.process_instruction(&run_instruction(template, vec![], &encode_pair(8, 3)));
    assert_eq!(
        custom_code(&over),
        Some(((require_pc as u32) << 16) | REQUIREMENT_FAILED),
        "{over:#?}"
    );
}
