//! Property-test generator producing valid-by-construction `BVM2` programs.
//!
//! Covers all 4 typed register banks, `carry_limit_*` loop partitioning, structured `IF`/`ELSE`,
//! `FOREACH` and `REPEAT` loops with `BREAK_IF`, all 10 input types, `ALU_64`/`ALU_128` (register
//! & immediate RHS), `MUL_DIV`, `POW10`, `SIGNED_DELTA`, `CMP_64`/`CMP_128`, `EQ_FIXED`, `SELECT`,
//! `ACCOUNT_META`, `READ_BYTES`/`SLICE_BYTES`/`BYTES_LEN`, `SHA256`, `VERIFY_MERKLE`, `CLOCK`,
//! `GUARD_SIGNER_GROUP`, `EMIT`, and `SET_RETURN_DATA`.

use alloc::{vec, vec::Vec};
use proptest::prelude::*;

use super::*;

/// A generated `BVM2` program together with valid encoded fixed & row run inputs.
#[derive(Clone, Debug)]
pub struct GeneratedProgram {
    pub bytes: Vec<u8>,
    pub fixed_inputs: Vec<u8>,
    pub row_input_bytes: Vec<u8>,
    pub fixed_accounts: usize,
    pub row_accounts: usize,
    pub row_inputs: usize,
    pub account_groups: usize,
    pub max_iterations: usize,
    pub min_iterations: usize,
}

impl GeneratedProgram {
    /// Run data for `iterations` rows and the given group lengths.
    pub fn run_inputs(&self, iterations: usize, group_lengths: &[u8]) -> Vec<u8> {
        assert_eq!(
            group_lengths.len(),
            self.account_groups,
            "one length per declared group"
        );
        let mut data = group_lengths.to_vec();
        data.extend_from_slice(&self.fixed_inputs);
        for _ in 0..iterations {
            data.extend_from_slice(&self.row_input_bytes);
        }
        data
    }
}

/// Value-dependent runtime error codes a generated program may legitimately produce:
/// `ArithmeticOverflow` (6016), `DivisionByZero` (6017), `RequirementFailed` (6018),
/// `LoopCountExceeded` (6025), `BytesOutOfRange` (6027), `SignerGroupViolation` (6030).
pub const ALLOWED_RUNTIME_ERRORS: [u32; 6] = [6016, 6017, 6018, 6025, 6027, 6030];

/// Structural runtime error codes that must NEVER occur for a verified program:
/// `InvalidTemplateProgram` (6002), `InvalidRegister` (6013), `TypeMismatch` (6014).
pub const STRUCTURAL_RUNTIME_ERRORS: [u32; 3] = [6002, 6013, 6014];

struct Choices<'a> {
    values: &'a [u32],
    cursor: usize,
}

impl Choices<'_> {
    fn next(&mut self) -> u32 {
        let v = self.values.get(self.cursor).copied().unwrap_or(0);
        self.cursor += 1;
        v
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            self.next() as usize % bound
        }
    }

    fn pick<T: Copy>(&mut self, options: &[T]) -> Option<T> {
        if options.is_empty() {
            None
        } else {
            Some(options[self.below(options.len())])
        }
    }
}

#[derive(Clone, Default)]
struct RegPool {
    bools: Vec<u8>,
    u64s: Vec<u8>,
    i64s: Vec<u8>,
    u128s: Vec<u8>,
    i128s: Vec<u8>,
    pks: Vec<u8>,
    bytes: Vec<(u8, usize)>,
}

impl RegPool {
    fn push_typed(&mut self, reg: u8, ty: RegType, max_len: usize) {
        match ty {
            RegType::Bool => self.bools.push(reg),
            RegType::U64 => self.u64s.push(reg),
            RegType::I64 => self.i64s.push(reg),
            RegType::U128 => self.u128s.push(reg),
            RegType::I128 => self.i128s.push(reg),
            RegType::Pubkey => self.pks.push(reg),
            RegType::Bytes => self.bytes.push((reg, max_len)),
        }
    }
}

const INPUT_TYPES: [u8; 10] = [
    INPUT_BOOL,
    INPUT_U8,
    INPUT_U16,
    INPUT_U32,
    INPUT_I32,
    INPUT_U64,
    INPUT_I64,
    INPUT_U128,
    INPUT_PUBKEY,
    INPUT_BYTES,
];

impl GeneratedProgram {
    pub fn from_choices(values: &[u32]) -> Self {
        let mut choices = Choices { values, cursor: 0 };
        let mut builder = ProgramBuilder::new();
        let mut pool = RegPool::default();

        if choices.below(4) == 0 {
            builder.flags(PROGRAM_FLAG_EMIT_EVENT);
        }

        let fixed_accounts = 1 + choices.below(4);
        let accounts: Vec<u8> = (0..fixed_accounts)
            .map(|i| {
                let flags = if i == 0 {
                    ACCOUNT_SIGNER
                } else {
                    ACCOUNT_STRICT_READONLY
                };
                builder.account(flags, None, None, 0)
            })
            .collect();

        let batched = choices.below(2) == 1;
        let (row_accounts, max_iterations, min_iterations) = if batched {
            let max_iter = 1 + choices.below(3);
            let min_iter = choices.below(max_iter + 1);
            builder.batch(max_iter as u8, min_iter as u8);
            (1usize, max_iter, min_iter)
        } else {
            (0, 0, 0)
        };

        let input_count = choices.below(4);
        let mut fixed_inputs = Vec::new();
        let mut inputs: Vec<(u8, RegType, usize)> = Vec::new();
        for _ in 0..input_count {
            let input_type = INPUT_TYPES[choices.below(INPUT_TYPES.len())];
            let max_len = if input_type == INPUT_BYTES {
                4 + choices.below(29)
            } else {
                0
            };
            let idx = builder.input(input_type, max_len as u16);
            let ty = input_type_reg_type(input_type).unwrap();
            inputs.push((idx, ty, max_len));
            encode_input(&mut choices, input_type, max_len, &mut fixed_inputs);
        }

        let row_input_count = if batched { choices.below(3) } else { 0 };
        let mut row_input_bytes = Vec::new();
        let mut body_inputs = inputs.clone();
        for _ in 0..row_input_count {
            let input_type = INPUT_TYPES[choices.below(INPUT_TYPES.len())];
            let max_len = if input_type == INPUT_BYTES {
                4 + choices.below(29)
            } else {
                0
            };
            let idx = builder.row_input(input_type, max_len as u16);
            let ty = input_type_reg_type(input_type).unwrap();
            body_inputs.push((idx, ty, max_len));
            encode_input(&mut choices, input_type, max_len, &mut row_input_bytes);
        }

        let account_groups = choices.below(3);
        builder.account_groups(account_groups as u8);

        // Seed all 4 banks so every opcode category has valid operands immediately.
        let seed_u64 = builder.const_u64(choices.next() as u64);
        let seed_i64 = builder.const_i64(choices.next() as i32 as i64);
        let seed_bool = builder.const_bool(true);
        let seed_u128 = builder.const_u128(choices.next() as u128);
        let seed_i128 = builder.const_i128(choices.next() as i32 as i128);
        let seed_pk = builder.const_pubkey([(choices.next() % 256) as u8; 32]);
        let seed_bytes_data = [
            (choices.next() & 0xFF) as u8,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
            11,
            12,
            13,
            14,
            15,
        ];
        let seed_bytes = builder.const_bytes(&seed_bytes_data);

        pool.push_typed(seed_u64, RegType::U64, 0);
        pool.push_typed(seed_i64, RegType::I64, 0);
        pool.push_typed(seed_bool, RegType::Bool, 0);
        pool.push_typed(seed_u128, RegType::U128, 0);
        pool.push_typed(seed_i128, RegType::I128, 0);
        pool.push_typed(seed_pk, RegType::Pubkey, 0);
        pool.push_typed(seed_bytes, RegType::Bytes, seed_bytes_data.len());

        let returns_data = choices.below(2) == 1;
        let has_if = choices.below(2) == 1;

        let root_ops = 1 + choices.below(6);
        for _ in 0..root_ops {
            emit_op(
                &mut choices,
                &mut builder,
                &mut pool,
                &accounts,
                &inputs,
                account_groups,
                false,
                true,
            );
        }

        if has_if && builder.regs_w64_count() < 24 {
            let cond = choices.pick(&pool.bools).unwrap_or(seed_bool);
            if choices.below(2) == 0 {
                let mut then_pool = pool.clone();
                builder.if_then(cond, |b| {
                    let t = b.const_bool(true);
                    then_pool.push_typed(t, RegType::Bool, 0);
                    b.require(t);
                    emit_op(
                        &mut choices,
                        b,
                        &mut then_pool,
                        &accounts,
                        &inputs,
                        account_groups,
                        false,
                        true,
                    );
                });
            } else {
                let mut then_pool = pool.clone();
                let mut else_pool = pool.clone();
                builder.if_else_with(
                    cond,
                    &mut choices,
                    |b, ch| {
                        let t = b.const_bool(true);
                        then_pool.push_typed(t, RegType::Bool, 0);
                        b.require(t);
                        emit_op(
                            ch,
                            b,
                            &mut then_pool,
                            &accounts,
                            &inputs,
                            account_groups,
                            false,
                            true,
                        );
                    },
                    |b, ch| {
                        let t = b.const_bool(true);
                        else_pool.push_typed(t, RegType::Bool, 0);
                        b.require(t);
                        emit_op(
                            ch,
                            b,
                            &mut else_pool,
                            &accounts,
                            &inputs,
                            account_groups,
                            false,
                            true,
                        );
                    },
                );
            }
        }

        // Snapshot all root-initialized registers as carried before emitting loops.
        // Only registers initialized unconditionally at root (in `pool`) are < carry_limit_*.
        // Wait: regs allocated inside `if_then`/`if_else` above were NOT initialized unconditionally,
        // so we allocate any repeat counts BEFORE marking carry limits — and we ensure every reg
        // `< carry_limit_*` is initialized by using `root_counts` captured BEFORE `has_if` if `has_if` ran!
        let row = batched.then(|| builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0));
        let loops = if batched {
            1 + choices.below(3)
        } else {
            choices.below(3)
        };
        let forced = if batched { choices.below(loops) } else { 0 };

        let mut loop_specs: Vec<(Option<u8>, Option<u8>)> = Vec::with_capacity(loops);
        for idx in 0..loops {
            let is_foreach = row.is_some() && (idx == forced || choices.below(2) == 0);
            if is_foreach {
                loop_specs.push((None, row));
            } else {
                let max_passes = (1 + choices.below(3)) as u8;
                loop_specs.push((Some(max_passes), None));
            }
        }

        // Seed regs sit at slot 0 of each bank (`0 < 1`) and are unconditionally initialized at root.
        builder.set_carry_limits(1, 1, 1, 1);

        for (repeat_max, foreach_row) in loop_specs {
            builder.reset_scratch_to_carry_limits();

            let mut body_accounts = accounts.clone();
            body_accounts.extend(foreach_row);
            let body_inputs = if foreach_row.is_some() {
                &body_inputs[..]
            } else {
                &inputs[..]
            };
            let body_ops = 1 + choices.below(5);
            let do_break = choices.below(3) == 0;
            let do_loop_if = choices.below(3) == 0;
            let repeat_params = repeat_max.map(|m| (m, choices.below(m as usize + 2) as u64));

            let mut body_pool = RegPool::default();
            body_pool.push_typed(seed_u64, RegType::U64, 0);
            body_pool.push_typed(seed_u128, RegType::U128, 0);
            body_pool.push_typed(seed_pk, RegType::Pubkey, 0);
            body_pool.push_typed(seed_bytes, RegType::Bytes, seed_bytes_data.len());

            let emit_body = |body: &mut ProgramBuilder| {
                for _ in 0..body_ops {
                    emit_op(
                        &mut choices,
                        body,
                        &mut body_pool,
                        &body_accounts,
                        body_inputs,
                        account_groups,
                        true,
                        false,
                    );
                }
                let step = body.loop_index();
                body_pool.push_typed(step, RegType::U64, 0);
                let sum = body.alu64(ALU64_ADD_U64, seed_u64, step);
                body.mov(BANK_W64, seed_u64, sum);

                if do_loop_if && body.regs_w64_count() < 56 {
                    let cond = body.cmp64_imm(CMP_GT, step, 0);
                    body.if_then(cond, |t| {
                        let inc = t.alu64_imm(ALU64_ADD_U64, seed_u64, 1);
                        t.mov(BANK_W64, seed_u64, inc);
                    });
                }
                if do_break && body.regs_w64_count() < 56 {
                    let stop = body.cmp64_imm(CMP_GTE, step, 2);
                    body.break_if(stop);
                }
                let ok = body.const_bool(true);
                body.require(ok);
            };

            match repeat_params {
                Some((max_passes, count_val)) => {
                    let count_reg = builder.const_u64(count_val);
                    builder.repeat(count_reg, max_passes, emit_body);
                }
                None => {
                    builder.for_each(emit_body);
                }
            }
        }

        if returns_data {
            // Only read seed regs (`< carry_limit`), which are guaranteed still initialized after loops!
            let seg = match choices.below(4) {
                0 => Segment::Register(DATA_REG_U64, seed_u64),
                1 => Segment::Register(DATA_REG_U128, seed_u128),
                2 => Segment::Register(DATA_REG_PUBKEY, seed_pk),
                _ => Segment::Register(DATA_REG_BYTES, seed_bytes),
            };
            builder.set_return_data(&[seg]);
        }

        let bytes = builder
            .build()
            .expect("generated programs stay within payload limit");
        Self {
            bytes,
            fixed_inputs,
            row_input_bytes,
            fixed_accounts,
            row_accounts,
            row_inputs: row_input_count,
            account_groups,
            max_iterations,
            min_iterations,
        }
    }
}

fn encode_input(choices: &mut Choices<'_>, input_type: u8, max_len: usize, out: &mut Vec<u8>) {
    match input_type {
        INPUT_BOOL => out.push((choices.next() % 2) as u8),
        INPUT_U8 => out.push((choices.next() & 0xFF) as u8),
        INPUT_U16 => out.extend_from_slice(&(choices.next() as u16).to_le_bytes()),
        INPUT_U32 => out.extend_from_slice(&choices.next().to_le_bytes()),
        INPUT_I32 => out.extend_from_slice(&(choices.next() as i32).to_le_bytes()),
        INPUT_U64 => out.extend_from_slice(&(choices.next() as u64).to_le_bytes()),
        INPUT_I64 => out.extend_from_slice(&(choices.next() as i32 as i64).to_le_bytes()),
        INPUT_U128 => out.extend_from_slice(&(choices.next() as u128).to_le_bytes()),
        INPUT_PUBKEY => out.extend_from_slice(&[(choices.next() & 0xFF) as u8; 32]),
        INPUT_BYTES => {
            let len = choices.below(max_len + 1);
            out.extend_from_slice(&(len as u16).to_le_bytes());
            for _ in 0..len {
                out.push((choices.next() & 0xFF) as u8);
            }
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_op(
    choices: &mut Choices<'_>,
    builder: &mut ProgramBuilder,
    pool: &mut RegPool,
    accounts: &[u8],
    inputs: &[(u8, RegType, usize)],
    account_groups: usize,
    in_loop: bool,
    allow_const_bytes: bool,
) {
    if builder.regs_w64_count() >= 48
        || builder.regs_w128_count() >= 24
        || builder.regs_pk_count() >= 24
        || builder.regs_bytes_count() >= 24
    {
        return;
    }

    match choices.below(20) {
        0 => {
            // Constants across banks.
            match choices.below(if allow_const_bytes { 7 } else { 6 }) {
                0 => {
                    let r = builder.const_bool(choices.below(2) == 1);
                    pool.push_typed(r, RegType::Bool, 0);
                }
                1 => {
                    let r = builder.const_u64(choices.next() as u64);
                    pool.push_typed(r, RegType::U64, 0);
                }
                2 => {
                    let r = builder.const_i64(choices.next() as i32 as i64);
                    pool.push_typed(r, RegType::I64, 0);
                }
                3 => {
                    let r = builder.const_pubkey([(choices.next() & 0xFF) as u8; 32]);
                    pool.push_typed(r, RegType::Pubkey, 0);
                }
                4 => {
                    let r = builder.const_u128(choices.next() as u128);
                    pool.push_typed(r, RegType::U128, 0);
                }
                5 => {
                    let r = builder.const_i128(choices.next() as i32 as i128);
                    pool.push_typed(r, RegType::I128, 0);
                }
                _ => {
                    let data = [(choices.next() & 0xFF) as u8; 8];
                    let r = builder.const_bytes(&data);
                    pool.push_typed(r, RegType::Bytes, data.len());
                }
            }
        }
        1 => {
            if let Some((input_ref, ty, max_len)) = choices.pick(inputs) {
                let r = builder.load_input(input_ref);
                pool.push_typed(r, ty, max_len);
            }
        }
        2 => {
            if let Some(acct) = choices.pick(accounts) {
                match choices.below(6) {
                    0 => {
                        let r = builder.account_key(acct);
                        pool.push_typed(r, RegType::Pubkey, 0);
                    }
                    1 => {
                        let r = builder.account_owner(acct);
                        pool.push_typed(r, RegType::Pubkey, 0);
                    }
                    2 => {
                        let r = builder.account_lamports(acct);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                    3 => {
                        let r = builder.account_data_len(acct);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                    4 => {
                        let r = builder.account_is_empty(acct);
                        pool.push_typed(r, RegType::Bool, 0);
                    }
                    _ => {
                        let r = builder.account_is_writable(acct);
                        pool.push_typed(r, RegType::Bool, 0);
                    }
                }
            }
        }
        3 | 4 => {
            // ALU_64 unsigned (reg or imm).
            if let Some(a) = choices.pick(&pool.u64s) {
                let ops = [
                    ALU64_ADD_U64,
                    ALU64_SUB_U64,
                    ALU64_MUL_U64,
                    ALU64_DIV_U64,
                    ALU64_REM_U64,
                    ALU64_MIN_U64,
                    ALU64_MAX_U64,
                    ALU64_SHL_U64,
                    ALU64_SHR_U64,
                    ALU64_BIT_AND_U64,
                    ALU64_BIT_OR_U64,
                    ALU64_BIT_XOR_U64,
                ];
                let op = ops[choices.below(ops.len())];
                let r = if choices.below(2) == 0 {
                    let b = pool.u64s[choices.below(pool.u64s.len())];
                    builder.alu64(op, a, b)
                } else {
                    builder.alu64_imm(op, a, choices.next() % 64)
                };
                pool.push_typed(r, RegType::U64, 0);
            }
        }
        5 => {
            // ALU_64 signed / unary casts.
            if let Some(a) = choices.pick(&pool.i64s) {
                match choices.below(4) {
                    0 => {
                        let b = pool.i64s[choices.below(pool.i64s.len())];
                        let op = [
                            ALU64_ADD_I64,
                            ALU64_SUB_I64,
                            ALU64_MUL_I64,
                            ALU64_DIV_I64,
                            ALU64_REM_I64,
                            ALU64_MIN_I64,
                            ALU64_MAX_I64,
                        ][choices.below(7)];
                        let r = builder.alu64(op, a, b);
                        pool.push_typed(r, RegType::I64, 0);
                    }
                    1 => {
                        let r = builder.alu64_unary(ALU64_NEG_I64, a);
                        pool.push_typed(r, RegType::I64, 0);
                    }
                    2 => {
                        let r = builder.alu64_unary(ALU64_ABS_I64, a);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                    _ => {
                        let r = builder.alu64_unary(ALU64_CAST_I64_TO_U64, a);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                }
            }
        }
        6 => {
            // ALU_128 + casts.
            if let Some(a) = choices.pick(&pool.u128s) {
                match choices.below(3) {
                    0 => {
                        let b = pool.u128s[choices.below(pool.u128s.len())];
                        let op = [
                            ALU128_ADD_U128,
                            ALU128_SUB_U128,
                            ALU128_MUL_U128,
                            ALU128_DIV_U128,
                            ALU128_MIN_U128,
                            ALU128_MAX_U128,
                            ALU128_BIT_AND_U128,
                        ][choices.below(7)];
                        let r = builder.alu128(op, a, b);
                        pool.push_typed(r, RegType::U128, 0);
                    }
                    1 => {
                        let r = builder.alu128_imm(ALU128_SHR_U128, a, choices.next() % 130);
                        pool.push_typed(r, RegType::U128, 0);
                    }
                    _ => {
                        let r = builder.alu128_unary(ALU128_CAST_U128_TO_U64, a);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                }
            }
        }
        7 => {
            // SIGNED_DELTA.
            if let Some(a) = choices.pick(&pool.u64s) {
                let b = pool.u64s[choices.below(pool.u64s.len())];
                if choices.below(2) == 0 {
                    let r = builder.signed_delta(DELTA_U64_TO_I64, a, b);
                    pool.push_typed(r, RegType::I64, 0);
                } else {
                    let r = builder.signed_delta(DELTA_U64_TO_I128, a, b);
                    pool.push_typed(r, RegType::I128, 0);
                }
            }
        }
        8 => {
            // MUL_DIV (u64 or u128).
            if choices.below(2) == 0 {
                if let Some(a) = choices.pick(&pool.u64s) {
                    let b = pool.u64s[choices.below(pool.u64s.len())];
                    let c = pool.u64s[choices.below(pool.u64s.len())];
                    let flags = if choices.below(2) == 0 {
                        0
                    } else {
                        MUL_DIV_FLAG_ROUND_UP
                    };
                    let r = builder.mul_div(flags, a, b, c);
                    pool.push_typed(r, RegType::U64, 0);
                }
            } else if let Some(a) = choices.pick(&pool.u128s) {
                let b = pool.u128s[choices.below(pool.u128s.len())];
                let c = pool.u128s[choices.below(pool.u128s.len())];
                let flags = MUL_DIV_FLAG_IS_U128
                    | if choices.below(2) == 0 {
                        0
                    } else {
                        MUL_DIV_FLAG_ROUND_UP
                    };
                let r = builder.mul_div(flags, a, b, c);
                pool.push_typed(r, RegType::U128, 0);
            }
        }
        9 => {
            // POW10.
            let exp = builder.const_u64(choices.below(20) as u64);
            pool.push_typed(exp, RegType::U64, 0);
            if choices.below(2) == 0 {
                let r = builder.pow10(true, exp);
                pool.push_typed(r, RegType::U64, 0);
            } else {
                let r = builder.pow10(false, exp);
                pool.push_typed(r, RegType::U128, 0);
            }
        }
        10 => {
            // CMP_64 / CMP_128 / EQ_FIXED.
            match choices.below(3) {
                0 => {
                    if let Some(a) = choices.pick(&pool.u64s) {
                        let cc = choices.below(6) as u8;
                        let r = if choices.below(2) == 0 {
                            let b = pool.u64s[choices.below(pool.u64s.len())];
                            builder.cmp64(cc, a, b)
                        } else {
                            builder.cmp64_imm(cc, a, choices.next())
                        };
                        pool.push_typed(r, RegType::Bool, 0);
                    }
                }
                1 => {
                    if let Some(a) = choices.pick(&pool.u128s) {
                        let cc = choices.below(6) as u8;
                        let b = pool.u128s[choices.below(pool.u128s.len())];
                        let r = builder.cmp128(cc, a, b);
                        pool.push_typed(r, RegType::Bool, 0);
                    }
                }
                _ => {
                    if let Some(a) = choices.pick(&pool.pks) {
                        let b = pool.pks[choices.below(pool.pks.len())];
                        let r = builder.eq_fixed(false, choices.below(2) == 1, a, b);
                        pool.push_typed(r, RegType::Bool, 0);
                    }
                }
            }
        }
        11 => {
            // SELECT.
            if let Some(cond) = choices.pick(&pool.bools) {
                if let Some(t) = choices.pick(&pool.u64s) {
                    let f = pool.u64s[choices.below(pool.u64s.len())];
                    let r = builder.select(BANK_W64, cond, t, f);
                    pool.push_typed(r, RegType::U64, 0);
                }
            }
        }
        12 => {
            // READ_BYTES / SLICE_BYTES / BYTES_LEN.
            if let Some((b_reg, b_len)) = choices.pick(&pool.bytes) {
                match choices.below(3) {
                    0 => {
                        let r = builder.read_bytes(READ_U32, b_reg, 0);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                    1 => {
                        let slice_len = b_len.min(4) as u16;
                        let r = builder.slice_bytes(b_reg, 0, slice_len);
                        pool.push_typed(r, RegType::Bytes, slice_len as usize);
                    }
                    _ => {
                        let r = builder.bytes_len(b_reg);
                        pool.push_typed(r, RegType::U64, 0);
                    }
                }
            }
        }
        13 => {
            // SHA256.
            if let Some(u) = choices.pick(&pool.u64s) {
                let tag = builder.blob(b"HASH");
                let r = builder.sha256(&[
                    Segment::Literal(tag),
                    Segment::Register(DATA_REG_U64, u),
                ]);
                pool.push_typed(r, RegType::Pubkey, 0);
            }
        }
        14 => {
            // VERIFY_MERKLE.
            if let (Some(leaf), Some(root), Some((proof, _))) = (
                choices.pick(&pool.pks),
                choices.pick(&pool.pks),
                choices.pick(&pool.bytes),
            ) {
                let r = builder.verify_merkle(choices.below(2) == 1, leaf, root, proof);
                pool.push_typed(r, RegType::Bool, 0);
            }
        }
        15 => {
            // EMIT with valid non-BEV 4-byte tag.
            let mut tag = choices.next().to_le_bytes();
            if tag.starts_with(&RUN_EVENT_TAG_FAMILY) {
                tag[0] = !tag[0];
            }
            let lit = builder.blob(&tag);
            let mut parts = vec![Segment::Literal(lit)];
            if let Some(u) = choices.pick(&pool.u64s) {
                parts.push(Segment::Register(DATA_REG_U64, u));
            }
            builder.emit_data(&parts);
        }
        16 => {
            // CLOCK.
            let sub = choices.below(3) as u8;
            let r = builder.clock(sub);
            let ty = if sub == CLOCK_UNIX_TIMESTAMP {
                RegType::I64
            } else {
                RegType::U64
            };
            pool.push_typed(r, ty, 0);
        }
        17 => {
            // GUARD_SIGNER_GROUP or GROUP_LEN if groups declared.
            if account_groups > 0 {
                let g = choices.below(account_groups) as u8;
                if choices.below(2) == 0 {
                    let r = builder.group_len(g);
                    pool.push_typed(r, RegType::U64, 0);
                } else if let Some(signer) = choices.pick(accounts) {
                    let flags = choices.below(4) as u8;
                    builder.guard_signer_group(flags, g, signer, 1);
                }
            }
        }
        18 => {
            // REVALIDATE_ACCOUNT.
            if let Some(acct) = choices.pick(accounts) {
                builder.revalidate_account(acct);
            }
        }
        _ => {
            if in_loop {
                let r = builder.loop_index();
                pool.push_typed(r, RegType::U64, 0);
            } else {
                let r = builder.const_bool(true);
                pool.push_typed(r, RegType::Bool, 0);
                builder.require(r);
            }
        }
    }
}

/// Proptest strategy producing valid-by-construction `BVM2` programs.
pub fn any_program() -> impl Strategy<Value = GeneratedProgram> {
    prop::collection::vec(any::<u32>(), 8..96)
        .prop_map(|choices| GeneratedProgram::from_choices(&choices))
}

/// Valid-by-construction `CAP_VAULT_ELIGIBLE` Phase 2 policy-vault program exercising
/// `ACCOUNT_VAULT_SIGNER`, `META_GRANT_*`, `OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`,
/// `OP_WRITE_GRANT_STATE`, `OP_DUTCH_BOUNTY`, and `OP_INVOKE_VAULT_SIGNED`.
#[derive(Clone, Debug)]
pub struct GeneratedVaultProgram {
    pub bytes: Vec<u8>,
    pub fixed_accounts: usize,
    pub account_groups: usize,
    pub uses_vault_signing: bool,
    pub uses_grant_state: bool,
    pub uses_dutch_bounty: bool,
}

impl GeneratedVaultProgram {
    pub fn from_choices(values: &[u32]) -> Self {
        let mut choices = Choices { values, cursor: 0 };
        let mut b = ProgramBuilder::new();

        if choices.below(4) == 0 {
            b.flags(PROGRAM_FLAG_EMIT_EVENT);
        }

        // Fixed accounts: pinned executable non-self program, vault signer, writable recipient.
        let prog_addr = if choices.below(2) == 0 {
            SYSTEM_PROGRAM_ADDRESS
        } else {
            TOKEN_PROGRAM_ADDRESS
        };
        let prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(prog_addr),
            None,
            0,
        );
        let vault_flags = match choices.below(3) {
            0 => ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            1 => ACCOUNT_VAULT_SIGNER | ACCOUNT_STRICT_READONLY,
            _ => ACCOUNT_VAULT_SIGNER,
        };
        let vault = b.account(vault_flags, None, None, 0);
        let dest = b.account(ACCOUNT_WRITABLE, None, None, 0);

        let use_group = choices.below(3) == 0;
        let account_groups = usize::from(use_group);
        if use_group {
            b.account_groups(1);
        }

        let uses_vault_signing = true; // ACCOUNT_VAULT_SIGNER & OP_INVOKE_VAULT_SIGNED always emitted
        let uses_grant_state = true; // META_GRANT_* & OP_READ_BOUND_PARAM always emitted
        let mut uses_dutch_bounty = false;

        // Exercise META_GRANT_* (`8..=14`).
        match choices.below(7) {
            0 => {
                let _ = b.grant_owner();
            }
            1 => {
                let _ = b.grant_delegate();
            }
            2 => {
                let _ = b.grant_caller();
            }
            3 => {
                let _ = b.grant_ready_slot();
            }
            4 => {
                let _ = b.grant_expiry_ts();
            }
            5 => {
                let _ = b.grant_runs_used();
            }
            _ => {
                let _ = b.grant_max_runs();
            }
        }

        // Exercise OP_READ_BOUND_PARAM (scalar & bytes, static & dyn).
        let bp_amount = b.read_bound_param_scalar(READ_U64, 0);
        if choices.below(2) == 0 {
            let dyn_off = b.const_u64((choices.below(32) * 8) as u64);
            let _ = b.read_bound_param_scalar_dyn(READ_U32, dyn_off);
        }
        if choices.below(2) == 0 {
            let _ = b.read_bound_param_bytes(8, 16);
        }

        // Exercise branchless OP_CLOCK + OP_SELECT + OP_READ/WRITE_GRANT_STATE (no clock branch!).
        if choices.below(3) != 0 {
            let now = b.clock(CLOCK_UNIX_TIMESTAMP);
            let win_start = b.read_grant_state(READ_I64, 0);
            let spent = b.read_grant_state(READ_U64, 8);
            let elapsed = b.alu64(ALU64_SUB_I64, now, win_start);
            let is_new = b.cmp64_imm(CMP_GTE | CMP_FLAG_SIGNED, elapsed, 86_400);
            let zero = b.const_u64(0);
            let eff_spent = b.select(BANK_W64, is_new, zero, spent);
            let next_spent = b.alu64(ALU64_ADD_U64, eff_spent, bp_amount);
            let next_win = b.select(BANK_W64, is_new, now, win_start);
            let cap = b.const_u64(1_000_000);
            let within = b.cmp64(CMP_LTE, next_spent, cap);
            b.require(within);
            b.write_grant_state(READ_I64, 0, next_win);
            b.write_grant_state(READ_U64, 8, next_spent);
        }

        // Exercise OP_DUTCH_BOUNTY (both grant ready_slot and explicit reg modes).
        let cpi_amt = if choices.below(2) == 0 {
            let min_b = b.const_u64(100);
            let max_b = b.const_u64(1_000);
            let dur = b.const_u64(50);
            let explicit = if choices.below(2) == 0 {
                None
            } else {
                Some(b.const_u64(10))
            };
            uses_dutch_bounty = true;
            b.dutch_bounty(min_b, max_b, dur, explicit)
        } else {
            bp_amount
        };

        // Guard group if forwarding group on vault-signed CPI.
        let cpi_vault_flags = if (vault_flags & ACCOUNT_WRITABLE) != 0 {
            ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE
        } else {
            ACCOUNT_VAULT_SIGNER
        };
        let disc = b.blob(&[2, 0, 0, 0]);
        let cpi = if use_group {
            b.guard_signer_group(0, 0, vault, 1 << dest);
            b.cpi_with_group(
                prog,
                &[(vault, cpi_vault_flags), (dest, ACCOUNT_WRITABLE)],
                &[
                    Segment::Literal(disc),
                    Segment::Register(DATA_REG_U64, cpi_amt),
                ],
                0,
            )
        } else {
            b.cpi(
                prog,
                &[(vault, cpi_vault_flags), (dest, ACCOUNT_WRITABLE)],
                &[
                    Segment::Literal(disc),
                    Segment::Register(DATA_REG_U64, cpi_amt),
                ],
            )
        };
        let cond = if choices.below(3) == 0 {
            Some(b.const_bool(true))
        } else {
            None
        };
        b.invoke_vault_signed(cpi, cond);

        let bytes = b.build().expect("generated vault program builds");
        Self {
            bytes,
            fixed_accounts: 3,
            account_groups,
            uses_vault_signing,
            uses_grant_state,
            uses_dutch_bounty,
        }
    }
}

/// Proptest strategy producing valid-by-construction `CAP_VAULT_ELIGIBLE` policy-vault programs.
pub fn any_vault_policy_program() -> impl Strategy<Value = GeneratedVaultProgram> {
    prop::collection::vec(any::<u32>(), 8..48)
        .prop_map(|choices| GeneratedVaultProgram::from_choices(&choices))
}
