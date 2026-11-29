//! BVM2 loop-register partitioning (`carry_limit_*`) tests.
//!
//! BVM2 replaces runtime per-iteration snapshotting with static two-zone register partitioning:
//! - Zone 0 (`0 .. carry_limit[bank]`): pre-loop and carried registers. A loop body may only write
//!   a Zone 0 register if it was already initialized before the loop with the same `RegType` (and
//!   for `bytes`, `max_len <= pre_loop_max_len`). Otherwise the verifier rejects with `InvalidCarry`
//!   (`6127`).
//! - Zone 1 (`carry_limit[bank] .. regs[bank]`): loop-local scratch. Every pass initializes its
//!   own Zone 1 values; post-loop code cannot read Zone 1 registers written inside the loop.

use super::*;
use ballista_common::template::{
    pack_b4, ALU64_ADD_U64, BANK_W64, CMP_EQ, CMP_GTE, DATA_REG_U64, OP_CONST, CONST_U64,
};

const INVALID_CARRY: u32 = 6127;
const REGISTER_NOT_INITIALIZED: u32 = 6121;

/// Carried Zone 0 registers accumulate across passes while Zone 1 scratch registers are
/// recomputed freshly on every pass, and `BREAK_IF` exits cleanly preserving the carried total.
#[test]
fn carried_zone0_accumulates_and_zone1_scratch_stays_isolated_across_passes() {
    let mut builder = ProgramBuilder::new();
    let x = builder.const_u64(5);
    let one = builder.const_u64(1);
    let total = builder.const_u64(0);
    let count = builder.const_u64(5);
    builder.mark_carry_limits(); // Zone 0: x, one, total, count.

    builder.repeat(count, 5, |body| {
        let idx = body.loop_index();
        let stop = body.cmp64_imm(CMP_GTE, idx, 3);
        body.break_if(stop);
        // Zone 1 scratch: seen = x + one = 6.
        let seen = body.alu64(ALU64_ADD_U64, x, one);
        let sum = body.alu64(ALU64_ADD_U64, total, seen);
        body.mov(BANK_W64, total, sum);
    });
    let five = builder.const_u64(5);
    let x_intact = builder.cmp64(CMP_EQ, x, five);
    builder.require(x_intact);
    builder.set_return_data(&[Segment::Register(DATA_REG_U64, total)]);
    let payload = builder.build().expect("builds");
    ProgramView::parse(&payload)
        .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
        .expect("verifies");

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let created = context.process_instruction(&create_template_instruction(creator, 9, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let template = find_template_pda(&creator, 9).0;
    let run = context.process_instruction(&run_instruction(template, vec![], &[]));
    assert!(run.program_result.is_ok(), "{run:#?}");
    // 3 passes (idx 0, 1, 2; breaks at idx 3) * (5 + 1) = 18.
    assert_eq!(run.return_data, 18u64.to_le_bytes());
}

/// Zero-pass loops leave carried Zone 0 registers at their pre-loop values.
#[test]
fn zero_pass_loop_leaves_carried_registers_at_pre_loop_values() {
    let mut builder = ProgramBuilder::new();
    let total = builder.const_u64(42);
    let one = builder.const_u64(1);
    let zero = builder.const_u64(0);
    builder.mark_carry_limits();
    builder.repeat(zero, 4, |body| {
        let next = body.alu64(ALU64_ADD_U64, total, one);
        body.mov(BANK_W64, total, next);
    });
    builder.set_return_data(&[Segment::Register(DATA_REG_U64, total)]);
    let payload = builder.build().expect("builds");

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    assert!(context
        .process_instruction(&create_template_instruction(creator, 10, &payload))
        .program_result
        .is_ok());
    let template = find_template_pda(&creator, 10).0;
    let run = context.process_instruction(&run_instruction(template, vec![], &[]));
    assert!(run.program_result.is_ok(), "{run:#?}");
    assert_eq!(run.return_data, 42u64.to_le_bytes());
}

/// Verifier rejects writing a Zone 0 register inside a loop that was NOT initialized before the
/// loop (or changing its type) with `InvalidCarry` (6127), and rejects reading a Zone 1
/// loop-local register after the loop with `RegisterNotInitialized` (6121).
#[test]
fn verifier_enforces_carry_limit_zone_boundaries() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));

    // 1. Uninitialized Zone 0 register written inside loop -> InvalidCarry (6127).
    let mut b1 = ProgramBuilder::new();
    let uninit_zone0 = b1.alloc_w64();
    let count = b1.const_u64(2);
    let c7 = b1.intern_u64(7);
    b1.mark_carry_limits();
    b1.repeat(count, 2, |body| {
        body.push_word(pack_b4(OP_CONST, CONST_U64, uninit_zone0, c7));
    });
    let payload1 = b1.build().expect("builds");
    let res1 = context.process_instruction(&create_template_instruction(creator, 11, &payload1));
    assert_eq!(decode_kind(&res1), Some(INVALID_CARRY), "{res1:#?}");

    // 2. Type change of carried Zone 0 register (bool -> u64) -> InvalidCarry (6127).
    let mut b2 = ProgramBuilder::new();
    let flag = b2.const_bool(true);
    let count2 = b2.const_u64(2);
    let c9 = b2.intern_u64(9);
    b2.mark_carry_limits();
    b2.repeat(count2, 2, |body| {
        body.push_word(pack_b4(OP_CONST, CONST_U64, flag, c9));
    });
    let payload2 = b2.build().expect("builds");
    let res2 = context.process_instruction(&create_template_instruction(creator, 12, &payload2));
    assert_eq!(decode_kind(&res2), Some(INVALID_CARRY), "{res2:#?}");

    // 3. Reading a Zone 1 scratch register after the loop -> RegisterNotInitialized (6121).
    let mut b3 = ProgramBuilder::new();
    let count3 = b3.const_u64(2);
    b3.mark_carry_limits();
    let mut scratch = 0u8;
    b3.repeat(count3, 2, |body| {
        scratch = body.loop_index();
    });
    b3.set_return_data(&[Segment::Register(DATA_REG_U64, scratch)]);
    let payload3 = b3.build().expect("builds");
    let res3 = context.process_instruction(&create_template_instruction(creator, 13, &payload3));
    assert_eq!(
        decode_kind(&res3),
        Some(REGISTER_NOT_INITIALIZED),
        "{res3:#?}"
    );
}
