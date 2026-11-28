//! An independent reference interpreter of the `BVM2` wire format.
//!
//! Predicts the cross-program invocations, `OP_EMIT` payloads, return data, and exact failures of a
//! run from `ProgramView` + `Accounts` + `RunContext`. Values that depend on external state (CPI
//! return data, account data after a CPI, syscalls like `SHA256`/`VERIFY_MERKLE`/`DERIVE_PDA`,
//! introspection) are tracked as `Val::Opaque`.

use ballista_common::kernel::{compute_dutch_bounty, instruction_word_len};
use ballista_common::template::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedCpi {
    pub program: [u8; 32],
    pub accounts: Vec<ExpectedMeta>,
    pub data: CpiData,
    pub row_program: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedMeta {
    pub address: [u8; 32],
    pub signer: bool,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CpiData {
    Concrete(Vec<u8>),
    Opaque,
}

#[derive(Clone, Debug)]
pub enum Prediction {
    Calls {
        cpis: Vec<ExpectedCpi>,
        emits: Vec<CpiData>,
        return_data: CpiData,
        sets_return_data: bool,
        loop_passes: usize,
        exact: bool,
        group_values: usize,
    },
    Indeterminate(&'static str),
    Fails(Failure),
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub reason: &'static str,
    pub kind: u32,
    pub context: usize,
    pub exact: bool,
    pub group_values: usize,
}

const INVALID_RUNTIME_ACCOUNT: u32 = 6011;
const INVALID_BOOL_DATA: u32 = 6015;
const ARITHMETIC_OVERFLOW: u32 = 6016;
const DIVISION_BY_ZERO: u32 = 6017;
const REQUIREMENT_FAILED: u32 = 6018;
const ACCOUNT_CONSTRAINT_FAILED: u32 = 6023;
const CPI_ACCOUNT_LIMIT_EXCEEDED: u32 = 6024;
const LOOP_COUNT_EXCEEDED: u32 = 6025;
const BYTES_OUT_OF_RANGE: u32 = 6027;
const WRITABLE_ACCOUNT_BYTES_READ: u32 = 6028;
const STRICT_READONLY_VIOLATION: u32 = 6029;
const SIGNER_GROUP_VIOLATION: u32 = 6030;
const GRANT_REQUIRED: u32 = 6045;
const INVALID_DUTCH_BOUNTY: u32 = 6050;

fn fails(reason: &'static str, kind: u32) -> Prediction {
    Prediction::Fails(Failure {
        reason,
        kind,
        context: usize::MAX,
        exact: false,
        group_values: 0,
    })
}

fn fails_at(reason: &'static str, kind: u32, context: usize) -> Prediction {
    Prediction::Fails(Failure {
        reason,
        kind,
        context,
        exact: false,
        group_values: 0,
    })
}

pub trait Accounts {
    fn key(&self, index: usize) -> Option<[u8; 32]>;
    fn owner(&self, index: usize) -> Option<[u8; 32]>;
    fn lamports(&self, index: usize) -> Option<u64>;
    fn data(&self, index: usize) -> Option<&[u8]>;
    fn is_signer(&self, index: usize) -> Option<bool>;
    fn is_writable(&self, index: usize) -> Option<bool>;
    fn executable(&self, index: usize) -> Option<bool>;
    fn count(&self) -> usize;
}

#[derive(Clone, Debug, PartialEq)]
enum Val {
    Unset,
    Opaque,
    Bool(bool),
    U64(u64),
    I64(i64),
    U128(u128),
    I128(i128),
    Pubkey([u8; 32]),
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug)]
pub enum InputVal {
    Bool(bool),
    U64(u64),
    I64(i64),
    U128(u128),
    Pubkey([u8; 32]),
    Bytes(Vec<u8>),
}

impl InputVal {
    fn to_val(&self) -> Val {
        match self {
            InputVal::Bool(v) => Val::Bool(*v),
            InputVal::U64(v) => Val::U64(*v),
            InputVal::I64(v) => Val::I64(*v),
            InputVal::U128(v) => Val::U128(*v),
            InputVal::Pubkey(v) => Val::Pubkey(*v),
            InputVal::Bytes(v) => Val::Bytes(v.clone()),
        }
    }
}

pub struct RunContext<'a> {
    pub inputs: &'a [InputVal],
    pub iterations: usize,
    pub group_lengths: &'a [u8],
    pub clock_slot: u64,
    pub clock_timestamp: i64,
    pub clock_epoch: u64,
    pub template_address: Option<[u8; 32]>,
}

struct RegFile {
    w64: Vec<Val>,
    w128: Vec<Val>,
    pk: Vec<Val>,
    bytes: Vec<Val>,
}

impl RegFile {
    fn new(header: &ProgramHeader) -> Self {
        Self {
            w64: vec![Val::Unset; header.regs_w64()],
            w128: vec![Val::Unset; header.regs_w128()],
            pk: vec![Val::Unset; header.regs_pk()],
            bytes: vec![Val::Unset; header.regs_bytes()],
        }
    }

    fn bank(&self, bank: u8) -> &[Val] {
        match bank {
            BANK_W64 => &self.w64,
            BANK_W128 => &self.w128,
            BANK_PK => &self.pk,
            BANK_BYTES => &self.bytes,
            _ => &[],
        }
    }

    fn bank_mut(&mut self, bank: u8) -> &mut [Val] {
        match bank {
            BANK_W64 => &mut self.w64,
            BANK_W128 => &mut self.w128,
            BANK_PK => &mut self.pk,
            BANK_BYTES => &mut self.bytes,
            _ => &mut [],
        }
    }

    fn clear_scratch(&mut self, header: &ProgramHeader) {
        for v in self.w64.iter_mut().skip(header.carry_limit_w64()) {
            *v = Val::Unset;
        }
        for v in self.w128.iter_mut().skip(header.carry_limit_w128()) {
            *v = Val::Unset;
        }
        for v in self.pk.iter_mut().skip(header.carry_limit_pk()) {
            *v = Val::Unset;
        }
        for v in self.bytes.iter_mut().skip(header.carry_limit_bytes()) {
            *v = Val::Unset;
        }
    }
}

struct Model<'a, A: Accounts> {
    program: &'a ProgramView<'a>,
    accounts: &'a A,
    inputs: &'a [InputVal],
    iterations: usize,
    group_lengths: &'a [u8],
    clock_slot: u64,
    clock_timestamp: i64,
    clock_epoch: u64,
    template_address: Option<[u8; 32]>,
    strict_ro_addrs: Vec<[u8; 32]>,
    mutated: bool,
    uncertain: bool,
    group_values: usize,
    cpis: Vec<ExpectedCpi>,
    emits: Vec<CpiData>,
    return_data: CpiData,
    sets_return_data: bool,
    loop_passes: usize,
}

pub fn predict<A: Accounts>(
    program: &ProgramView,
    accounts: &A,
    context: &RunContext,
) -> Prediction {
    let mut strict_ro_addrs = Vec::new();
    let fixed = program.header.fixed_account_count();
    let stride = program.header.batch_stride();
    for i in 0..fixed {
        if program.accounts[i].flags & ACCOUNT_STRICT_READONLY != 0 {
            if let Some(k) = accounts.key(i) {
                strict_ro_addrs.push(k);
            }
        }
    }
    for row in 0..context.iterations {
        for j in 0..stride {
            if program.accounts[fixed + j].flags & ACCOUNT_STRICT_READONLY != 0 {
                if let Some(k) = accounts.key(fixed + row * stride + j) {
                    strict_ro_addrs.push(k);
                }
            }
        }
    }

    let mut model = Model {
        program,
        accounts,
        inputs: context.inputs,
        iterations: context.iterations,
        group_lengths: context.group_lengths,
        clock_slot: context.clock_slot,
        clock_timestamp: context.clock_timestamp,
        clock_epoch: context.clock_epoch,
        template_address: context.template_address,
        strict_ro_addrs,
        mutated: false,
        uncertain: false,
        group_values: 0,
        cpis: Vec::new(),
        emits: Vec::new(),
        return_data: CpiData::Concrete(Vec::new()),
        sets_return_data: false,
        loop_passes: 0,
    };
    let mut regs = RegFile::new(program.header);
    match model.exec_range(&mut regs, 0, program.code.len(), None) {
        Ok(FlowCtrl::Continue) => Prediction::Calls {
            cpis: model.cpis,
            emits: model.emits,
            return_data: model.return_data,
            sets_return_data: model.sets_return_data,
            loop_passes: model.loop_passes,
            exact: !model.uncertain,
            group_values: model.group_values,
        },
        Ok(FlowCtrl::Break) => Prediction::Indeterminate("break outside loop"),
        Err(stop) => stop,
    }
}

enum FlowCtrl {
    Continue,
    Break,
}

type Flow = Result<FlowCtrl, Prediction>;

impl<A: Accounts> Model<'_, A> {
    fn word(&self, pc: usize) -> u32 {
        u32::from_le_bytes(self.program.code[pc])
    }

    fn locate(&self, stop: Prediction, pc: usize) -> Prediction {
        match stop {
            Prediction::Fails(mut f) => {
                if f.context == usize::MAX {
                    f.context = pc;
                }
                f.exact = !self.uncertain;
                f.group_values = self.group_values;
                Prediction::Fails(f)
            }
            other => other,
        }
    }

    fn exec_range(
        &mut self,
        regs: &mut RegFile,
        start: usize,
        end: usize,
        loop_ctx: Option<(usize, usize)>,
    ) -> Flow {
        let mut pc = start;
        while pc < end {
            let w0 = self.word(pc);
            let wlen = instruction_word_len(w0)
                .ok_or(Prediction::Indeterminate("unknown word len"))?;
            let (op, f1, f2, f3) = unpack_b4(w0);
            match op {
                OP_IF => {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    match &regs.w64[f1 as usize] {
                        Val::Bool(true) => {
                            pc += 1;
                            continue;
                        }
                        Val::Bool(false) => {
                            pc += skip;
                            continue;
                        }
                        Val::Opaque => return Err(Prediction::Indeterminate("if cond opaque")),
                        _ => return Err(Prediction::Indeterminate("if cond non-bool")),
                    }
                }
                OP_ELSE => {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    pc += skip;
                    continue;
                }
                OP_ENDIF => {
                    pc += 1;
                    continue;
                }
                OP_FOREACH => {
                    let body_words = u16::from_le_bytes([f2, f3]) as usize;
                    let body_start = pc + 1;
                    let body_end = body_start + body_words;
                    regs.clear_scratch(self.program.header);
                    for pass in 0..self.iterations {
                        let row_base = self.program.header.fixed_account_count()
                            + pass * self.program.header.batch_stride();
                        regs.clear_scratch(self.program.header);
                        let ctrl = self.exec_range(regs, body_start, body_end, Some((pass, row_base)))?;
                        self.loop_passes += 1;
                        if matches!(ctrl, FlowCtrl::Break) {
                            break;
                        }
                    }
                    regs.clear_scratch(self.program.header);
                    pc = body_end;
                    continue;
                }
                OP_REPEAT => {
                    let w1 = self.word(pc + 1);
                    let (b0, b1, _, _) = unpack_b4(w1);
                    let body_words = u16::from_le_bytes([b0, b1]) as usize;
                    let body_start = pc + 2;
                    let body_end = body_start + body_words;
                    let max_passes = f2 as usize;
                    let count = match &regs.w64[f1 as usize] {
                        Val::U64(c) => *c as usize,
                        Val::Opaque => return Err(Prediction::Indeterminate("repeat count opaque")),
                        _ => return Err(Prediction::Indeterminate("repeat count non-u64")),
                    };
                    if count > max_passes {
                        return Err(self.locate(fails("repeat count exceeds max", LOOP_COUNT_EXCEEDED), pc));
                    }
                    regs.clear_scratch(self.program.header);
                    for pass in 0..count {
                        regs.clear_scratch(self.program.header);
                        let ctrl = self.exec_range(regs, body_start, body_end, Some((pass, usize::MAX / 2)))?;
                        self.loop_passes += 1;
                        if matches!(ctrl, FlowCtrl::Break) {
                            break;
                        }
                    }
                    regs.clear_scratch(self.program.header);
                    pc = body_end;
                    continue;
                }
                OP_BREAK_IF => match &regs.w64[f1 as usize] {
                    Val::Bool(true) => return Ok(FlowCtrl::Break),
                    Val::Bool(false) => {
                        pc += 1;
                        continue;
                    }
                    Val::Opaque => return Err(Prediction::Indeterminate("break_if opaque")),
                    _ => return Err(Prediction::Indeterminate("break_if non-bool")),
                },
                _ => {
                    if op == OP_INVOKE || op == OP_INVOKE_VAULT_SIGNED {
                        self.uncertain = true;
                    }
                    self.step(regs, pc, w0, wlen, loop_ctx)
                        .map_err(|stop| self.locate(stop, pc))?;
                    pc += wlen;
                }
            }
        }
        Ok(FlowCtrl::Continue)
    }

    fn set_val(&mut self, regs: &mut RegFile, bank: u8, dst: u8, val: Val) {
        if matches!(val, Val::Opaque) {
            self.uncertain = true;
        }
        regs.bank_mut(bank)[dst as usize] = val;
    }

    fn step(
        &mut self,
        regs: &mut RegFile,
        pc: usize,
        w0: u32,
        wlen: usize,
        loop_ctx: Option<(usize, usize)>,
    ) -> Result<(), Prediction> {
        let (op, f1, f2, f3) = unpack_b4(w0);
        let w1 = if wlen >= 2 { self.word(pc + 1) } else { 0 };
        let w2 = if wlen >= 3 { self.word(pc + 2) } else { 0 };

        match op {
            OP_LOAD_INPUT => {
                let idx = if f2 & ITERATION_INPUT_BIT == 0 {
                    f2 as usize
                } else {
                    let (pass, _) = loop_ctx.ok_or(Prediction::Indeterminate("row input outside loop"))?;
                    self.program.header.fixed_input_count()
                        + pass * self.program.header.row_input_count()
                        + (f2 & !ITERATION_INPUT_BIT) as usize
                };
                let desc = self.program.inputs[if f2 & ITERATION_INPUT_BIT == 0 {
                    f2 as usize
                } else {
                    self.program.header.fixed_input_count() + (f2 & !ITERATION_INPUT_BIT) as usize
                }];
                let bank = input_type_reg_type(desc.input_type)
                    .ok_or(Prediction::Indeterminate("bad input type"))?
                    .bank();
                let val = self.inputs.get(idx).map(InputVal::to_val).unwrap_or(Val::Opaque);
                self.set_val(regs, bank, f1, val);
            }
            OP_CONST => match f1 {
                CONST_BOOL => self.set_val(regs, BANK_W64, f2, Val::Bool(f3 != 0)),
                CONST_U64 => self.set_val(regs, BANK_W64, f2, Val::U64(self.program.consts_u64[f3 as usize].value())),
                CONST_I64 => self.set_val(regs, BANK_W64, f2, Val::I64(self.program.consts_u64[f3 as usize].value() as i64)),
                CONST_PUBKEY => self.set_val(regs, BANK_PK, f2, Val::Pubkey(self.program.pubkeys[f3 as usize].bytes)),
                CONST_U128 | CONST_I128 | CONST_BYTES => {
                    let (o0, o1, l0, l1) = unpack_b4(w1);
                    let off = u16::from_le_bytes([o0, o1]) as usize;
                    let len = u16::from_le_bytes([l0, l1]) as usize;
                    let slice = &self.program.blob[off..off + len];
                    match f1 {
                        CONST_U128 => self.set_val(regs, BANK_W128, f2, Val::U128(u128::from_le_bytes(slice.try_into().unwrap()))),
                        CONST_I128 => self.set_val(regs, BANK_W128, f2, Val::I128(i128::from_le_bytes(slice.try_into().unwrap()))),
                        _ => self.set_val(regs, BANK_BYTES, f2, Val::Bytes(slice.to_vec())),
                    }
                }
                _ => return Err(Prediction::Indeterminate("unknown const kind")),
            },
            OP_MOVE => {
                let v = regs.bank(f1)[f3 as usize].clone();
                self.set_val(regs, f1, f2, v);
            }
            OP_ALU_64 => {
                let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
                let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
                let op_sub = sub & ALU_SUB_MASK;
                let v = self.exec_alu64(regs, op_sub, a_reg, b_reg, imm, w1)?;
                self.set_val(regs, BANK_W64, dst, v);
            }
            OP_ALU_128 => {
                let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
                let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
                let op_sub = sub & ALU_SUB_MASK;
                let (bank, v) = self.exec_alu128(regs, op_sub, a_reg, b_reg, imm, w1)?;
                self.set_val(regs, bank, dst, v);
            }
            OP_MUL_DIV => {
                let (b_reg, c_reg, _, _) = unpack_b4(w1);
                let round_up = (f1 & MUL_DIV_FLAG_ROUND_UP) != 0;
                let is_u128 = (f1 & MUL_DIV_FLAG_IS_U128) != 0;
                if is_u128 {
                    let v = self.exec_mul_div_u128(&regs.w128[f3 as usize], &regs.w128[b_reg as usize], &regs.w128[c_reg as usize], round_up)?;
                    self.set_val(regs, BANK_W128, f2, v);
                } else {
                    let v = self.exec_mul_div_u64(&regs.w64[f3 as usize], &regs.w64[b_reg as usize], &regs.w64[c_reg as usize], round_up)?;
                    self.set_val(regs, BANK_W64, f2, v);
                }
            }
            OP_POW10 => match &regs.w64[f3 as usize] {
                Val::Opaque => {
                    let bank = if f1 == POW10_FLAG_U64 { BANK_W64 } else { BANK_W128 };
                    self.set_val(regs, bank, f2, Val::Opaque);
                }
                Val::U64(exp) => {
                    if f1 == POW10_FLAG_U64 {
                        if *exp > 19 {
                            return Err(fails("pow10 u64 overflow", ARITHMETIC_OVERFLOW));
                        }
                        self.set_val(regs, BANK_W64, f2, Val::U64(10u64.pow(*exp as u32)));
                    } else {
                        if *exp > 38 {
                            return Err(fails("pow10 u128 overflow", ARITHMETIC_OVERFLOW));
                        }
                        self.set_val(regs, BANK_W128, f2, Val::U128(10u128.pow(*exp as u32)));
                    }
                }
                _ => return Err(Prediction::Indeterminate("pow10 type")),
            },
            OP_SIGNED_DELTA => {
                let (_, dst, after_r, before_r, mode) = unpack_r3(w0);
                let (bank, v) = self.exec_signed_delta(regs, mode, after_r, before_r)?;
                self.set_val(regs, bank, dst, v);
            }
            OP_CMP_64 => {
                let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
                let v = self.exec_cmp64(regs, sub, a_reg, b_reg, w1)?;
                self.set_val(regs, BANK_W64, dst, v);
            }
            OP_CMP_128 => {
                let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
                let v = self.exec_cmp128(regs, sub, a_reg, b_reg, w1)?;
                self.set_val(regs, BANK_W64, dst, v);
            }
            OP_EQ_FIXED => {
                let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
                let is_bytes = (sub & EQ_FIXED_FLAG_BYTES) != 0;
                let is_ne = (sub & EQ_FIXED_FLAG_NE) != 0;
                let (l, r) = if is_bytes {
                    (&regs.bytes[a_reg as usize], &regs.bytes[b_reg as usize])
                } else {
                    (&regs.pk[a_reg as usize], &regs.pk[b_reg as usize])
                };
                let val = if matches!(l, Val::Opaque) || matches!(r, Val::Opaque) {
                    Val::Opaque
                } else {
                    let eq = l == r;
                    Val::Bool(if is_ne { !eq } else { eq })
                };
                self.set_val(regs, BANK_W64, dst, val);
            }
            OP_SELECT => {
                let (t_reg, f_reg, _, _) = unpack_b4(w1);
                let v = match &regs.w64[f3 as usize] {
                    Val::Bool(true) => regs.bank(f1)[t_reg as usize].clone(),
                    Val::Bool(false) => regs.bank(f1)[f_reg as usize].clone(),
                    Val::Opaque => Val::Opaque,
                    _ => return Err(Prediction::Indeterminate("select cond")),
                };
                self.set_val(regs, f1, f2, v);
            }
            OP_REQUIRE => match &regs.w64[f1 as usize] {
                Val::Bool(true) => {}
                Val::Bool(false) => return Err(fails("require false", REQUIREMENT_FAILED)),
                Val::Opaque => return Err(Prediction::Indeterminate("require opaque")),
                _ => return Err(Prediction::Indeterminate("require non-bool")),
            },
            OP_ACCOUNT_META => {
                let (bank, v) = self.exec_account_meta(f1, f3, loop_ctx)?;
                self.set_val(regs, bank, f2, v);
            }
            OP_READ_ACCOUNT => {
                let (bank, v) = self.exec_read_account(regs, f1, f3, w1, loop_ctx)?;
                self.set_val(regs, bank, f2, v);
            }
            OP_REVALIDATE_ACCOUNT => {
                self.exec_revalidate(f1, loop_ctx)?;
            }
            OP_READ_BYTES => {
                let (bank, v) = self.exec_read_bytes(regs, f1, f3, w1)?;
                self.set_val(regs, bank, f2, v);
            }
            OP_SLICE_BYTES => {
                let v = self.exec_slice_bytes(regs, f1, f3, w1)?;
                self.set_val(regs, BANK_BYTES, f2, v);
            }
            OP_BYTES_LEN => {
                let v = match &regs.bytes[f2 as usize] {
                    Val::Bytes(b) => Val::U64(b.len() as u64),
                    Val::Opaque => Val::Opaque,
                    _ => return Err(Prediction::Indeterminate("bytes_len type")),
                };
                self.set_val(regs, BANK_W64, f1, v);
            }
            OP_CAPTURE_RETURN_DATA => {
                self.set_val(regs, BANK_BYTES, f1, Val::Opaque);
            }
            OP_SHA256 => {
                self.set_val(regs, BANK_PK, f1, Val::Opaque);
            }
            OP_VERIFY_MERKLE => {
                self.set_val(regs, BANK_W64, f2, Val::Opaque);
            }
            OP_DERIVE_PDA | OP_CREATE_PDA => {
                self.set_val(regs, BANK_PK, f2, Val::Opaque);
            }
            OP_CLOCK => {
                let v = match f1 {
                    CLOCK_SLOT => Val::U64(self.clock_slot),
                    CLOCK_UNIX_TIMESTAMP => Val::I64(self.clock_timestamp),
                    CLOCK_EPOCH => Val::U64(self.clock_epoch),
                    _ => return Err(Prediction::Indeterminate("clock sub")),
                };
                self.set_val(regs, BANK_W64, f2, v);
            }
            OP_IX_META => {
                let bank = match f1 {
                    IX_META_PROGRAM | IX_META_ACCT_KEY => BANK_PK,
                    _ => BANK_W64,
                };
                self.set_val(regs, bank, f2, Val::Opaque);
            }
            OP_IX_READ => {
                let kind = f1 & READ_KIND_MASK;
                let bank = if kind == READ_BYTES {
                    BANK_BYTES
                } else {
                    read_scalar_spec(kind)
                        .ok_or(Prediction::Indeterminate("ix read kind"))?
                        .0
                        .bank()
                };
                self.set_val(regs, bank, f2, Val::Opaque);
            }
            OP_INVOKE => {
                self.exec_invoke(regs, f1, f2, loop_ctx)?;
            }
            OP_GUARD_SIGNER_GROUP => {
                let allowed_mask = (w1 as u64) | ((w2 as u64) << 32);
                self.exec_guard_signer_group(f1, f2, f3, allowed_mask, loop_ctx)?;
            }
            OP_EMIT => {
                let (s0, s1, _, _) = unpack_b4(w1);
                let seg_start = u16::from_le_bytes([s0, s1]) as usize;
                let segs = &self.program.data_segments[seg_start..seg_start + f2 as usize];
                let line = self.encode_segments(regs, segs)?;
                self.emits.push(line);
            }
            OP_SET_RETURN_DATA => {
                let (s0, s1, _, _) = unpack_b4(w1);
                let seg_start = u16::from_le_bytes([s0, s1]) as usize;
                let segs = &self.program.data_segments[seg_start..seg_start + f2 as usize];
                self.return_data = self.encode_segments(regs, segs)?;
                self.sets_return_data = true;
            }
            OP_INVOKE_VAULT_SIGNED | OP_READ_BOUND_PARAM | OP_READ_GRANT_STATE
            | OP_WRITE_GRANT_STATE => {
                return Err(fails("grant required", GRANT_REQUIRED));
            }
            OP_DUTCH_BOUNTY => {
                let explicit_ready = (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) != 0;
                if !explicit_ready {
                    return Err(fails("dutch bounty requires grant", GRANT_REQUIRED));
                }
                let (max_r, dur_r, ready_r, _) = unpack_b4(w1);
                let v = match (
                    &regs.w64[f3 as usize],
                    &regs.w64[max_r as usize],
                    &regs.w64[dur_r as usize],
                    &regs.w64[ready_r as usize],
                ) {
                    (Val::U64(min_b), Val::U64(max_b), Val::U64(dur), Val::U64(ready)) => {
                        let bounty =
                            compute_dutch_bounty(*min_b, *max_b, *ready, *dur, self.clock_slot)
                                .ok_or_else(|| fails("invalid dutch bounty", INVALID_DUTCH_BOUNTY))?;
                        Val::U64(bounty)
                    }
                    (a, b, c, d)
                        if matches!(a, Val::Opaque)
                            || matches!(b, Val::Opaque)
                            || matches!(c, Val::Opaque)
                            || matches!(d, Val::Opaque) =>
                    {
                        Val::Opaque
                    }
                    _ => return Err(Prediction::Indeterminate("dutch bounty type")),
                };
                self.set_val(regs, BANK_W64, f2, v);
            }
            _ => return Err(Prediction::Indeterminate("unknown opcode")),
        }
        Ok(())
    }

    fn resolve(&self, reference: u8, loop_ctx: Option<(usize, usize)>) -> Result<usize, Prediction> {
        if reference & ITERATION_ACCOUNT_BIT == 0 {
            Ok(reference as usize)
        } else {
            let (_, row_base) = loop_ctx.ok_or(Prediction::Indeterminate("row acct outside loop"))?;
            Ok(row_base + (reference & !ITERATION_ACCOUNT_BIT) as usize)
        }
    }

    fn group_ranges(&self) -> Vec<(usize, usize)> {
        let header = self.program.header;
        let mut start = header.fixed_account_count() + self.iterations * header.batch_stride();
        let mut ranges = Vec::new();
        for &len in self.group_lengths.iter().take(header.account_group_count()) {
            ranges.push((start, len as usize));
            start += len as usize;
        }
        ranges
    }

    fn exec_account_meta(
        &mut self,
        sub: u8,
        arg: u8,
        loop_ctx: Option<(usize, usize)>,
    ) -> Result<(u8, Val), Prediction> {
        match sub {
            META_LOOP_INDEX => {
                let (pass, _) = loop_ctx.ok_or(Prediction::Indeterminate("loop index"))?;
                Ok((BANK_W64, Val::U64(pass as u64)))
            }
            META_GROUP_LEN => {
                let (_, len) = self
                    .group_ranges()
                    .get(arg as usize)
                    .copied()
                    .ok_or(Prediction::Indeterminate("group len"))?;
                self.group_values += 1;
                Ok((BANK_W64, Val::U64(len as u64)))
            }
            META_KEY => {
                let idx = self.resolve(arg, loop_ctx)?;
                Ok((BANK_PK, self.accounts.key(idx).map(Val::Pubkey).unwrap_or(Val::Opaque)))
            }
            META_IS_WRITABLE => {
                let idx = self.resolve(arg, loop_ctx)?;
                Ok((BANK_W64, self.accounts.is_writable(idx).map(Val::Bool).unwrap_or(Val::Opaque)))
            }
            META_GRANT_OWNER..=META_GRANT_MAX_RUNS => {
                Err(fails("grant metadata requires grant", GRANT_REQUIRED))
            }
            _ => {
                if self.mutated {
                    let bank = if sub == META_OWNER { BANK_PK } else { BANK_W64 };
                    return Ok((bank, Val::Opaque));
                }
                let idx = self.resolve(arg, loop_ctx)?;
                if self.accounts.executable(idx) != Some(false) {
                    let bank = if sub == META_OWNER { BANK_PK } else { BANK_W64 };
                    return Ok((bank, Val::Opaque));
                }
                match sub {
                    META_OWNER => Ok((BANK_PK, self.accounts.owner(idx).map(Val::Pubkey).unwrap_or(Val::Opaque))),
                    META_LAMPORTS => Ok((BANK_W64, self.accounts.lamports(idx).map(Val::U64).unwrap_or(Val::Opaque))),
                    META_DATA_LEN => Ok((BANK_W64, self.accounts.data(idx).map(|d| Val::U64(d.len() as u64)).unwrap_or(Val::Opaque))),
                    META_IS_EMPTY => Ok((BANK_W64, self.accounts.data(idx).map(|d| Val::Bool(d.is_empty())).unwrap_or(Val::Opaque))),
                    _ => Err(Prediction::Indeterminate("meta sub")),
                }
            }
        }
    }

    fn exec_read_account(
        &self,
        regs: &RegFile,
        sub_flags: u8,
        acct_ref: u8,
        w1: u32,
        loop_ctx: Option<(usize, usize)>,
    ) -> Result<(u8, Val), Prediction> {
        let kind = sub_flags & READ_KIND_MASK;
        let bank = if kind == READ_BYTES {
            BANK_BYTES
        } else {
            read_scalar_spec(kind)
                .ok_or(Prediction::Indeterminate("read kind"))?
                .0
                .bank()
        };
        if self.mutated {
            return Ok((bank, Val::Opaque));
        }
        let (b0, b1, b2, b3) = unpack_b4(w1);
        let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
            match &regs.w64[b0 as usize] {
                Val::U64(v) => *v as usize,
                Val::Opaque => return Ok((bank, Val::Opaque)),
                _ => return Err(Prediction::Indeterminate("dyn off type")),
            }
        } else {
            u16::from_le_bytes([b0, b1]) as usize
        };
        let idx = self.resolve(acct_ref, loop_ctx)?;
        if kind == READ_BYTES {
            let constraint = self
                .program
                .account_constraint(acct_ref, loop_ctx.is_some())
                .ok_or(Prediction::Indeterminate("constraint"))?;
            let safe = (constraint.flags & ACCOUNT_STRICT_READONLY) != 0
                || (self.program.cpis.is_empty()
                    && (constraint.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) == 0);
            if !safe {
                return Err(fails("bytes read on non-strict-readonly", WRITABLE_ACCOUNT_BYTES_READ));
            }
            if self.accounts.executable(idx) != Some(false) {
                return Ok((BANK_BYTES, Val::Opaque));
            }
            let Some(data) = self.accounts.data(idx) else { return Ok((BANK_BYTES, Val::Opaque)) };
            let len = if (sub_flags & READ_FLAG_DYN_LEN) != 0 {
                match &regs.w64[b2 as usize] {
                    Val::U64(v) => {
                        let l = *v as usize;
                        if l == 0 || l > MAX_RETURN_DATA_LEN {
                            return Err(fails("dyn bytes read len", INVALID_RUNTIME_ACCOUNT));
                        }
                        l
                    }
                    Val::Opaque => return Ok((BANK_BYTES, Val::Opaque)),
                    _ => return Err(Prediction::Indeterminate("dyn len type")),
                }
            } else {
                u16::from_le_bytes([b2, b3]) as usize
            };
            let slice = offset
                .checked_add(len)
                .and_then(|end| data.get(offset..end))
                .ok_or_else(|| fails("account bytes oob", INVALID_RUNTIME_ACCOUNT))?;
            return Ok((BANK_BYTES, Val::Bytes(slice.to_vec())));
        }
        if self.accounts.executable(idx) != Some(false) {
            return Ok((bank, Val::Opaque));
        }
        let Some(data) = self.accounts.data(idx) else { return Ok((bank, Val::Opaque)) };
        let val = decode_scalar(kind, data, offset, INVALID_RUNTIME_ACCOUNT)?;
        Ok((bank, val))
    }

    fn exec_revalidate(&self, acct_ref: u8, loop_ctx: Option<(usize, usize)>) -> Result<(), Prediction> {
        if self.mutated {
            return Err(Prediction::Indeterminate("revalidate after cpi"));
        }
        let idx = self.resolve(acct_ref, loop_ctx)?;
        if self.accounts.executable(idx) != Some(false) {
            return Ok(());
        }
        let constraint = self
            .program
            .account_constraint(acct_ref, loop_ctx.is_some())
            .ok_or(Prediction::Indeterminate("revalidate constraint"))?;
        let (Some(key), Some(owner), Some(data)) = (
            self.accounts.key(idx),
            self.accounts.owner(idx),
            self.accounts.data(idx),
        ) else {
            return Err(Prediction::Indeterminate("revalidate unknown acct"));
        };
        if constraint.address_index != NO_INDEX
            && self.program.pubkeys[constraint.address_index as usize].bytes != key
        {
            return Err(fails_at("revalidate addr", ACCOUNT_CONSTRAINT_FAILED, idx));
        }
        if constraint.owner_a_index != NO_INDEX {
            let a = self.program.pubkeys[constraint.owner_a_index as usize].bytes;
            let b_ok = constraint.owner_b_index != NO_INDEX
                && self.program.pubkeys[constraint.owner_b_index as usize].bytes == owner;
            if owner != a && !b_ok {
                return Err(fails_at("revalidate owner", ACCOUNT_CONSTRAINT_FAILED, idx));
            }
        }
        if data.len() < constraint.min_data_len() {
            return Err(fails_at("revalidate len", ACCOUNT_CONSTRAINT_FAILED, idx));
        }
        if constraint.disc_len() > 0 {
            let expected = &self.program.blob
                [constraint.disc_blob_offset()..constraint.disc_blob_offset() + constraint.disc_len()];
            let actual = data.get(constraint.disc_offset()..constraint.disc_offset() + constraint.disc_len());
            if actual != Some(expected) {
                return Err(fails_at("revalidate disc", ACCOUNT_CONSTRAINT_FAILED, idx));
            }
        }
        Ok(())
    }

    fn exec_read_bytes(
        &self,
        regs: &RegFile,
        sub_flags: u8,
        src_reg: u8,
        w1: u32,
    ) -> Result<(u8, Val), Prediction> {
        let kind = sub_flags & READ_KIND_MASK;
        let bank = read_scalar_spec(kind)
            .ok_or(Prediction::Indeterminate("read_bytes kind"))?
            .0
            .bank();
        let (b0, b1, _, _) = unpack_b4(w1);
        let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
            match &regs.w64[b0 as usize] {
                Val::U64(v) => *v as usize,
                Val::Opaque => return Ok((bank, Val::Opaque)),
                _ => return Err(Prediction::Indeterminate("read_bytes off type")),
            }
        } else {
            u16::from_le_bytes([b0, b1]) as usize
        };
        let Val::Bytes(data) = &regs.bytes[src_reg as usize] else {
            return Ok((bank, Val::Opaque));
        };
        let val = decode_scalar(kind, data, offset, BYTES_OUT_OF_RANGE)?;
        Ok((bank, val))
    }

    fn exec_slice_bytes(
        &self,
        regs: &RegFile,
        flags: u8,
        src_reg: u8,
        w1: u32,
    ) -> Result<Val, Prediction> {
        let (b0, b1, b2, b3) = unpack_b4(w1);
        let offset = if (flags & SLICE_FLAG_DYN_OFFSET) != 0 {
            match &regs.w64[b0 as usize] {
                Val::U64(v) => *v as usize,
                Val::Opaque => return Ok(Val::Opaque),
                _ => return Err(Prediction::Indeterminate("slice off type")),
            }
        } else {
            u16::from_le_bytes([b0, b1]) as usize
        };
        let len = if (flags & SLICE_FLAG_DYN_LEN) != 0 {
            match &regs.w64[b2 as usize] {
                Val::U64(v) => {
                    let l = *v as usize;
                    if l > MAX_RETURN_DATA_LEN {
                        return Err(fails("slice len > max", BYTES_OUT_OF_RANGE));
                    }
                    l
                }
                Val::Opaque => return Ok(Val::Opaque),
                _ => return Err(Prediction::Indeterminate("slice len type")),
            }
        } else {
            u16::from_le_bytes([b2, b3]) as usize
        };
        let Val::Bytes(data) = &regs.bytes[src_reg as usize] else {
            return Ok(Val::Opaque);
        };
        let slice = offset
            .checked_add(len)
            .and_then(|end| data.get(offset..end))
            .ok_or_else(|| fails("slice oob", BYTES_OUT_OF_RANGE))?;
        Ok(Val::Bytes(slice.to_vec()))
    }

    fn exec_alu64(
        &self,
        regs: &RegFile,
        sub: u8,
        a_reg: u8,
        b_reg: u8,
        imm: bool,
        w1: u32,
    ) -> Result<Val, Prediction> {
        let a = &regs.w64[a_reg as usize];
        if matches!(a, Val::Opaque) {
            return Ok(Val::Opaque);
        }
        match sub {
            ALU64_BOOL_NOT => match a {
                Val::Bool(v) => Ok(Val::Bool(!v)),
                _ => Err(Prediction::Indeterminate("not type")),
            },
            ALU64_CAST_U64_TO_I64 => match a {
                Val::U64(v) => i64::try_from(*v)
                    .map(Val::I64)
                    .map_err(|_| fails("u64->i64 overflow", ARITHMETIC_OVERFLOW)),
                _ => Err(Prediction::Indeterminate("cast type")),
            },
            ALU64_CAST_I64_TO_U64 => match a {
                Val::I64(v) => u64::try_from(*v)
                    .map(Val::U64)
                    .map_err(|_| fails("i64->u64 overflow", ARITHMETIC_OVERFLOW)),
                _ => Err(Prediction::Indeterminate("cast type")),
            },
            ALU64_NEG_I64 => match a {
                Val::I64(v) => v
                    .checked_neg()
                    .map(Val::I64)
                    .ok_or_else(|| fails("neg i64 overflow", ARITHMETIC_OVERFLOW)),
                _ => Err(Prediction::Indeterminate("neg type")),
            },
            ALU64_ABS_I64 => match a {
                Val::I64(v) => Ok(Val::U64(v.unsigned_abs())),
                _ => Err(Prediction::Indeterminate("abs type")),
            },
            ALU64_BOOL_AND | ALU64_BOOL_OR => {
                let b = &regs.w64[b_reg as usize];
                if matches!(b, Val::Opaque) {
                    return Ok(Val::Opaque);
                }
                match (a, b) {
                    (Val::Bool(l), Val::Bool(r)) => Ok(Val::Bool(if sub == ALU64_BOOL_AND { *l && *r } else { *l || *r })),
                    _ => Err(Prediction::Indeterminate("bool op type")),
                }
            }
            ALU64_ADD_U64..=ALU64_BIT_XOR_U64 => {
                let Val::U64(l) = *a else { return Err(Prediction::Indeterminate("u64 lhs")) };
                let r = if imm {
                    w1 as u64
                } else {
                    match regs.w64[b_reg as usize] {
                        Val::U64(v) => v,
                        Val::Opaque => return Ok(Val::Opaque),
                        _ => return Err(Prediction::Indeterminate("u64 rhs")),
                    }
                };
                let res = match sub {
                    ALU64_ADD_U64 => l.checked_add(r).ok_or_else(|| fails("add u64", ARITHMETIC_OVERFLOW))?,
                    ALU64_SUB_U64 => l.checked_sub(r).ok_or_else(|| fails("sub u64", ARITHMETIC_OVERFLOW))?,
                    ALU64_MUL_U64 => l.checked_mul(r).ok_or_else(|| fails("mul u64", ARITHMETIC_OVERFLOW))?,
                    ALU64_DIV_U64 => l.checked_div(r).ok_or_else(|| fails("div u64", DIVISION_BY_ZERO))?,
                    ALU64_REM_U64 => l.checked_rem(r).ok_or_else(|| fails("rem u64", DIVISION_BY_ZERO))?,
                    ALU64_MIN_U64 => l.min(r),
                    ALU64_MAX_U64 => l.max(r),
                    ALU64_SHL_U64 => shift_left_u64(l, r)?,
                    ALU64_SHR_U64 => if r >= 64 { 0 } else { l >> r },
                    ALU64_BIT_AND_U64 => l & r,
                    ALU64_BIT_OR_U64 => l | r,
                    ALU64_BIT_XOR_U64 => l ^ r,
                    _ => unreachable!(),
                };
                Ok(Val::U64(res))
            }
            ALU64_ADD_I64..=ALU64_MAX_I64 => {
                let Val::I64(l) = *a else { return Err(Prediction::Indeterminate("i64 lhs")) };
                let r = if imm {
                    (w1 as i32) as i64
                } else {
                    match regs.w64[b_reg as usize] {
                        Val::I64(v) => v,
                        Val::Opaque => return Ok(Val::Opaque),
                        _ => return Err(Prediction::Indeterminate("i64 rhs")),
                    }
                };
                let res = match sub {
                    ALU64_ADD_I64 => l.checked_add(r).ok_or_else(|| fails("add i64", ARITHMETIC_OVERFLOW))?,
                    ALU64_SUB_I64 => l.checked_sub(r).ok_or_else(|| fails("sub i64", ARITHMETIC_OVERFLOW))?,
                    ALU64_MUL_I64 => l.checked_mul(r).ok_or_else(|| fails("mul i64", ARITHMETIC_OVERFLOW))?,
                    ALU64_DIV_I64 => {
                        if r == 0 { return Err(fails("div i64 by zero", DIVISION_BY_ZERO)); }
                        l.checked_div(r).ok_or_else(|| fails("div i64 overflow", ARITHMETIC_OVERFLOW))?
                    }
                    ALU64_REM_I64 => {
                        if r == 0 { return Err(fails("rem i64 by zero", DIVISION_BY_ZERO)); }
                        l.checked_rem(r).ok_or_else(|| fails("rem i64 overflow", ARITHMETIC_OVERFLOW))?
                    }
                    ALU64_MIN_I64 => l.min(r),
                    ALU64_MAX_I64 => l.max(r),
                    _ => unreachable!(),
                };
                Ok(Val::I64(res))
            }
            _ => Err(Prediction::Indeterminate("alu64 sub")),
        }
    }

    fn exec_alu128(
        &self,
        regs: &RegFile,
        sub: u8,
        a_reg: u8,
        b_reg: u8,
        imm: bool,
        w1: u32,
    ) -> Result<(u8, Val), Prediction> {
        match sub {
            ALU128_CAST_U64_TO_U128 => match regs.w64[a_reg as usize] {
                Val::U64(v) => Ok((BANK_W128, Val::U128(v as u128))),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_I64_TO_U128 => match regs.w64[a_reg as usize] {
                Val::I64(v) => u128::try_from(v)
                    .map(|x| (BANK_W128, Val::U128(x)))
                    .map_err(|_| fails("i64->u128", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_U64_TO_I128 => match regs.w64[a_reg as usize] {
                Val::U64(v) => Ok((BANK_W128, Val::I128(v as i128))),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_I64_TO_I128 => match regs.w64[a_reg as usize] {
                Val::I64(v) => Ok((BANK_W128, Val::I128(v as i128))),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_U128_TO_U64 => match regs.w128[a_reg as usize] {
                Val::U128(v) => u64::try_from(v)
                    .map(|x| (BANK_W64, Val::U64(x)))
                    .map_err(|_| fails("u128->u64", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W64, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_U128_TO_I64 => match regs.w128[a_reg as usize] {
                Val::U128(v) => i64::try_from(v)
                    .map(|x| (BANK_W64, Val::I64(x)))
                    .map_err(|_| fails("u128->i64", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W64, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_I128_TO_I64 => match regs.w128[a_reg as usize] {
                Val::I128(v) => i64::try_from(v)
                    .map(|x| (BANK_W64, Val::I64(x)))
                    .map_err(|_| fails("i128->i64", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W64, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_I128_TO_U64 => match regs.w128[a_reg as usize] {
                Val::I128(v) => u64::try_from(v)
                    .map(|x| (BANK_W64, Val::U64(x)))
                    .map_err(|_| fails("i128->u64", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W64, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_U128_TO_I128 => match regs.w128[a_reg as usize] {
                Val::U128(v) => i128::try_from(v)
                    .map(|x| (BANK_W128, Val::I128(x)))
                    .map_err(|_| fails("u128->i128", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_CAST_I128_TO_U128 => match regs.w128[a_reg as usize] {
                Val::I128(v) => u128::try_from(v)
                    .map(|x| (BANK_W128, Val::U128(x)))
                    .map_err(|_| fails("i128->u128", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("cast")),
            },
            ALU128_NEG_I128 => match regs.w128[a_reg as usize] {
                Val::I128(v) => v
                    .checked_neg()
                    .map(|x| (BANK_W128, Val::I128(x)))
                    .ok_or_else(|| fails("neg i128", ARITHMETIC_OVERFLOW)),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("neg i128")),
            },
            ALU128_ABS_I128 => match regs.w128[a_reg as usize] {
                Val::I128(v) => Ok((BANK_W128, Val::U128(v.unsigned_abs()))),
                Val::Opaque => Ok((BANK_W128, Val::Opaque)),
                _ => Err(Prediction::Indeterminate("abs i128")),
            },
            ALU128_ADD_U128..=ALU128_BIT_XOR_U128 => {
                let l = match regs.w128[a_reg as usize] {
                    Val::U128(v) => v,
                    Val::Opaque => return Ok((BANK_W128, Val::Opaque)),
                    _ => return Err(Prediction::Indeterminate("u128 lhs")),
                };
                if matches!(sub, ALU128_SHL_U128 | ALU128_SHR_U128) {
                    let s = if imm {
                        w1 as u64
                    } else {
                        match regs.w64[b_reg as usize] {
                            Val::U64(v) => v,
                            Val::Opaque => return Ok((BANK_W128, Val::Opaque)),
                            _ => return Err(Prediction::Indeterminate("u128 shift rhs")),
                        }
                    };
                    let res = if sub == ALU128_SHL_U128 {
                        shift_left_u128(l, s)?
                    } else if s >= 128 {
                        0
                    } else {
                        l >> s
                    };
                    return Ok((BANK_W128, Val::U128(res)));
                }
                let r = if imm {
                    w1 as u128
                } else {
                    match regs.w128[b_reg as usize] {
                        Val::U128(v) => v,
                        Val::Opaque => return Ok((BANK_W128, Val::Opaque)),
                        _ => return Err(Prediction::Indeterminate("u128 rhs")),
                    }
                };
                let res = match sub {
                    ALU128_ADD_U128 => l.checked_add(r).ok_or_else(|| fails("add u128", ARITHMETIC_OVERFLOW))?,
                    ALU128_SUB_U128 => l.checked_sub(r).ok_or_else(|| fails("sub u128", ARITHMETIC_OVERFLOW))?,
                    ALU128_MUL_U128 => l.checked_mul(r).ok_or_else(|| fails("mul u128", ARITHMETIC_OVERFLOW))?,
                    ALU128_DIV_U128 => l.checked_div(r).ok_or_else(|| fails("div u128", DIVISION_BY_ZERO))?,
                    ALU128_REM_U128 => l.checked_rem(r).ok_or_else(|| fails("rem u128", DIVISION_BY_ZERO))?,
                    ALU128_MIN_U128 => l.min(r),
                    ALU128_MAX_U128 => l.max(r),
                    ALU128_BIT_AND_U128 => l & r,
                    ALU128_BIT_OR_U128 => l | r,
                    ALU128_BIT_XOR_U128 => l ^ r,
                    _ => unreachable!(),
                };
                Ok((BANK_W128, Val::U128(res)))
            }
            ALU128_ADD_I128..=ALU128_MAX_I128 => {
                let l = match regs.w128[a_reg as usize] {
                    Val::I128(v) => v,
                    Val::Opaque => return Ok((BANK_W128, Val::Opaque)),
                    _ => return Err(Prediction::Indeterminate("i128 lhs")),
                };
                let r = if imm {
                    (w1 as i32) as i128
                } else {
                    match regs.w128[b_reg as usize] {
                        Val::I128(v) => v,
                        Val::Opaque => return Ok((BANK_W128, Val::Opaque)),
                        _ => return Err(Prediction::Indeterminate("i128 rhs")),
                    }
                };
                let res = match sub {
                    ALU128_ADD_I128 => l.checked_add(r).ok_or_else(|| fails("add i128", ARITHMETIC_OVERFLOW))?,
                    ALU128_SUB_I128 => l.checked_sub(r).ok_or_else(|| fails("sub i128", ARITHMETIC_OVERFLOW))?,
                    ALU128_MUL_I128 => l.checked_mul(r).ok_or_else(|| fails("mul i128", ARITHMETIC_OVERFLOW))?,
                    ALU128_DIV_I128 => {
                        if r == 0 { return Err(fails("div i128 zero", DIVISION_BY_ZERO)); }
                        l.checked_div(r).ok_or_else(|| fails("div i128", ARITHMETIC_OVERFLOW))?
                    }
                    ALU128_REM_I128 => {
                        if r == 0 { return Err(fails("rem i128 zero", DIVISION_BY_ZERO)); }
                        l.checked_rem(r).ok_or_else(|| fails("rem i128", ARITHMETIC_OVERFLOW))?
                    }
                    ALU128_MIN_I128 => l.min(r),
                    ALU128_MAX_I128 => l.max(r),
                    _ => unreachable!(),
                };
                Ok((BANK_W128, Val::I128(res)))
            }
            _ => Err(Prediction::Indeterminate("alu128 sub")),
        }
    }

    fn exec_mul_div_u64(&self, a: &Val, b: &Val, c: &Val, ceil: bool) -> Result<Val, Prediction> {
        if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) || matches!(c, Val::Opaque) {
            return Ok(Val::Opaque);
        }
        let (Val::U64(a), Val::U64(b), Val::U64(c)) = (a, b, c) else {
            return Err(Prediction::Indeterminate("mul_div u64 type"));
        };
        if *c == 0 {
            return Err(fails("mul_div by zero", DIVISION_BY_ZERO));
        }
        let prod = (*a as u128) * (*b as u128);
        let q = if ceil { prod.div_ceil(*c as u128) } else { prod / (*c as u128) };
        u64::try_from(q)
            .map(Val::U64)
            .map_err(|_| fails("mul_div u64 overflow", ARITHMETIC_OVERFLOW))
    }

    fn exec_mul_div_u128(&self, a: &Val, b: &Val, c: &Val, ceil: bool) -> Result<Val, Prediction> {
        if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) || matches!(c, Val::Opaque) {
            return Ok(Val::Opaque);
        }
        let (Val::U128(a), Val::U128(b), Val::U128(c)) = (a, b, c) else {
            return Err(Prediction::Indeterminate("mul_div u128 type"));
        };
        if *c == 0 {
            return Err(fails("mul_div by zero", DIVISION_BY_ZERO));
        }
        match a.checked_mul(*b) {
            Some(prod) => Ok(Val::U128(if ceil { prod.div_ceil(*c) } else { prod / *c })),
            None => Ok(Val::Opaque),
        }
    }

    fn exec_signed_delta(
        &self,
        regs: &RegFile,
        mode: u8,
        after_r: u8,
        before_r: u8,
    ) -> Result<(u8, Val), Prediction> {
        match mode {
            DELTA_U64_TO_I64 => {
                let (a, b) = (&regs.w64[after_r as usize], &regs.w64[before_r as usize]);
                if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) {
                    return Ok((BANK_W64, Val::Opaque));
                }
                let (Val::U64(a), Val::U64(b)) = (a, b) else { return Err(Prediction::Indeterminate("delta")) };
                let diff = (*a as i128) - (*b as i128);
                i64::try_from(diff)
                    .map(|v| (BANK_W64, Val::I64(v)))
                    .map_err(|_| fails("signed_delta overflow", ARITHMETIC_OVERFLOW))
            }
            DELTA_U64_TO_I128 => {
                let (a, b) = (&regs.w64[after_r as usize], &regs.w64[before_r as usize]);
                if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) {
                    return Ok((BANK_W128, Val::Opaque));
                }
                let (Val::U64(a), Val::U64(b)) = (a, b) else { return Err(Prediction::Indeterminate("delta")) };
                Ok((BANK_W128, Val::I128((*a as i128) - (*b as i128))))
            }
            DELTA_I64_TO_I128 => {
                let (a, b) = (&regs.w64[after_r as usize], &regs.w64[before_r as usize]);
                if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) {
                    return Ok((BANK_W128, Val::Opaque));
                }
                let (Val::I64(a), Val::I64(b)) = (a, b) else { return Err(Prediction::Indeterminate("delta")) };
                Ok((BANK_W128, Val::I128((*a as i128) - (*b as i128))))
            }
            DELTA_U128_TO_I128 => {
                let (a, b) = (&regs.w128[after_r as usize], &regs.w128[before_r as usize]);
                if matches!(a, Val::Opaque) || matches!(b, Val::Opaque) {
                    return Ok((BANK_W128, Val::Opaque));
                }
                let (Val::U128(a), Val::U128(b)) = (a, b) else { return Err(Prediction::Indeterminate("delta")) };
                if a >= b {
                    i128::try_from(a - b)
                        .map(|v| (BANK_W128, Val::I128(v)))
                        .map_err(|_| fails("delta u128 pos overflow", ARITHMETIC_OVERFLOW))
                } else {
                    let mag = b - a;
                    if mag == (i128::MAX as u128) + 1 {
                        Ok((BANK_W128, Val::I128(i128::MIN)))
                    } else if mag <= i128::MAX as u128 {
                        Ok((BANK_W128, Val::I128(-(mag as i128))))
                    } else {
                        Err(fails("delta u128 neg overflow", ARITHMETIC_OVERFLOW))
                    }
                }
            }
            _ => Err(Prediction::Indeterminate("delta mode")),
        }
    }

    fn exec_cmp64(&self, regs: &RegFile, sub: u8, a_reg: u8, b_reg: u8, w1: u32) -> Result<Val, Prediction> {
        let cc = sub & CMP_CC_MASK;
        let signed = (sub & CMP_FLAG_SIGNED) != 0;
        let is_bool = (sub & CMP_FLAG_BOOL) != 0;
        let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
        let a = &regs.w64[a_reg as usize];
        if matches!(a, Val::Opaque) {
            return Ok(Val::Opaque);
        }
        if is_bool {
            let b = &regs.w64[b_reg as usize];
            if matches!(b, Val::Opaque) {
                return Ok(Val::Opaque);
            }
            let (Val::Bool(l), Val::Bool(r)) = (a, b) else { return Err(Prediction::Indeterminate("cmp bool")) };
            return Ok(Val::Bool(if cc == CMP_EQ { l == r } else { l != r }));
        }
        if signed {
            let Val::I64(l) = *a else { return Err(Prediction::Indeterminate("cmp i64")) };
            let r = if imm {
                (w1 as i32) as i64
            } else {
                match regs.w64[b_reg as usize] {
                    Val::I64(v) => v,
                    Val::Opaque => return Ok(Val::Opaque),
                    _ => return Err(Prediction::Indeterminate("cmp i64 rhs")),
                }
            };
            Ok(Val::Bool(apply_cc(cc, l.cmp(&r))))
        } else {
            let Val::U64(l) = *a else { return Err(Prediction::Indeterminate("cmp u64")) };
            let r = if imm {
                w1 as u64
            } else {
                match regs.w64[b_reg as usize] {
                    Val::U64(v) => v,
                    Val::Opaque => return Ok(Val::Opaque),
                    _ => return Err(Prediction::Indeterminate("cmp u64 rhs")),
                }
            };
            Ok(Val::Bool(apply_cc(cc, l.cmp(&r))))
        }
    }

    fn exec_cmp128(&self, regs: &RegFile, sub: u8, a_reg: u8, b_reg: u8, w1: u32) -> Result<Val, Prediction> {
        let cc = sub & CMP_CC_MASK;
        let signed = (sub & CMP_FLAG_SIGNED) != 0;
        let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
        let a = &regs.w128[a_reg as usize];
        if matches!(a, Val::Opaque) {
            return Ok(Val::Opaque);
        }
        if signed {
            let Val::I128(l) = *a else { return Err(Prediction::Indeterminate("cmp i128")) };
            let r = if imm {
                (w1 as i32) as i128
            } else {
                match regs.w128[b_reg as usize] {
                    Val::I128(v) => v,
                    Val::Opaque => return Ok(Val::Opaque),
                    _ => return Err(Prediction::Indeterminate("cmp i128 rhs")),
                }
            };
            Ok(Val::Bool(apply_cc(cc, l.cmp(&r))))
        } else {
            let Val::U128(l) = *a else { return Err(Prediction::Indeterminate("cmp u128")) };
            let r = if imm {
                w1 as u128
            } else {
                match regs.w128[b_reg as usize] {
                    Val::U128(v) => v,
                    Val::Opaque => return Ok(Val::Opaque),
                    _ => return Err(Prediction::Indeterminate("cmp u128 rhs")),
                }
            };
            Ok(Val::Bool(apply_cc(cc, l.cmp(&r))))
        }
    }

    fn exec_guard_signer_group(
        &mut self,
        flags: u8,
        group_idx: u8,
        signer_acct: u8,
        allowed_mask: u64,
        loop_ctx: Option<(usize, usize)>,
    ) -> Result<(), Prediction> {
        let signer_idx = self.resolve(signer_acct, loop_ctx)?;
        let signer_key = self
            .accounts
            .key(signer_idx)
            .ok_or(Prediction::Indeterminate("guard signer key"))?;
        let (start, len) = self
            .group_ranges()
            .get(group_idx as usize)
            .copied()
            .ok_or(Prediction::Indeterminate("guard group range"))?;
        let fixed = self.program.header.fixed_account_count();
        let stride = self.program.header.batch_stride();
        let mut allowed_keys = Vec::new();
        for bit in 0..fixed.min(64) {
            if (allowed_mask & (1u64 << bit)) != 0 {
                if let Some(k) = self.accounts.key(bit) {
                    allowed_keys.push(k);
                }
            }
        }
        if let Some((_, row_base)) = loop_ctx {
            for j in 0..stride {
                let bit = fixed + j;
                if bit < 64 && (allowed_mask & (1u64 << bit)) != 0 {
                    if let Some(k) = self.accounts.key(row_base + j) {
                        allowed_keys.push(k);
                    }
                }
            }
        }
        let sorted_unique = (flags & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) != 0;
        let allow_signer_w = (flags & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) != 0;
        let mut prev_key: Option<[u8; 32]> = None;
        for idx in start..start + len {
            let key = self
                .accounts
                .key(idx)
                .ok_or(Prediction::Indeterminate("guard member key"))?;
            if sorted_unique {
                if let Some(prev) = prev_key {
                    if prev >= key {
                        return Err(fails("guard not sorted unique", SIGNER_GROUP_VIOLATION));
                    }
                }
                prev_key = Some(key);
            }
            if self.accounts.is_writable(idx) != Some(true) {
                continue;
            }
            if allowed_keys.contains(&key) {
                continue;
            }
            if !allow_signer_w && key == signer_key {
                return Err(fails("guard writable signer", SIGNER_GROUP_VIOLATION));
            }
            if self.mutated {
                return Err(Prediction::Indeterminate("guard after cpi"));
            }
            let Some(owner) = self.accounts.owner(idx) else {
                return Err(Prediction::Indeterminate("guard unknown owner"));
            };
            if owner == TOKEN_PROGRAM_ADDRESS || owner == TOKEN_2022_PROGRAM_ADDRESS {
                let Some(data) = self.accounts.data(idx) else {
                    return Err(Prediction::Indeterminate("guard unknown token data"));
                };
                if data.len() >= 165 {
                    if &data[32..64] == &signer_key {
                        return Err(fails("guard token owner", SIGNER_GROUP_VIOLATION));
                    }
                    if u32::from_le_bytes(data[72..76].try_into().unwrap()) != 0
                        && &data[76..108] == &signer_key
                    {
                        return Err(fails("guard token delegate", SIGNER_GROUP_VIOLATION));
                    }
                    if u32::from_le_bytes(data[129..133].try_into().unwrap()) != 0
                        && &data[133..165] == &signer_key
                    {
                        return Err(fails("guard token close auth", SIGNER_GROUP_VIOLATION));
                    }
                } else if data.len() == 82 {
                    if u32::from_le_bytes(data[0..4].try_into().unwrap()) != 0
                        && &data[4..36] == &signer_key
                    {
                        return Err(fails("guard mint auth", SIGNER_GROUP_VIOLATION));
                    }
                    if u32::from_le_bytes(data[46..50].try_into().unwrap()) != 0
                        && &data[50..82] == &signer_key
                    {
                        return Err(fails("guard freeze auth", SIGNER_GROUP_VIOLATION));
                    }
                }
            }
        }
        self.group_values += 1;
        Ok(())
    }

    fn exec_invoke(
        &mut self,
        regs: &RegFile,
        cpi_idx: u8,
        cond: u8,
        loop_ctx: Option<(usize, usize)>,
    ) -> Result<(), Prediction> {
        if cond != NO_INDEX {
            match &regs.w64[cond as usize] {
                Val::Bool(true) => {}
                Val::Bool(false) => return Ok(()),
                Val::Opaque => return Err(Prediction::Indeterminate("guard opaque")),
                _ => return Err(Prediction::Indeterminate("guard non-bool")),
            }
        }
        let desc = &self.program.cpis[cpi_idx as usize];
        let prog_idx = self.resolve(desc.program_account, loop_ctx)?;
        let program = self
            .accounts
            .key(prog_idx)
            .ok_or(Prediction::Indeterminate("cpi prog"))?;
        let mut accounts = Vec::new();
        let start = desc.account_start();
        for rec in &self.program.cpi_accounts[start..start + desc.account_len as usize] {
            let idx = self.resolve(rec.account, loop_ctx)?;
            let address = self.accounts.key(idx).ok_or(Prediction::Indeterminate("cpi acct"))?;
            let writable = if (rec.flags & ACCOUNT_DYNAMIC_WRITABLE) != 0 {
                self.accounts.is_writable(idx).unwrap_or(false)
            } else {
                (rec.flags & ACCOUNT_WRITABLE) != 0
            };
            accounts.push(ExpectedMeta {
                address,
                signer: (rec.flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER)) != 0,
                writable,
            });
        }
        if let Some(group) = desc.account_group() {
            let (gstart, glen) = self
                .group_ranges()
                .get(group)
                .copied()
                .ok_or(Prediction::Indeterminate("cpi group"))?;
            for off in 0..glen {
                let idx = gstart + off;
                let address = self.accounts.key(idx).ok_or(Prediction::Indeterminate("group acct"))?;
                let writable = self.accounts.is_writable(idx).unwrap_or(false);
                accounts.push(ExpectedMeta {
                    address,
                    signer: false,
                    writable,
                });
            }
        }
        if accounts.len() > MAX_CPI_ACCOUNTS {
            return Err(fails_at(
                "cpi account limit",
                CPI_ACCOUNT_LIMIT_EXCEEDED,
                accounts.len(),
            ));
        }
        for meta in &accounts {
            if meta.writable {
                if self.template_address == Some(meta.address)
                    || self.strict_ro_addrs.contains(&meta.address)
                {
                    return Err(fails("strict readonly violation", STRICT_READONLY_VIOLATION));
                }
            }
        }
        let seg_start = desc.segment_start();
        let segs = &self.program.data_segments[seg_start..seg_start + desc.segment_len as usize];
        let data = self.encode_segments(regs, segs)?;
        let row_program = (desc.program_account & ITERATION_ACCOUNT_BIT) != 0;
        self.cpis.push(ExpectedCpi {
            program,
            accounts,
            data,
            row_program,
        });
        self.mutated = true;
        Ok(())
    }

    fn encode_segments(&self, regs: &RegFile, segments: &[DataSegment]) -> Result<CpiData, Prediction> {
        let mut out = Vec::new();
        for seg in segments {
            if seg.kind == DATA_LITERAL {
                let slice = self
                    .program
                    .blob
                    .get(seg.offset()..seg.offset() + seg.len())
                    .ok_or(Prediction::Indeterminate("literal range"))?;
                out.extend_from_slice(slice);
                continue;
            }
            let (reg_ty, _) = data_segment_reg_spec(seg.kind)
                .ok_or(Prediction::Indeterminate("seg kind"))?;
            let val = &regs.bank(reg_ty.bank())[seg.register as usize];
            if matches!(val, Val::Opaque) {
                return Ok(CpiData::Opaque);
            }
            out.extend_from_slice(&encode_register(seg.kind, val)?);
        }
        Ok(CpiData::Concrete(out))
    }
}

fn apply_cc(cc: u8, ord: core::cmp::Ordering) -> bool {
    use core::cmp::Ordering::*;
    match cc {
        CMP_EQ => ord == Equal,
        CMP_NE => ord != Equal,
        CMP_LT => ord == Less,
        CMP_LTE => ord != Greater,
        CMP_GT => ord == Greater,
        CMP_GTE => ord != Less,
        _ => false,
    }
}

fn decode_scalar(kind: u8, data: &[u8], offset: usize, oob_err: u32) -> Result<Val, Prediction> {
    let (_, width) = read_scalar_spec(kind).ok_or(Prediction::Indeterminate("scalar kind"))?;
    let slice = offset
        .checked_add(width)
        .and_then(|end| data.get(offset..end))
        .ok_or_else(|| fails("scalar read oob", oob_err))?;
    Ok(match kind {
        READ_BOOL => match slice[0] {
            0 => Val::Bool(false),
            1 => Val::Bool(true),
            _ => return Err(fails("invalid bool data", INVALID_BOOL_DATA)),
        },
        READ_U8 => Val::U64(slice[0] as u64),
        READ_U16 => Val::U64(u16::from_le_bytes(slice.try_into().unwrap()) as u64),
        READ_U32 => Val::U64(u32::from_le_bytes(slice.try_into().unwrap()) as u64),
        READ_I32 => Val::I64(i32::from_le_bytes(slice.try_into().unwrap()) as i64),
        READ_U64 => Val::U64(u64::from_le_bytes(slice.try_into().unwrap())),
        READ_I64 => Val::I64(i64::from_le_bytes(slice.try_into().unwrap())),
        READ_U128 => Val::U128(u128::from_le_bytes(slice.try_into().unwrap())),
        READ_I128 => Val::I128(i128::from_le_bytes(slice.try_into().unwrap())),
        READ_PUBKEY => Val::Pubkey(slice.try_into().unwrap()),
        _ => Val::Opaque,
    })
}

fn encode_register(kind: u8, val: &Val) -> Result<Vec<u8>, Prediction> {
    Ok(match (kind, val) {
        (DATA_REG_U8, Val::U64(v)) => vec![u8::try_from(*v).map_err(|_| fails("u8 narrow", ARITHMETIC_OVERFLOW))?],
        (DATA_REG_U16, Val::U64(v)) => u16::try_from(*v).map_err(|_| fails("u16 narrow", ARITHMETIC_OVERFLOW))?.to_le_bytes().to_vec(),
        (DATA_REG_U32, Val::U64(v)) => u32::try_from(*v).map_err(|_| fails("u32 narrow", ARITHMETIC_OVERFLOW))?.to_le_bytes().to_vec(),
        (DATA_REG_I32, Val::I64(v)) => i32::try_from(*v).map_err(|_| fails("i32 narrow", ARITHMETIC_OVERFLOW))?.to_le_bytes().to_vec(),
        (DATA_REG_U64, Val::U64(v)) => v.to_le_bytes().to_vec(),
        (DATA_REG_I64, Val::I64(v)) => v.to_le_bytes().to_vec(),
        (DATA_REG_U128, Val::U128(v)) => v.to_le_bytes().to_vec(),
        (DATA_REG_I128, Val::I128(v)) => v.to_le_bytes().to_vec(),
        (DATA_REG_PUBKEY, Val::Pubkey(v)) => v.to_vec(),
        (DATA_REG_BOOL, Val::Bool(v)) => vec![u8::from(*v)],
        (DATA_REG_BYTES, Val::Bytes(v)) => v.clone(),
        _ => return Err(Prediction::Indeterminate("encode register mismatch")),
    })
}

fn shift_left_u64(v: u64, shift: u64) -> Result<u64, Prediction> {
    if shift >= 64 {
        return if v == 0 { Ok(0) } else { Err(fails("shl u64", ARITHMETIC_OVERFLOW)) };
    }
    let shifted = v << shift;
    if (shifted >> shift) != v {
        Err(fails("shl u64", ARITHMETIC_OVERFLOW))
    } else {
        Ok(shifted)
    }
}

fn shift_left_u128(v: u128, shift: u64) -> Result<u128, Prediction> {
    if shift >= 128 {
        return if v == 0 { Ok(0) } else { Err(fails("shl u128", ARITHMETIC_OVERFLOW)) };
    }
    let shifted = v << shift;
    if (shifted >> shift) != v {
        Err(fails("shl u128", ARITHMETIC_OVERFLOW))
    } else {
        Ok(shifted)
    }
}
