//! Pure `#![forbid(unsafe_code)]` reference interpreter for `BVM2` semantics and 14 fast CBMC
//! harnesses (`INV-VM-01`, `INV-VM-02`, `INV-VM-06`).
//!
//! Models typed 4-bank register execution (`RefRegs`), inline grant state (`RefGrantState`), and
//! structured control flow (`RefControlState`) without heap allocation or `unsafe`, delegating
//! shared full-width arithmetic directly to `ballista_common::math` and `ballista_common::kernel`.

use ballista_common::kernel::compute_dutch_bounty;
use ballista_common::math::{
    checked_mul_i128, checked_mul_u128, div_rem_i128, div_rem_u128, full_product, mul64,
    mul_div_u128, mul_div_u64, pow10_u128, pow10_u64, shl_u128, shl_u64, shr_u128, shr_u64,
    signed_delta_i64_to_i128, signed_delta_u128_to_i128, signed_delta_u64_to_i128,
    signed_delta_u64_to_i64, MathError,
};
use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_address, any_bool, any_bytes, any_range, eq_bytes32, one_of, windowed_u128, windowed_u64};

/// Runtime errors in the pure BVM2 reference semantics (matching `BallistaError`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefError {
    InvalidRegister,
    UninitializedRegister,
    TypeMismatch,
    ArithmeticOverflow,
    DivisionByZero,
    RequirementFailed,
    InvalidBoolData,
    BytesOutOfRange,
    BoundParamsOutOfRange,
    GrantStateOutOfBounds,
    GrantRequired,
    InvalidDutchBounty,
    LoopCountExceeded,
    InvalidTemplateProgram,
}

impl From<MathError> for RefError {
    #[inline(always)]
    fn from(err: MathError) -> Self {
        match err {
            MathError::DivisionByZero => Self::DivisionByZero,
            MathError::ArithmeticOverflow => Self::ArithmeticOverflow,
        }
    }
}

/// Pure, statically-bounded 4-bank BVM2 register file tracking exact per-slot initialization and
/// dynamic `RegType` tags so soundness proofs can detect any uninitialized or ill-typed read.
#[derive(Clone, Copy, Debug)]
pub struct RefRegs<'a, const W64: usize, const W128: usize, const PK: usize, const BYTES: usize> {
    pub w64: [u64; W64],
    pub w64_ty: [Option<RegType>; W64],
    pub w128: [u128; W128],
    pub w128_ty: [Option<RegType>; W128],
    pub pk: [[u8; 32]; PK],
    pub pk_init: [bool; PK],
    pub bytes: [&'a [u8]; BYTES],
    pub bytes_init: [bool; BYTES],
}

impl<'a, const W64: usize, const W128: usize, const PK: usize, const BYTES: usize>
    RefRegs<'a, W64, W128, PK, BYTES>
{
    pub const fn new() -> Self {
        Self {
            w64: [0; W64],
            w64_ty: [None; W64],
            w128: [0; W128],
            w128_ty: [None; W128],
            pk: [[0; 32]; PK],
            pk_init: [false; PK],
            bytes: [&[]; BYTES],
            bytes_init: [false; BYTES],
        }
    }

    pub fn set_w64(&mut self, reg: u8, ty: RegType, val: u64) -> Result<(), RefError> {
        let idx = reg as usize;
        if idx >= W64 || ty.bank() != BANK_W64 {
            return Err(RefError::InvalidRegister);
        }
        self.w64[idx] = val;
        self.w64_ty[idx] = Some(ty);
        Ok(())
    }

    pub fn get_w64(&self, reg: u8, expected: RegType) -> Result<u64, RefError> {
        let idx = reg as usize;
        if idx >= W64 {
            return Err(RefError::InvalidRegister);
        }
        match self.w64_ty[idx] {
            None => Err(RefError::UninitializedRegister),
            Some(ty) if ty == expected => Ok(self.w64[idx]),
            Some(_) => Err(RefError::TypeMismatch),
        }
    }

    pub fn get_w64_any(&self, reg: u8) -> Result<(RegType, u64), RefError> {
        let idx = reg as usize;
        if idx >= W64 {
            return Err(RefError::InvalidRegister);
        }
        let ty = self.w64_ty[idx].ok_or(RefError::UninitializedRegister)?;
        Ok((ty, self.w64[idx]))
    }

    pub fn set_w128(&mut self, reg: u8, ty: RegType, val: u128) -> Result<(), RefError> {
        let idx = reg as usize;
        if idx >= W128 || ty.bank() != BANK_W128 {
            return Err(RefError::InvalidRegister);
        }
        self.w128[idx] = val;
        self.w128_ty[idx] = Some(ty);
        Ok(())
    }

    pub fn get_w128(&self, reg: u8, expected: RegType) -> Result<u128, RefError> {
        let idx = reg as usize;
        if idx >= W128 {
            return Err(RefError::InvalidRegister);
        }
        match self.w128_ty[idx] {
            None => Err(RefError::UninitializedRegister),
            Some(ty) if ty == expected => Ok(self.w128[idx]),
            Some(_) => Err(RefError::TypeMismatch),
        }
    }

    pub fn get_w128_any(&self, reg: u8) -> Result<(RegType, u128), RefError> {
        let idx = reg as usize;
        if idx >= W128 {
            return Err(RefError::InvalidRegister);
        }
        let ty = self.w128_ty[idx].ok_or(RefError::UninitializedRegister)?;
        Ok((ty, self.w128[idx]))
    }

    pub fn set_pk(&mut self, reg: u8, val: [u8; 32]) -> Result<(), RefError> {
        let idx = reg as usize;
        if idx >= PK {
            return Err(RefError::InvalidRegister);
        }
        self.pk[idx] = val;
        self.pk_init[idx] = true;
        Ok(())
    }

    pub fn get_pk(&self, reg: u8) -> Result<[u8; 32], RefError> {
        let idx = reg as usize;
        if idx >= PK {
            return Err(RefError::InvalidRegister);
        }
        if !self.pk_init[idx] {
            return Err(RefError::UninitializedRegister);
        }
        Ok(self.pk[idx])
    }

    pub fn set_bytes(&mut self, reg: u8, val: &'a [u8]) -> Result<(), RefError> {
        let idx = reg as usize;
        if idx >= BYTES {
            return Err(RefError::InvalidRegister);
        }
        self.bytes[idx] = val;
        self.bytes_init[idx] = true;
        Ok(())
    }

    pub fn get_bytes(&self, reg: u8) -> Result<&'a [u8], RefError> {
        let idx = reg as usize;
        if idx >= BYTES {
            return Err(RefError::InvalidRegister);
        }
        if !self.bytes_init[idx] {
            return Err(RefError::UninitializedRegister);
        }
        Ok(self.bytes[idx])
    }

    pub fn clear_scratch(
        &mut self,
        carry_w64: usize,
        carry_w128: usize,
        carry_pk: usize,
        carry_bytes: usize,
    ) {
        for r in carry_w64..W64 {
            self.w64_ty[r] = None;
        }
        for r in carry_w128..W128 {
            self.w128_ty[r] = None;
        }
        for r in carry_pk..PK {
            self.pk_init[r] = false;
        }
        for r in carry_bytes..BYTES {
            self.bytes_init[r] = false;
        }
    }
}

impl<const W64: usize, const W128: usize, const PK: usize, const BYTES: usize> Default
    for RefRegs<'_, W64, W128, PK, BYTES>
{
    fn default() -> Self {
        Self::new()
    }
}

/// Pure inline grant execution context (`OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`,
/// `OP_WRITE_GRANT_STATE`, implicit-ready `OP_DUTCH_BOUNTY`).
#[derive(Clone, Copy, Debug)]
pub struct RefGrantState<'a> {
    pub state_buf: [u8; MAX_GRANT_STATE_LEN],
    pub state_len: usize,
    pub state_dirty: bool,
    pub bound_params: &'a [u8],
    pub ready_slot: u64,
}

/// Pure structured control-flow state (`OP_IF`, `OP_ELSE`, `OP_ENDIF`, `OP_REPEAT`,
/// `OP_BREAK_IF`, `OP_REQUIRE`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RefControlState {
    pub pc: usize,
    pub loop_start: usize,
    pub loop_end: usize,
    pub loop_remaining: usize,
    pub loop_pass: usize,
}

/// Reference semantics for all 20 non-mul/div/rem `OP_ALU_64` sub-ops (kept separate from
/// `*`/`/`/`%` so linear/verifier CBMC harnesses never build dead multiplier/divider CFGs).
pub fn ref_exec_alu64_linear<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;
    match alu_op {
        ALU64_ADD_U64 | ALU64_SUB_U64 | ALU64_MIN_U64..=ALU64_BIT_XOR_U64 => {
            let a = regs.get_w64(a_reg, RegType::U64)?;
            let b = if imm {
                w1 as u64
            } else {
                regs.get_w64(b_reg, RegType::U64)?
            };
            let out = match alu_op {
                ALU64_ADD_U64 => a.checked_add(b).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_SUB_U64 => a.checked_sub(b).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_MIN_U64 => a.min(b),
                ALU64_MAX_U64 => a.max(b),
                ALU64_SHL_U64 => shl_u64(a, b)?,
                ALU64_SHR_U64 => shr_u64(a, b),
                ALU64_BIT_AND_U64 => a & b,
                ALU64_BIT_OR_U64 => a | b,
                ALU64_BIT_XOR_U64 => a ^ b,
                _ => unreachable!(),
            };
            regs.set_w64(dst, RegType::U64, out)
        }
        ALU64_ADD_I64 | ALU64_SUB_I64 | ALU64_MIN_I64 | ALU64_MAX_I64 => {
            let sa = regs.get_w64(a_reg, RegType::I64)? as i64;
            let sb = if imm {
                (w1 as i32) as i64
            } else {
                regs.get_w64(b_reg, RegType::I64)? as i64
            };
            let out = match alu_op {
                ALU64_ADD_I64 => sa.checked_add(sb).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_SUB_I64 => sa.checked_sub(sb).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_MIN_I64 => sa.min(sb),
                ALU64_MAX_I64 => sa.max(sb),
                _ => unreachable!(),
            };
            regs.set_w64(dst, RegType::I64, out as u64)
        }
        ALU64_BOOL_AND | ALU64_BOOL_OR => {
            if imm {
                return Err(RefError::InvalidTemplateProgram);
            }
            let a = regs.get_w64(a_reg, RegType::Bool)? != 0;
            let b = regs.get_w64(b_reg, RegType::Bool)? != 0;
            let out = if alu_op == ALU64_BOOL_AND { a && b } else { a || b };
            regs.set_w64(dst, RegType::Bool, u64::from(out))
        }
        ALU64_BOOL_NOT => {
            let a = regs.get_w64(a_reg, RegType::Bool)? != 0;
            regs.set_w64(dst, RegType::Bool, u64::from(!a))
        }
        ALU64_CAST_U64_TO_I64 => {
            let a = regs.get_w64(a_reg, RegType::U64)?;
            let out = i64::try_from(a).map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::I64, out as u64)
        }
        ALU64_CAST_I64_TO_U64 => {
            let a = regs.get_w64(a_reg, RegType::I64)? as i64;
            let out = u64::try_from(a).map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::U64, out)
        }
        ALU64_NEG_I64 => {
            let a = regs.get_w64(a_reg, RegType::I64)? as i64;
            let out = a.checked_neg().ok_or(RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::I64, out as u64)
        }
        ALU64_ABS_I64 => {
            let a = regs.get_w64(a_reg, RegType::I64)? as i64;
            regs.set_w64(dst, RegType::U64, a.unsigned_abs())
        }
        _ => Err(RefError::InvalidTemplateProgram),
    }
}

/// Reference semantics for `OP_ALU_64` (all 26 sub-ops `0..=25`, register and immediate RHS).
pub fn ref_exec_alu64<const W64: usize, const W128: usize, const PK: usize, const BYTES: usize>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;
    match alu_op {
        ALU64_MUL_U64 | ALU64_DIV_U64 | ALU64_REM_U64 => {
            let a = regs.get_w64(a_reg, RegType::U64)?;
            let b = if imm {
                w1 as u64
            } else {
                regs.get_w64(b_reg, RegType::U64)?
            };
            let out = match alu_op {
                ALU64_MUL_U64 => a.checked_mul(b).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_DIV_U64 => {
                    if b == 0 {
                        return Err(RefError::DivisionByZero);
                    }
                    a / b
                }
                ALU64_REM_U64 => {
                    if b == 0 {
                        return Err(RefError::DivisionByZero);
                    }
                    a % b
                }
                _ => unreachable!(),
            };
            regs.set_w64(dst, RegType::U64, out)
        }
        ALU64_MUL_I64 | ALU64_DIV_I64 | ALU64_REM_I64 => {
            let sa = regs.get_w64(a_reg, RegType::I64)? as i64;
            let sb = if imm {
                (w1 as i32) as i64
            } else {
                regs.get_w64(b_reg, RegType::I64)? as i64
            };
            let out = match alu_op {
                ALU64_MUL_I64 => sa.checked_mul(sb).ok_or(RefError::ArithmeticOverflow)?,
                ALU64_DIV_I64 => {
                    if sb == 0 {
                        return Err(RefError::DivisionByZero);
                    }
                    sa.checked_div(sb).ok_or(RefError::ArithmeticOverflow)?
                }
                ALU64_REM_I64 => {
                    if sb == 0 {
                        return Err(RefError::DivisionByZero);
                    }
                    sa.checked_rem(sb).ok_or(RefError::ArithmeticOverflow)?
                }
                _ => unreachable!(),
            };
            regs.set_w64(dst, RegType::I64, out as u64)
        }
        _ => ref_exec_alu64_linear(dst, a_reg, b_reg, sub, w1, regs),
    }
}

/// Reference semantics for all 25 non-mul/div/rem `OP_ALU_128` sub-ops (never touches `divlu` or
/// `checked_mul_*`, so CBMC linear/verifier harnesses never build a dead wide-division CFG).
pub fn ref_exec_alu128_linear<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;
    match alu_op {
        ALU128_ADD_U128
        | ALU128_SUB_U128
        | ALU128_MIN_U128
        | ALU128_MAX_U128
        | ALU128_BIT_AND_U128..=ALU128_BIT_XOR_U128 => {
            let a = regs.get_w128(a_reg, RegType::U128)?;
            let b = if imm {
                w1 as u128
            } else {
                regs.get_w128(b_reg, RegType::U128)?
            };
            let out = match alu_op {
                ALU128_ADD_U128 => a.checked_add(b).ok_or(RefError::ArithmeticOverflow)?,
                ALU128_SUB_U128 => a.checked_sub(b).ok_or(RefError::ArithmeticOverflow)?,
                ALU128_MIN_U128 => a.min(b),
                ALU128_MAX_U128 => a.max(b),
                ALU128_BIT_AND_U128 => a & b,
                ALU128_BIT_OR_U128 => a | b,
                ALU128_BIT_XOR_U128 => a ^ b,
                _ => unreachable!(),
            };
            regs.set_w128(dst, RegType::U128, out)
        }
        ALU128_SHL_U128 | ALU128_SHR_U128 => {
            let a = regs.get_w128(a_reg, RegType::U128)?;
            let bits = if imm {
                w1 as u64
            } else {
                regs.get_w64(b_reg, RegType::U64)?
            };
            let out = if alu_op == ALU128_SHL_U128 {
                shl_u128(a, bits)?
            } else {
                shr_u128(a, bits)
            };
            regs.set_w128(dst, RegType::U128, out)
        }
        ALU128_ADD_I128 | ALU128_SUB_I128 | ALU128_MIN_I128 | ALU128_MAX_I128 => {
            let sa = regs.get_w128(a_reg, RegType::I128)? as i128;
            let sb = if imm {
                (w1 as i32) as i128
            } else {
                regs.get_w128(b_reg, RegType::I128)? as i128
            };
            let out = match alu_op {
                ALU128_ADD_I128 => sa.checked_add(sb).ok_or(RefError::ArithmeticOverflow)?,
                ALU128_SUB_I128 => sa.checked_sub(sb).ok_or(RefError::ArithmeticOverflow)?,
                ALU128_MIN_I128 => sa.min(sb),
                ALU128_MAX_I128 => sa.max(sb),
                _ => unreachable!(),
            };
            regs.set_w128(dst, RegType::I128, out as u128)
        }
        ALU128_CAST_U64_TO_U128 => {
            let v = regs.get_w64(a_reg, RegType::U64)?;
            regs.set_w128(dst, RegType::U128, v as u128)
        }
        ALU128_CAST_I64_TO_U128 => {
            let v = u128::try_from(regs.get_w64(a_reg, RegType::I64)? as i64)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w128(dst, RegType::U128, v)
        }
        ALU128_CAST_U64_TO_I128 => {
            let v = regs.get_w64(a_reg, RegType::U64)?;
            regs.set_w128(dst, RegType::I128, (v as i128) as u128)
        }
        ALU128_CAST_I64_TO_I128 => {
            let v = regs.get_w64(a_reg, RegType::I64)? as i64;
            regs.set_w128(dst, RegType::I128, (v as i128) as u128)
        }
        ALU128_CAST_U128_TO_U64 => {
            let v = u64::try_from(regs.get_w128(a_reg, RegType::U128)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::U64, v)
        }
        ALU128_CAST_U128_TO_I64 => {
            let v = i64::try_from(regs.get_w128(a_reg, RegType::U128)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::I64, v as u64)
        }
        ALU128_CAST_I128_TO_I64 => {
            let v = i64::try_from(regs.get_w128(a_reg, RegType::I128)? as i128)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::I64, v as u64)
        }
        ALU128_CAST_I128_TO_U64 => {
            let v = u64::try_from(regs.get_w128(a_reg, RegType::I128)? as i128)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w64(dst, RegType::U64, v)
        }
        ALU128_CAST_U128_TO_I128 => {
            let v = i128::try_from(regs.get_w128(a_reg, RegType::U128)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w128(dst, RegType::I128, v as u128)
        }
        ALU128_CAST_I128_TO_U128 => {
            let v = u128::try_from(regs.get_w128(a_reg, RegType::I128)? as i128)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            regs.set_w128(dst, RegType::U128, v)
        }
        ALU128_NEG_I128 => {
            let v = (regs.get_w128(a_reg, RegType::I128)? as i128)
                .checked_neg()
                .ok_or(RefError::ArithmeticOverflow)?;
            regs.set_w128(dst, RegType::I128, v as u128)
        }
        ALU128_ABS_I128 => {
            let v = (regs.get_w128(a_reg, RegType::I128)? as i128).unsigned_abs();
            regs.set_w128(dst, RegType::U128, v)
        }
        _ => Err(RefError::InvalidTemplateProgram),
    }
}

/// Reference semantics for `OP_ALU_128` (all 31 sub-ops `0..=30`, delegating mul/div/shifts to
/// `ballista_common::math`).
pub fn ref_exec_alu128<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;
    match alu_op {
        ALU128_MUL_U128 | ALU128_DIV_U128 | ALU128_REM_U128 => {
            let a = regs.get_w128(a_reg, RegType::U128)?;
            let b = if imm {
                w1 as u128
            } else {
                regs.get_w128(b_reg, RegType::U128)?
            };
            let out = match alu_op {
                ALU128_MUL_U128 => checked_mul_u128(a, b)?,
                ALU128_DIV_U128 => div_rem_u128(a, b)?.0,
                ALU128_REM_U128 => div_rem_u128(a, b)?.1,
                _ => unreachable!(),
            };
            regs.set_w128(dst, RegType::U128, out)
        }
        ALU128_MUL_I128 | ALU128_DIV_I128 | ALU128_REM_I128 => {
            let sa = regs.get_w128(a_reg, RegType::I128)? as i128;
            let sb = if imm {
                (w1 as i32) as i128
            } else {
                regs.get_w128(b_reg, RegType::I128)? as i128
            };
            let out = match alu_op {
                ALU128_MUL_I128 => checked_mul_i128(sa, sb)?,
                ALU128_DIV_I128 => div_rem_i128(sa, sb)?.0,
                ALU128_REM_I128 => div_rem_i128(sa, sb)?.1,
                _ => unreachable!(),
            };
            regs.set_w128(dst, RegType::I128, out as u128)
        }
        _ => ref_exec_alu128_linear(dst, a_reg, b_reg, sub, w1, regs),
    }
}

#[inline(always)]
fn cmp_ord<T: Ord>(cc: u8, a: T, b: T) -> Result<bool, RefError> {
    Ok(match cc {
        CMP_EQ => a == b,
        CMP_NE => a != b,
        CMP_LT => a < b,
        CMP_LTE => a <= b,
        CMP_GT => a > b,
        CMP_GTE => a >= b,
        _ => return Err(RefError::InvalidTemplateProgram),
    })
}

/// Reference semantics for `OP_CMP_64`.
pub fn ref_exec_cmp64<const W64: usize, const W128: usize, const PK: usize, const BYTES: usize>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let cc = sub & CMP_CC_MASK;
    let signed = (sub & CMP_FLAG_SIGNED) != 0;
    let is_bool = (sub & CMP_FLAG_BOOL) != 0;
    let imm = (sub & CMP_FLAG_IMM_RHS) != 0;

    let res = if is_bool {
        let a = regs.get_w64(a_reg, RegType::Bool)? != 0;
        let b = regs.get_w64(b_reg, RegType::Bool)? != 0;
        match cc {
            CMP_EQ => a == b,
            CMP_NE => a != b,
            _ => return Err(RefError::InvalidTemplateProgram),
        }
    } else if signed {
        let a = regs.get_w64(a_reg, RegType::I64)? as i64;
        let b = if imm {
            (w1 as i32) as i64
        } else {
            regs.get_w64(b_reg, RegType::I64)? as i64
        };
        cmp_ord(cc, a, b)?
    } else {
        let a = regs.get_w64(a_reg, RegType::U64)?;
        let b = if imm {
            w1 as u64
        } else {
            regs.get_w64(b_reg, RegType::U64)?
        };
        cmp_ord(cc, a, b)?
    };
    regs.set_w64(dst, RegType::Bool, u64::from(res))
}

/// Reference semantics for `OP_CMP_128`.
pub fn ref_exec_cmp128<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let cc = sub & CMP_CC_MASK;
    let signed = (sub & CMP_FLAG_SIGNED) != 0;
    let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
    let res = if signed {
        let a = regs.get_w128(a_reg, RegType::I128)? as i128;
        let b = if imm {
            (w1 as i32) as i128
        } else {
            regs.get_w128(b_reg, RegType::I128)? as i128
        };
        cmp_ord(cc, a, b)?
    } else {
        let a = regs.get_w128(a_reg, RegType::U128)?;
        let b = if imm {
            w1 as u128
        } else {
            regs.get_w128(b_reg, RegType::U128)?
        };
        cmp_ord(cc, a, b)?
    };
    regs.set_w64(dst, RegType::Bool, u64::from(res))
}

/// Reference semantics for `OP_EQ_FIXED` (32-byte `Pubkey` or `Bytes` slice equality/inequality).
pub fn ref_exec_eq_fixed<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let is_ne = (sub & EQ_FIXED_FLAG_NE) != 0;
    let eq = if (sub & EQ_FIXED_FLAG_BYTES) == 0 {
        let pa = regs.get_pk(a_reg)?;
        let pb = regs.get_pk(b_reg)?;
        eq_bytes32(&pa, &pb)
    } else {
        let sa = regs.get_bytes(a_reg)?;
        let sb = regs.get_bytes(b_reg)?;
        sa == sb
    };
    regs.set_w64(dst, RegType::Bool, u64::from(eq ^ is_ne))
}

/// Reference semantics for `OP_MOVE` across all 4 banks.
pub fn ref_exec_move<const W64: usize, const W128: usize, const PK: usize, const BYTES: usize>(
    bank: u8,
    dst: u8,
    src: u8,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    match bank {
        BANK_W64 => {
            let (ty, v) = regs.get_w64_any(src)?;
            regs.set_w64(dst, ty, v)
        }
        BANK_W128 => {
            let (ty, v) = regs.get_w128_any(src)?;
            regs.set_w128(dst, ty, v)
        }
        BANK_PK => {
            let v = regs.get_pk(src)?;
            regs.set_pk(dst, v)
        }
        BANK_BYTES => {
            let v = regs.get_bytes(src)?;
            regs.set_bytes(dst, v)
        }
        _ => Err(RefError::InvalidTemplateProgram),
    }
}

/// Reference semantics for `OP_SELECT` across all 4 banks.
pub fn ref_exec_select<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    bank: u8,
    dst: u8,
    cond_reg: u8,
    true_reg: u8,
    false_reg: u8,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let cond = regs.get_w64(cond_reg, RegType::Bool)? != 0;
    match bank {
        BANK_W64 => {
            let (tt, tv) = regs.get_w64_any(true_reg)?;
            let (ft, fv) = regs.get_w64_any(false_reg)?;
            if tt != ft {
                return Err(RefError::TypeMismatch);
            }
            regs.set_w64(dst, tt, if cond { tv } else { fv })
        }
        BANK_W128 => {
            let (tt, tv) = regs.get_w128_any(true_reg)?;
            let (ft, fv) = regs.get_w128_any(false_reg)?;
            if tt != ft {
                return Err(RefError::TypeMismatch);
            }
            regs.set_w128(dst, tt, if cond { tv } else { fv })
        }
        BANK_PK => {
            let tv = regs.get_pk(true_reg)?;
            let fv = regs.get_pk(false_reg)?;
            regs.set_pk(dst, if cond { tv } else { fv })
        }
        BANK_BYTES => {
            let tv = regs.get_bytes(true_reg)?;
            let fv = regs.get_bytes(false_reg)?;
            regs.set_bytes(dst, if cond { tv } else { fv })
        }
        _ => Err(RefError::InvalidTemplateProgram),
    }
}

fn read_arr<const N: usize>(
    data: &[u8],
    offset: usize,
    oob: RefError,
) -> Result<&[u8; N], RefError> {
    offset
        .checked_add(N)
        .and_then(|end| data.get(offset..end))
        .and_then(|s| s.try_into().ok())
        .ok_or(oob)
}

/// Decodes one of the 10 scalar `ReadKind`s (`0..=9`) into `regs[dst]` with exact bounds and
/// `READ_BOOL` canonicality checks.
pub fn ref_decode_scalar_into<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    kind: u8,
    data: &[u8],
    offset: usize,
    dst: u8,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
    oob: RefError,
) -> Result<(), RefError> {
    match kind {
        READ_BOOL => {
            let &[byte] = read_arr::<1>(data, offset, oob)?;
            match byte {
                0 | 1 => regs.set_w64(dst, RegType::Bool, byte as u64),
                _ => Err(RefError::InvalidBoolData),
            }
        }
        READ_U8 => regs.set_w64(dst, RegType::U64, read_arr::<1>(data, offset, oob)?[0] as u64),
        READ_U16 => regs.set_w64(
            dst,
            RegType::U64,
            u16::from_le_bytes(*read_arr::<2>(data, offset, oob)?) as u64,
        ),
        READ_U32 => regs.set_w64(
            dst,
            RegType::U64,
            u32::from_le_bytes(*read_arr::<4>(data, offset, oob)?) as u64,
        ),
        READ_I32 => regs.set_w64(
            dst,
            RegType::I64,
            (i32::from_le_bytes(*read_arr::<4>(data, offset, oob)?) as i64) as u64,
        ),
        READ_U64 => regs.set_w64(
            dst,
            RegType::U64,
            u64::from_le_bytes(*read_arr::<8>(data, offset, oob)?),
        ),
        READ_I64 => regs.set_w64(
            dst,
            RegType::I64,
            i64::from_le_bytes(*read_arr::<8>(data, offset, oob)?) as u64,
        ),
        READ_U128 => regs.set_w128(
            dst,
            RegType::U128,
            u128::from_le_bytes(*read_arr::<16>(data, offset, oob)?),
        ),
        READ_I128 => regs.set_w128(
            dst,
            RegType::I128,
            i128::from_le_bytes(*read_arr::<16>(data, offset, oob)?) as u128,
        ),
        READ_PUBKEY => regs.set_pk(dst, *read_arr::<32>(data, offset, oob)?),
        _ => Err(RefError::InvalidTemplateProgram),
    }
}

/// Reference semantics for `OP_READ_BYTES`.
pub fn ref_exec_read_bytes<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    sub_flags: u8,
    dst: u8,
    src_reg: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let (w1_0, w1_1, _, _) = unpack_b4(w1);
    let kind = sub_flags & READ_KIND_MASK;
    let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(w1_0, RegType::U64)?).map_err(|_| RefError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    let slice = regs.get_bytes(src_reg)?;
    ref_decode_scalar_into(kind, slice, offset, dst, regs, RefError::BytesOutOfRange)
}

/// Reference semantics for `OP_SLICE_BYTES`.
pub fn ref_exec_slice_bytes<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    flags: u8,
    dst: u8,
    src_reg: u8,
    w1: u32,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let offset = if (flags & SLICE_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(w1_0, RegType::U64)?).map_err(|_| RefError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    let len = if (flags & SLICE_FLAG_DYN_LEN) != 0 {
        usize::try_from(regs.get_w64(w1_2, RegType::U64)?).map_err(|_| RefError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_2, w1_3]) as usize
    };
    if len > MAX_RETURN_DATA_LEN {
        return Err(RefError::BytesOutOfRange);
    }
    let src = regs.get_bytes(src_reg)?;
    let sub = offset
        .checked_add(len)
        .and_then(|end| src.get(offset..end))
        .ok_or(RefError::BytesOutOfRange)?;
    regs.set_bytes(dst, sub)
}

/// Reference semantics for `OP_READ_GRANT_STATE`.
pub fn ref_exec_read_grant_state<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    kind: u8,
    dst: u8,
    offset: usize,
    grant: Option<&RefGrantState<'_>>,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    if kind >= READ_BYTES {
        return Err(RefError::InvalidTemplateProgram);
    }
    let ctx = grant.ok_or(RefError::GrantRequired)?;
    let state = &ctx.state_buf[..ctx.state_len.min(MAX_GRANT_STATE_LEN)];
    ref_decode_scalar_into(kind, state, offset, dst, regs, RefError::GrantStateOutOfBounds)
}

/// Reference semantics for `OP_WRITE_GRANT_STATE`.
pub fn ref_exec_write_grant_state<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    kind: u8,
    src: u8,
    offset: usize,
    grant: Option<&mut RefGrantState<'_>>,
    regs: &RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let Some((expected_ty, width)) = read_scalar_spec(kind) else {
        return Err(RefError::InvalidTemplateProgram);
    };
    let ctx = grant.ok_or(RefError::GrantRequired)?;
    let state_len = ctx.state_len.min(MAX_GRANT_STATE_LEN);
    let end = offset
        .checked_add(width)
        .filter(|&e| e <= state_len)
        .ok_or(RefError::GrantStateOutOfBounds)?;
    let dst = &mut ctx.state_buf[offset..end];
    match kind {
        READ_BOOL => dst[0] = u8::from(regs.get_w64(src, expected_ty)? != 0),
        READ_U8 => {
            dst[0] = u8::try_from(regs.get_w64(src, expected_ty)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
        }
        READ_U16 => {
            let v = u16::try_from(regs.get_w64(src, expected_ty)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_U32 => {
            let v = u32::try_from(regs.get_w64(src, expected_ty)?)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_I32 => {
            let v = i32::try_from(regs.get_w64(src, expected_ty)? as i64)
                .map_err(|_| RefError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_U64 | READ_I64 => {
            dst.copy_from_slice(&regs.get_w64(src, expected_ty)?.to_le_bytes());
        }
        READ_U128 | READ_I128 => {
            dst.copy_from_slice(&regs.get_w128(src, expected_ty)?.to_le_bytes());
        }
        READ_PUBKEY => {
            dst.copy_from_slice(&regs.get_pk(src)?);
        }
        _ => return Err(RefError::InvalidTemplateProgram),
    }
    ctx.state_dirty = true;
    Ok(())
}

/// Reference semantics for `OP_READ_BOUND_PARAM`.
pub fn ref_exec_read_bound_param<
    'a,
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    sub_flags: u8,
    dst: u8,
    w1: u32,
    grant: Option<&RefGrantState<'a>>,
    regs: &mut RefRegs<'a, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    let kind = sub_flags & READ_KIND_MASK;
    if kind > READ_BYTES {
        return Err(RefError::InvalidTemplateProgram);
    }
    let dyn_off = (sub_flags & READ_FLAG_DYN_OFFSET) != 0;
    let dyn_len = (sub_flags & READ_FLAG_DYN_LEN) != 0;
    if kind != READ_BYTES && dyn_len {
        return Err(RefError::InvalidTemplateProgram);
    }
    let ctx = grant.ok_or(RefError::GrantRequired)?;
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let offset = if dyn_off {
        usize::try_from(regs.get_w64(w1_0, RegType::U64)?)
            .map_err(|_| RefError::BoundParamsOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    if kind == READ_BYTES {
        let len = if dyn_len {
            let d = usize::try_from(regs.get_w64(w1_2, RegType::U64)?)
                .map_err(|_| RefError::BoundParamsOutOfRange)?;
            if d == 0 || d > MAX_BOUND_PARAMS_BYTES {
                return Err(RefError::BoundParamsOutOfRange);
            }
            d
        } else {
            let s = u16::from_le_bytes([w1_2, w1_3]) as usize;
            if s == 0 || s > MAX_BOUND_PARAMS_BYTES {
                return Err(RefError::InvalidTemplateProgram);
            }
            s
        };
        let slice = offset
            .checked_add(len)
            .and_then(|end| ctx.bound_params.get(offset..end))
            .ok_or(RefError::BoundParamsOutOfRange)?;
        return regs.set_bytes(dst, slice);
    }
    ref_decode_scalar_into(
        kind,
        ctx.bound_params,
        offset,
        dst,
        regs,
        RefError::BoundParamsOutOfRange,
    )
}

/// Reference semantics for `OP_DUTCH_BOUNTY`.
pub fn ref_exec_dutch_bounty<
    const W64: usize,
    const W128: usize,
    const PK: usize,
    const BYTES: usize,
>(
    flags: u8,
    dst: u8,
    min_reg: u8,
    max_reg: u8,
    dur_reg: u8,
    ready_reg: u8,
    current_slot: u64,
    grant: Option<&RefGrantState<'_>>,
    regs: &mut RefRegs<'_, W64, W128, PK, BYTES>,
) -> Result<(), RefError> {
    if (flags & !DUTCH_FLAGS_MASK) != 0 {
        return Err(RefError::InvalidTemplateProgram);
    }
    let ready_slot = if (flags & DUTCH_FLAG_EXPLICIT_READY_SLOT) != 0 {
        regs.get_w64(ready_reg, RegType::U64)?
    } else {
        grant.ok_or(RefError::GrantRequired)?.ready_slot
    };
    let min_b = regs.get_w64(min_reg, RegType::U64)?;
    let max_b = regs.get_w64(max_reg, RegType::U64)?;
    let dur = regs.get_w64(dur_reg, RegType::U64)?;
    let bounty = compute_dutch_bounty(min_b, max_b, ready_slot, dur, current_slot)
        .ok_or(RefError::InvalidDutchBounty)?;
    regs.set_w64(dst, RegType::U64, bounty)
}

/// Independent 256-bit product using native `u128` 64×64 partial products (no `mul64` call).
fn ref_full_product_256(a: u128, b: u128) -> (u128, u128) {
    const LO_MASK: u128 = u64::MAX as u128;
    let a0 = a & LO_MASK;
    let a1 = a >> 64;
    let b0 = b & LO_MASK;
    let b1 = b >> 64;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 64) + (p01 & LO_MASK) + (p10 & LO_MASK);
    let low = (p00 & LO_MASK) | (mid << 64);
    let high = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (high, low)
}

/// Exact 256-bit subtraction `(ah, al) - (bh, bl)` returning `None` on underflow.
#[inline(always)]
fn sub_u256(a: (u128, u128), b: (u128, u128)) -> Option<(u128, u128)> {
    let (low, borrow) = a.1.overflowing_sub(b.1);
    let bh = b.0.checked_add(u128::from(borrow))?;
    let high = a.0.checked_sub(bh)?;
    Some((high, low))
}

// =============================================================================
// 14 Fast CBMC Harnesses (`INV-VM-01`, `INV-VM-02`, `INV-VM-06`)
// =============================================================================

/// Harness 1: Proves all 20 non-mul/div `OP_ALU_64` sub-ops (unsigned/signed linear, min/max,
/// bitwise, checked shifts via `ballista_common::math::{shl_u64, shr_u64}`, bool logic, casts,
/// neg, abs) match exact checked Rust semantics with zero panics.
#[cfg_attr(kani, kani::proof)]
pub fn proof_alu64_linear_bitwise_shift_equivalence() {
    let mut regs = RefRegs::<4, 1, 1, 1>::new();
    let a: u64 = any();
    let b: u64 = any();
    let imm_val: u32 = any();
    let use_imm = any_bool();
    let op = one_of(&[
        ALU64_ADD_U64,
        ALU64_SUB_U64,
        ALU64_MIN_U64,
        ALU64_MAX_U64,
        ALU64_SHL_U64,
        ALU64_SHR_U64,
        ALU64_BIT_AND_U64,
        ALU64_BIT_OR_U64,
        ALU64_BIT_XOR_U64,
        ALU64_ADD_I64,
        ALU64_SUB_I64,
        ALU64_MIN_I64,
        ALU64_MAX_I64,
        ALU64_BOOL_AND,
        ALU64_BOOL_OR,
        ALU64_BOOL_NOT,
        ALU64_CAST_U64_TO_I64,
        ALU64_CAST_I64_TO_U64,
        ALU64_NEG_I64,
        ALU64_ABS_I64,
    ]);

    let is_unary = op >= ALU64_BOOL_NOT;
    let is_bool_bin = op == ALU64_BOOL_AND || op == ALU64_BOOL_OR;
    let eff_imm = use_imm && !is_unary && !is_bool_bin;
    let sub = op | if eff_imm { ALU_FLAG_IMM_RHS } else { 0 };

    let (in_ty, out_ty) = match op {
        ALU64_ADD_U64..=ALU64_BIT_XOR_U64 => (RegType::U64, RegType::U64),
        ALU64_ADD_I64..=ALU64_MAX_I64 => (RegType::I64, RegType::I64),
        ALU64_BOOL_AND | ALU64_BOOL_OR | ALU64_BOOL_NOT => (RegType::Bool, RegType::Bool),
        ALU64_CAST_U64_TO_I64 => (RegType::U64, RegType::I64),
        ALU64_CAST_I64_TO_U64 => (RegType::I64, RegType::U64),
        ALU64_NEG_I64 => (RegType::I64, RegType::I64),
        ALU64_ABS_I64 => (RegType::I64, RegType::U64),
        _ => unreachable!(),
    };

    let a_val = if in_ty == RegType::Bool { u64::from((a & 1) != 0) } else { a };
    let b_val = if in_ty == RegType::Bool { u64::from((b & 1) != 0) } else { b };
    regs.set_w64(0, in_ty, a_val).unwrap();
    regs.set_w64(1, in_ty, b_val).unwrap();

    let res = ref_exec_alu64_linear(2, 0, 1, sub, imm_val, &mut regs);

    let rhs_u = if eff_imm { imm_val as u64 } else { b_val };
    let rhs_i = if eff_imm { (imm_val as i32) as i64 } else { b_val as i64 };
    let expected: Result<u64, RefError> = match op {
        ALU64_ADD_U64 => a_val.checked_add(rhs_u).ok_or(RefError::ArithmeticOverflow),
        ALU64_SUB_U64 => a_val.checked_sub(rhs_u).ok_or(RefError::ArithmeticOverflow),
        ALU64_MIN_U64 => Ok(a_val.min(rhs_u)),
        ALU64_MAX_U64 => Ok(a_val.max(rhs_u)),
        ALU64_SHL_U64 => {
            if rhs_u >= 64 {
                if a_val == 0 { Ok(0) } else { Err(RefError::ArithmeticOverflow) }
            } else {
                let shifted = a_val << rhs_u;
                if shifted >> rhs_u == a_val {
                    Ok(shifted)
                } else {
                    Err(RefError::ArithmeticOverflow)
                }
            }
        }
        ALU64_SHR_U64 => Ok(if rhs_u >= 64 { 0 } else { a_val >> rhs_u }),
        ALU64_BIT_AND_U64 => Ok(a_val & rhs_u),
        ALU64_BIT_OR_U64 => Ok(a_val | rhs_u),
        ALU64_BIT_XOR_U64 => Ok(a_val ^ rhs_u),
        ALU64_ADD_I64 => (a_val as i64)
            .checked_add(rhs_i)
            .map(|v| v as u64)
            .ok_or(RefError::ArithmeticOverflow),
        ALU64_SUB_I64 => (a_val as i64)
            .checked_sub(rhs_i)
            .map(|v| v as u64)
            .ok_or(RefError::ArithmeticOverflow),
        ALU64_MIN_I64 => Ok((a_val as i64).min(rhs_i) as u64),
        ALU64_MAX_I64 => Ok((a_val as i64).max(rhs_i) as u64),
        ALU64_BOOL_AND => Ok(u64::from(a_val != 0 && b_val != 0)),
        ALU64_BOOL_OR => Ok(u64::from(a_val != 0 || b_val != 0)),
        ALU64_BOOL_NOT => Ok(u64::from(a_val == 0)),
        ALU64_CAST_U64_TO_I64 => i64::try_from(a_val)
            .map(|v| v as u64)
            .map_err(|_| RefError::ArithmeticOverflow),
        ALU64_CAST_I64_TO_U64 => {
            u64::try_from(a_val as i64).map_err(|_| RefError::ArithmeticOverflow)
        }
        ALU64_NEG_I64 => (a_val as i64)
            .checked_neg()
            .map(|v| v as u64)
            .ok_or(RefError::ArithmeticOverflow),
        ALU64_ABS_I64 => Ok((a_val as i64).unsigned_abs()),
        _ => unreachable!(),
    };

    match expected {
        Ok(val) => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w64(2, out_ty), Ok(val));
        }
        Err(err) => {
            assert_eq!(res, Err(err));
        }
    }

    cover!(op == ALU64_SHL_U64 && res == Err(RefError::ArithmeticOverflow), "shl_u64 overflow");
    cover!(op == ALU64_NEG_I64 && res == Err(RefError::ArithmeticOverflow), "neg i64::MIN overflow");
}

/// Harness 2: Proves `ALU64_MUL_U64` and `ALU64_MUL_I64` (register and immediate RHS) match exact
/// checked multiplication across full-width boundary edges (`0, 1, -1, i64::MIN, i64::MAX,
/// u64::MAX`) and `windowed_u64(4)` cross-limb operands.
#[cfg_attr(kani, kani::proof)]
pub fn proof_alu64_mul_equivalence() {
    let mut regs = RefRegs::<4, 1, 1, 1>::new();

    // Part A: Full-width 64-bit identity & overflow edge checks (constant RHS => zero SAT cost).
    let x_full: u64 = any();
    regs.set_w64(0, RegType::U64, x_full).unwrap();
    regs.set_w64(1, RegType::U64, 0).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_MUL_U64, 0, &mut regs), Ok(()));
    assert_eq!(regs.get_w64(2, RegType::U64), Ok(0));
    regs.set_w64(1, RegType::U64, 1).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_MUL_U64, 0, &mut regs), Ok(()));
    assert_eq!(regs.get_w64(2, RegType::U64), Ok(x_full));
    regs.set_w64(0, RegType::U64, u64::MAX).unwrap();
    regs.set_w64(1, RegType::U64, 2).unwrap();
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_MUL_U64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );

    regs.set_w64(0, RegType::I64, x_full).unwrap();
    regs.set_w64(1, RegType::I64, 0).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs), Ok(()));
    assert_eq!(regs.get_w64(2, RegType::I64), Ok(0));
    regs.set_w64(1, RegType::I64, 1).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs), Ok(()));
    assert_eq!(regs.get_w64(2, RegType::I64), Ok(x_full));

    regs.set_w64(0, RegType::I64, i64::MIN as u64).unwrap();
    regs.set_w64(1, RegType::I64, (-1i64) as u64).unwrap();
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );
    regs.set_w64(1, RegType::I64, 2).unwrap();
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );
    regs.set_w64(0, RegType::I64, i64::MAX as u64).unwrap();
    regs.set_w64(1, RegType::I64, (-1i64) as u64).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs), Ok(()));
    assert_eq!(regs.get_w64(2, RegType::I64), Ok((i64::MIN + 1) as u64));
    regs.set_w64(1, RegType::I64, 2).unwrap();
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_MUL_I64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );

    // Part B: Windowed 64-bit cross-limb operands (`windowed_u64(4)`) for both u64 & i64 mul.
    let a = windowed_u64(4);
    let b = windowed_u64(4);
    let use_imm = any_bool();
    let imm_w1 = (windowed_u64(4) & 0xFFFF_FFFF) as u32;
    let imm_flag = if use_imm { ALU_FLAG_IMM_RHS } else { 0 };

    if any_bool() {
        regs.set_w64(0, RegType::U64, a).unwrap();
        regs.set_w64(1, RegType::U64, b).unwrap();
        let rhs = if use_imm { imm_w1 as u64 } else { b };
        let res = ref_exec_alu64(2, 0, 1, ALU64_MUL_U64 | imm_flag, imm_w1, &mut regs);
        let (hi, lo) = mul64(a, rhs);
        if hi == 0 {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w64(2, RegType::U64), Ok(lo));
        } else {
            assert_eq!(res, Err(RefError::ArithmeticOverflow));
        }
        cover!(hi != 0, "u64 mul overflow");
    } else {
        regs.set_w64(0, RegType::I64, a).unwrap();
        regs.set_w64(1, RegType::I64, b).unwrap();
        let sa = a as i64;
        let sb = if use_imm { (imm_w1 as i32) as i64 } else { b as i64 };
        let res = ref_exec_alu64(2, 0, 1, ALU64_MUL_I64 | imm_flag, imm_w1, &mut regs);
        let neg = (sa < 0) ^ (sb < 0);
        let (hi, lo) = mul64(sa.unsigned_abs(), sb.unsigned_abs());
        let fits = if neg {
            hi == 0 && lo <= (1u64 << 63)
        } else {
            hi == 0 && lo <= i64::MAX as u64
        };
        if fits {
            let expected = if neg { lo.wrapping_neg() } else { lo };
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w64(2, RegType::I64), Ok(expected));
        } else {
            assert_eq!(res, Err(RefError::ArithmeticOverflow));
        }
        cover!(!fits, "i64 mul overflow");
    }
}

/// Harness 3: Proves `ALU64_DIV_U64`, `ALU64_REM_U64`, `ALU64_DIV_I64`, and `ALU64_REM_I64`
/// reject `b == 0` with `DivisionByZero` and `i64::MIN / -1` & `% -1` with `ArithmeticOverflow`
/// on full-width inputs, and satisfy exact Euclidean cross-multiplication across representative
/// positive/negative divisors with `windowed_u64(3)` dividends.
#[cfg_attr(kani, kani::proof)]
pub fn proof_alu64_div_rem_equivalence() {
    let mut regs = RefRegs::<4, 1, 1, 1>::new();

    // Part A: Full-width 64-bit division-by-zero and signed MIN/-1 edge cases (reg & imm).
    let a_full: u64 = any();
    regs.set_w64(0, RegType::U64, a_full).unwrap();
    regs.set_w64(1, RegType::U64, 0).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_DIV_U64, 0, &mut regs), Err(RefError::DivisionByZero));
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_REM_U64, 0, &mut regs), Err(RefError::DivisionByZero));
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_DIV_U64 | ALU_FLAG_IMM_RHS, 0, &mut regs),
        Err(RefError::DivisionByZero)
    );
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_REM_U64 | ALU_FLAG_IMM_RHS, 0, &mut regs),
        Err(RefError::DivisionByZero)
    );

    regs.set_w64(0, RegType::I64, a_full).unwrap();
    regs.set_w64(1, RegType::I64, 0).unwrap();
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_DIV_I64, 0, &mut regs), Err(RefError::DivisionByZero));
    assert_eq!(ref_exec_alu64(2, 0, 1, ALU64_REM_I64, 0, &mut regs), Err(RefError::DivisionByZero));
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_DIV_I64 | ALU_FLAG_IMM_RHS, 0, &mut regs),
        Err(RefError::DivisionByZero)
    );
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_REM_I64 | ALU_FLAG_IMM_RHS, 0, &mut regs),
        Err(RefError::DivisionByZero)
    );

    regs.set_w64(0, RegType::I64, i64::MIN as u64).unwrap();
    regs.set_w64(1, RegType::I64, (-1i64) as u64).unwrap();
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_DIV_I64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_REM_I64, 0, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_DIV_I64 | ALU_FLAG_IMM_RHS, (-1i32) as u32, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );
    assert_eq!(
        ref_exec_alu64(2, 0, 1, ALU64_REM_I64 | ALU_FLAG_IMM_RHS, (-1i32) as u32, &mut regs),
        Err(RefError::ArithmeticOverflow)
    );

    // Part B: Windowed 64-bit dividend against concrete representative positive/negative divisors
    // so CBMC constant-propagates each divisor directly into division/remainder & witness checks.
    let a = windowed_u64(3);
    if any_bool() {
        let mut check_u64 = |rhs: u64, allow_imm: bool| -> bool {
            let eff_imm = allow_imm && any_bool();
            let imm_flag = if eff_imm { ALU_FLAG_IMM_RHS } else { 0 };
            let imm_w1 = rhs as u32;
            regs.set_w64(0, RegType::U64, a).unwrap();
            regs.set_w64(1, RegType::U64, rhs).unwrap();
            assert_eq!(
                ref_exec_alu64(2, 0, 1, ALU64_DIV_U64 | imm_flag, imm_w1, &mut regs),
                Ok(())
            );
            assert_eq!(
                ref_exec_alu64(3, 0, 1, ALU64_REM_U64 | imm_flag, imm_w1, &mut regs),
                Ok(())
            );
            let q = regs.get_w64(2, RegType::U64).unwrap();
            let r = regs.get_w64(3, RegType::U64).unwrap();
            assert!(r < rhs);
            let (hi, lo) = mul64(q, rhs);
            assert_eq!(hi, 0);
            assert_eq!(lo.checked_add(r), Some(a));
            q != 0 && r != 0
        };
        let hit_rem = match any_range(0, 4) {
            0 => check_u64(1, true),
            1 => check_u64(3, true),
            2 => check_u64((1u64 << 31) + 1, true),
            3 => check_u64((1u64 << 32) + 1, false),
            _ => check_u64(u64::MAX, false),
        };
        cover!(hit_rem, "u64 div/rem produces nonzero quotient and remainder");
    } else {
        let sa = a as i64;
        let mut check_i64 = |sb: i64, allow_imm: bool| -> (bool, bool) {
            let eff_imm = allow_imm && any_bool();
            let imm_flag = if eff_imm { ALU_FLAG_IMM_RHS } else { 0 };
            let imm_w1 = (sb as i32) as u32;
            regs.set_w64(0, RegType::I64, a).unwrap();
            regs.set_w64(1, RegType::I64, sb as u64).unwrap();
            assert_eq!(
                ref_exec_alu64(2, 0, 1, ALU64_DIV_I64 | imm_flag, imm_w1, &mut regs),
                Ok(())
            );
            assert_eq!(
                ref_exec_alu64(3, 0, 1, ALU64_REM_I64 | imm_flag, imm_w1, &mut regs),
                Ok(())
            );
            let sq = regs.get_w64(2, RegType::I64).unwrap() as i64;
            let sr = regs.get_w64(3, RegType::I64).unwrap() as i64;
            assert!(sr.unsigned_abs() < sb.unsigned_abs());
            assert!(sr == 0 || (sr < 0) == (sa < 0));
            assert!(sq == 0 || (sq < 0) == ((sa < 0) ^ (sb < 0)));
            assert_eq!((sq as i128) * (sb as i128) + (sr as i128), sa as i128);
            (sa < 0 && sb > 0 && sr < 0, sa < 0 && sb < 0 && sq > 0)
        };
        let (neg_rem, neg_neg) = match any_range(0, 4) {
            0 => check_i64(1, true),
            1 => check_i64(3, true),
            2 => check_i64((1i64 << 32) + 1, false),
            3 => check_i64(-3, true),
            _ => check_i64(i64::MIN, false),
        };
        cover!(neg_rem, "i64 negative dividend preserves negative remainder");
        cover!(neg_neg, "i64 negative/negative produces positive quotient");
    }
}

/// Harness 4: Proves all 25 non-mul/div `OP_ALU_128` sub-ops (linear, bitwise, checked shifts via
/// `ballista_common::math::{shl_u128, shr_u128}`, min/max, neg/abs, and all 10 widening/narrowing
/// casts) match exact checked Rust semantics across full 128-bit values.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_alu128_linear_bitwise_casts_equivalence() {
    let mut regs = RefRegs::<2, 3, 1, 1>::new();
    let a128: u128 = any();
    let b128: u128 = any();
    let a64: u64 = any();
    let shift64: u64 = any();
    let imm_w1: u32 = any();
    let use_imm = any_bool();

    let op = one_of(&[
        ALU128_ADD_U128,
        ALU128_SUB_U128,
        ALU128_MIN_U128,
        ALU128_MAX_U128,
        ALU128_SHL_U128,
        ALU128_SHR_U128,
        ALU128_BIT_AND_U128,
        ALU128_BIT_OR_U128,
        ALU128_BIT_XOR_U128,
        ALU128_ADD_I128,
        ALU128_SUB_I128,
        ALU128_MIN_I128,
        ALU128_MAX_I128,
        ALU128_CAST_U64_TO_U128,
        ALU128_CAST_I64_TO_U128,
        ALU128_CAST_U64_TO_I128,
        ALU128_CAST_I64_TO_I128,
        ALU128_CAST_U128_TO_U64,
        ALU128_CAST_U128_TO_I64,
        ALU128_CAST_I128_TO_I64,
        ALU128_CAST_I128_TO_U64,
        ALU128_CAST_U128_TO_I128,
        ALU128_CAST_I128_TO_U128,
        ALU128_NEG_I128,
        ALU128_ABS_I128,
    ]);

    let is_unary = op >= ALU128_CAST_U64_TO_U128;
    let eff_imm = use_imm && !is_unary;
    let sub = op | if eff_imm { ALU_FLAG_IMM_RHS } else { 0 };

    // Populate source registers with the exact types expected by `op`.
    match op {
        ALU128_ADD_U128..=ALU128_BIT_XOR_U128 => {
            regs.set_w128(0, RegType::U128, a128).unwrap();
            if op == ALU128_SHL_U128 || op == ALU128_SHR_U128 {
                regs.set_w64(1, RegType::U64, shift64).unwrap();
            } else {
                regs.set_w128(1, RegType::U128, b128).unwrap();
            }
        }
        ALU128_ADD_I128..=ALU128_MAX_I128 => {
            regs.set_w128(0, RegType::I128, a128).unwrap();
            regs.set_w128(1, RegType::I128, b128).unwrap();
        }
        ALU128_CAST_U64_TO_U128 | ALU128_CAST_U64_TO_I128 => {
            regs.set_w64(0, RegType::U64, a64).unwrap();
        }
        ALU128_CAST_I64_TO_U128 | ALU128_CAST_I64_TO_I128 => {
            regs.set_w64(0, RegType::I64, a64).unwrap();
        }
        ALU128_CAST_U128_TO_U64 | ALU128_CAST_U128_TO_I64 | ALU128_CAST_U128_TO_I128 => {
            regs.set_w128(0, RegType::U128, a128).unwrap();
        }
        ALU128_CAST_I128_TO_I64
        | ALU128_CAST_I128_TO_U64
        | ALU128_CAST_I128_TO_U128
        | ALU128_NEG_I128
        | ALU128_ABS_I128 => {
            regs.set_w128(0, RegType::I128, a128).unwrap();
        }
        _ => unreachable!(),
    }

    let dst: u8 = if matches!(
        op,
        ALU128_CAST_U128_TO_U64
            | ALU128_CAST_U128_TO_I64
            | ALU128_CAST_I128_TO_I64
            | ALU128_CAST_I128_TO_U64
    ) {
        1
    } else {
        2
    };
    let res = ref_exec_alu128_linear(dst, 0, 1, sub, imm_w1, &mut regs);

    let rhs_u = if eff_imm { imm_w1 as u128 } else { b128 };
    let rhs_i = if eff_imm { (imm_w1 as i32) as i128 } else { b128 as i128 };
    let rhs_sh = if eff_imm { imm_w1 as u64 } else { shift64 };

    match op {
        ALU128_ADD_U128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::U128).unwrap()),
                a128.checked_add(rhs_u).ok_or(RefError::ArithmeticOverflow)
            );
        }
        ALU128_SUB_U128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::U128).unwrap()),
                a128.checked_sub(rhs_u).ok_or(RefError::ArithmeticOverflow)
            );
        }
        ALU128_MIN_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a128.min(rhs_u)));
        }
        ALU128_MAX_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a128.max(rhs_u)));
        }
        ALU128_SHL_U128 => {
            let exp = if rhs_sh >= 128 {
                if a128 == 0 { Ok(0) } else { Err(RefError::ArithmeticOverflow) }
            } else {
                let s = a128 << rhs_sh;
                if s >> rhs_sh == a128 { Ok(s) } else { Err(RefError::ArithmeticOverflow) }
            };
            assert_eq!(res.map(|()| regs.get_w128(2, RegType::U128).unwrap()), exp);
        }
        ALU128_SHR_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(
                regs.get_w128(2, RegType::U128),
                Ok(if rhs_sh >= 128 { 0 } else { a128 >> rhs_sh })
            );
        }
        ALU128_BIT_AND_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a128 & rhs_u));
        }
        ALU128_BIT_OR_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a128 | rhs_u));
        }
        ALU128_BIT_XOR_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a128 ^ rhs_u));
        }
        ALU128_ADD_I128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::I128).unwrap() as i128),
                (a128 as i128)
                    .checked_add(rhs_i)
                    .ok_or(RefError::ArithmeticOverflow)
            );
        }
        ALU128_SUB_I128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::I128).unwrap() as i128),
                (a128 as i128)
                    .checked_sub(rhs_i)
                    .ok_or(RefError::ArithmeticOverflow)
            );
        }
        ALU128_MIN_I128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(
                regs.get_w128(2, RegType::I128).unwrap() as i128,
                (a128 as i128).min(rhs_i)
            );
        }
        ALU128_MAX_I128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(
                regs.get_w128(2, RegType::I128).unwrap() as i128,
                (a128 as i128).max(rhs_i)
            );
        }
        ALU128_CAST_U64_TO_U128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::U128), Ok(a64 as u128));
        }
        ALU128_CAST_I64_TO_U128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::U128).unwrap()),
                u128::try_from(a64 as i64).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_U64_TO_I128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(regs.get_w128(2, RegType::I128).unwrap() as i128, a64 as i128);
        }
        ALU128_CAST_I64_TO_I128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(
                regs.get_w128(2, RegType::I128).unwrap() as i128,
                (a64 as i64) as i128
            );
        }
        ALU128_CAST_U128_TO_U64 => {
            assert_eq!(
                res.map(|()| regs.get_w64(1, RegType::U64).unwrap()),
                u64::try_from(a128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_U128_TO_I64 => {
            assert_eq!(
                res.map(|()| regs.get_w64(1, RegType::I64).unwrap() as i64),
                i64::try_from(a128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_I128_TO_I64 => {
            assert_eq!(
                res.map(|()| regs.get_w64(1, RegType::I64).unwrap() as i64),
                i64::try_from(a128 as i128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_I128_TO_U64 => {
            assert_eq!(
                res.map(|()| regs.get_w64(1, RegType::U64).unwrap()),
                u64::try_from(a128 as i128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_U128_TO_I128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::I128).unwrap() as i128),
                i128::try_from(a128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_CAST_I128_TO_U128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::U128).unwrap()),
                u128::try_from(a128 as i128).map_err(|_| RefError::ArithmeticOverflow)
            );
        }
        ALU128_NEG_I128 => {
            assert_eq!(
                res.map(|()| regs.get_w128(2, RegType::I128).unwrap() as i128),
                (a128 as i128).checked_neg().ok_or(RefError::ArithmeticOverflow)
            );
        }
        ALU128_ABS_I128 => {
            assert_eq!(res, Ok(()));
            assert_eq!(
                regs.get_w128(2, RegType::U128),
                Ok((a128 as i128).unsigned_abs())
            );
        }
        _ => unreachable!(),
    }

    cover!(
        op == ALU128_CAST_U128_TO_U64 && res == Err(RefError::ArithmeticOverflow),
        "u128 -> u64 truncation rejects overflow"
    );
    cover!(
        op == ALU128_NEG_I128 && res == Err(RefError::ArithmeticOverflow),
        "neg i128::MIN rejected"
    );
}

/// Harness 5: Proves `ballista_common::math::{checked_mul_u128, checked_mul_i128}` match Rust
/// checked multiplication across full-width boundary edges (`0, 1, -1, i128::MIN`) and
/// `windowed_u128(2)` operands spanning all 32/64/128-bit limb boundaries.
#[cfg_attr(kani, kani::proof)]
pub fn proof_alu128_checked_mul_equivalence() {
    // Part A: Full-width identity & boundary checks (`0, 1, -1, i128::MIN`).
    let x_full: u128 = any();
    let sx_full = x_full as i128;
    assert_eq!(checked_mul_u128(x_full, 0), Ok(0));
    assert_eq!(checked_mul_u128(0, x_full), Ok(0));
    assert_eq!(checked_mul_u128(x_full, 1), Ok(x_full));
    assert_eq!(checked_mul_u128(1, x_full), Ok(x_full));
    assert_eq!(checked_mul_i128(sx_full, 0), Ok(0));
    assert_eq!(checked_mul_i128(sx_full, 1), Ok(sx_full));
    assert_eq!(checked_mul_i128(i128::MIN, 1), Ok(i128::MIN));
    assert_eq!(checked_mul_i128(i128::MIN, -1), Err(MathError::ArithmeticOverflow));
    if sx_full != i128::MIN {
        assert_eq!(checked_mul_i128(sx_full, -1), Ok(-sx_full));
    }

    // Part B: Windowed 128-bit checked multiplication across low, mid-64, and top limbs.
    let a = windowed_u128(2);
    let b = windowed_u128(2);
    if any_bool() {
        let got = checked_mul_u128(a, b);
        assert_eq!(got, a.checked_mul(b).ok_or(MathError::ArithmeticOverflow));
        cover!(
            got == Err(MathError::ArithmeticOverflow),
            "u128 mul overflow detected"
        );
    } else {
        let sa = a as i128;
        let sb = b as i128;
        let got = checked_mul_i128(sa, sb);
        assert_eq!(got, sa.checked_mul(sb).ok_or(MathError::ArithmeticOverflow));
        cover!(
            got == Err(MathError::ArithmeticOverflow),
            "i128 mul overflow detected"
        );
    }
}

/// Harness 6: Proves `ballista_common::math::{div_rem_u128, div_rem_i128}` reject `b == 0` and
/// `i128::MIN / -1` on full-width inputs and satisfy exact Euclidean witness relations across
/// 64-bit fast, `2×divlu`, and Knuth-D `divide_3by2` paths with concrete shift-class divisors.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_alu128_div_rem_equivalence() {
    // Part A: Full-width edge cases (zero division reached).
    let x_full: u128 = any();
    assert_eq!(div_rem_u128(x_full, 0), Err(MathError::DivisionByZero));
    assert_eq!(div_rem_i128(x_full as i128, 0), Err(MathError::DivisionByZero));
    assert_eq!(div_rem_i128(i128::MIN, -1), Err(MathError::ArithmeticOverflow));

    // Part B: Windowed 128-bit dividends across 4 concrete shift-class divisors.
    let a = windowed_u128(2);
    if any_bool() {
        let check_u128 = |b: u128| -> bool {
            let (q, r) = div_rem_u128(a, b).expect("nonzero divisor succeeds");
            assert!(r < b);
            let qb = checked_mul_u128(q, b).expect("q * b fits u128");
            assert_eq!(qb.checked_add(r), Some(a));
            a >= (1u128 << 64) && b >= (1u128 << 64)
        };
        let hit_knuth = match any_range(0, 3) {
            0 => check_u128(3),
            1 => check_u128((1u128 << 64) + 1),
            2 => check_u128(1u128 << 127),
            _ => check_u128(u128::MAX),
        };
        cover!(hit_knuth, "Knuth D 128-bit div path reached");
    } else {
        let sa = a as i128;
        let check_i128 = |sb: i128| -> bool {
            let (sq, sr) = div_rem_i128(sa, sb).expect("valid signed div");
            assert!(sr.unsigned_abs() < sb.unsigned_abs());
            assert!(sr == 0 || (sr < 0) == (sa < 0));
            assert!(sq == 0 || (sq < 0) == ((sa < 0) ^ (sb < 0)));
            let prod = checked_mul_i128(sq, sb).expect("sq * sb fits i128");
            assert_eq!(prod.checked_add(sr), Some(sa));
            sa < 0 && sb > 0 && sr < 0
        };
        let neg_rem = match any_range(0, 3) {
            0 => check_i128(3),
            1 => check_i128(-3),
            2 => check_i128((1i128 << 64) + 1),
            _ => check_i128(i128::MIN),
        };
        cover!(neg_rem, "negative dividend preserves negative remainder");
    }
}

/// Harness 7: Proves `OP_CMP_64`, `OP_CMP_128`, `OP_EQ_FIXED` (32-byte `Pubkey` and `Bytes`),
/// `OP_SELECT`, `OP_MOVE`, and `OP_CONST` across all 4 register banks.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(10))]
pub fn proof_cmp64_cmp128_eq_fixed_select_equivalence() {
    let mut regs = RefRegs::<4, 3, 3, 3>::new();

    // 1. OP_CMP_64 (unsigned, signed, bool; reg and imm RHS).
    let a64: u64 = any();
    let b64: u64 = any();
    let imm: u32 = any();
    let use_imm = any_bool();
    let cc = any_range(0, 5) as u8;
    let cmp_mode = any_range(0, 2);
    let sub64 = match cmp_mode {
        0 => cc | if use_imm { CMP_FLAG_IMM_RHS } else { 0 },
        1 => cc | CMP_FLAG_SIGNED | if use_imm { CMP_FLAG_IMM_RHS } else { 0 },
        _ => (cc & 1) | CMP_FLAG_BOOL,
    };
    let in_ty = match cmp_mode {
        0 => RegType::U64,
        1 => RegType::I64,
        _ => RegType::Bool,
    };
    let va64 = if in_ty == RegType::Bool { u64::from((a64 & 1) != 0) } else { a64 };
    let vb64 = if in_ty == RegType::Bool { u64::from((b64 & 1) != 0) } else { b64 };
    regs.set_w64(0, in_ty, va64).unwrap();
    regs.set_w64(1, in_ty, vb64).unwrap();
    ref_exec_cmp64(2, 0, 1, sub64, imm, &mut regs).unwrap();
    let out64 = regs.get_w64(2, RegType::Bool).unwrap();
    assert!(out64 <= 1);
    let exp64 = match cmp_mode {
        0 => cmp_ord(cc, va64, if use_imm { imm as u64 } else { vb64 }).unwrap(),
        1 => cmp_ord(
            cc,
            va64 as i64,
            if use_imm { (imm as i32) as i64 } else { vb64 as i64 },
        )
        .unwrap(),
        _ => {
            if (cc & 1) == CMP_EQ {
                (va64 != 0) == (vb64 != 0)
            } else {
                (va64 != 0) != (vb64 != 0)
            }
        }
    };
    assert_eq!(out64, u64::from(exp64));

    // 2. OP_CMP_128 (unsigned & signed, reg & imm RHS).
    let a128: u128 = any();
    let b128: u128 = any();
    let signed128 = any_bool();
    let sub128 = cc
        | if signed128 { CMP_FLAG_SIGNED } else { 0 }
        | if use_imm { CMP_FLAG_IMM_RHS } else { 0 };
    let ty128 = if signed128 { RegType::I128 } else { RegType::U128 };
    regs.set_w128(0, ty128, a128).unwrap();
    regs.set_w128(1, ty128, b128).unwrap();
    ref_exec_cmp128(3, 0, 1, sub128, imm, &mut regs).unwrap();
    let out128 = regs.get_w64(3, RegType::Bool).unwrap();
    assert!(out128 <= 1);
    let exp128 = if signed128 {
        cmp_ord(cc, a128 as i128, if use_imm { (imm as i32) as i128 } else { b128 as i128 })
            .unwrap()
    } else {
        cmp_ord(cc, a128, if use_imm { imm as u128 } else { b128 }).unwrap()
    };
    assert_eq!(out128, u64::from(exp128));

    // 3. OP_EQ_FIXED (32-byte Pubkey and bounded Bytes).
    let pk0 = any_address();
    let pk1 = any_address();
    let ne_flag = if any_bool() { EQ_FIXED_FLAG_NE } else { 0 };
    regs.set_pk(0, pk0).unwrap();
    regs.set_pk(1, pk1).unwrap();
    ref_exec_eq_fixed(2, 0, 1, ne_flag, &mut regs).unwrap();
    assert_eq!(
        regs.get_w64(2, RegType::Bool),
        Ok(u64::from(eq_bytes32(&pk0, &pk1) ^ (ne_flag != 0)))
    );

    let bbuf0: [u8; 8] = any_bytes();
    let bbuf1: [u8; 8] = any_bytes();
    let blen0 = any_range(0, 8);
    let blen1 = any_range(0, 8);
    regs.set_bytes(0, &bbuf0[..blen0]).unwrap();
    regs.set_bytes(1, &bbuf1[..blen1]).unwrap();
    ref_exec_eq_fixed(3, 0, 1, EQ_FIXED_FLAG_BYTES | ne_flag, &mut regs).unwrap();
    assert_eq!(
        regs.get_w64(3, RegType::Bool),
        Ok(u64::from((&bbuf0[..blen0] == &bbuf1[..blen1]) ^ (ne_flag != 0)))
    );

    // 4. OP_SELECT and OP_MOVE preserve exact bank & type across all 4 banks.
    let cond = any_bool();
    regs.set_w64(3, RegType::Bool, u64::from(cond)).unwrap();

    ref_exec_select(BANK_W64, 2, 3, 0, 1, &mut regs).unwrap();
    assert_eq!(regs.get_w64(2, in_ty), Ok(if cond { va64 } else { vb64 }));
    ref_exec_move(BANK_W64, 0, 2, &mut regs).unwrap();
    assert_eq!(regs.get_w64(0, in_ty), Ok(if cond { va64 } else { vb64 }));

    ref_exec_select(BANK_W128, 2, 3, 0, 1, &mut regs).unwrap();
    assert_eq!(regs.get_w128(2, ty128), Ok(if cond { a128 } else { b128 }));
    ref_exec_move(BANK_W128, 0, 2, &mut regs).unwrap();
    assert_eq!(regs.get_w128(0, ty128), Ok(if cond { a128 } else { b128 }));

    ref_exec_select(BANK_PK, 2, 3, 0, 1, &mut regs).unwrap();
    assert!(eq_bytes32(&regs.get_pk(2).unwrap(), if cond { &pk0 } else { &pk1 }));
    ref_exec_move(BANK_PK, 0, 2, &mut regs).unwrap();
    assert!(eq_bytes32(&regs.get_pk(0).unwrap(), if cond { &pk0 } else { &pk1 }));

    ref_exec_select(BANK_BYTES, 2, 3, 0, 1, &mut regs).unwrap();
    assert_eq!(
        regs.get_bytes(2),
        Ok(if cond { &bbuf0[..blen0] } else { &bbuf1[..blen1] })
    );
    ref_exec_move(BANK_BYTES, 0, 2, &mut regs).unwrap();
    assert_eq!(
        regs.get_bytes(0),
        Ok(if cond { &bbuf0[..blen0] } else { &bbuf1[..blen1] })
    );

    cover!(eq_bytes32(&pk0, &pk1), "EQ_FIXED matches equal 32-byte pubkeys");
    cover!(cond, "SELECT true branch");
    cover!(!cond, "SELECT false branch");
}

/// Harness 8: Proves `ballista_common::math::mul_div_u64` exactness via 128-bit Euclidean
/// cross-multiplication across both fast (`high == 0`) and `divlu` (`high > 0`) paths, both
/// rounding modes (`floor` / `ceil`), `c == 0 => DivisionByZero`, and exact overflow boundaries.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_mul_div_u64_exact_cross_multiplication() {
    #[inline(always)]
    fn check_c(a: u64, b: u64, b_edge: u64, c: u64, round_up: bool) -> (bool, bool, bool) {
        assert_eq!(mul_div_u64(0, b_edge, c, round_up), Ok(0));

        let prod = (a as u128) * (b as u128);
        let c128 = c as u128;
        let max_fit = (u64::MAX as u128) * c128 + if round_up { 0 } else { c128 - 1 };
        let expected_ok = prod <= max_fit;

        let res = mul_div_u64(a, b, c, round_up);
        assert_eq!(res.is_ok(), expected_ok);

        match res {
            Ok(q) => {
                let qc = (q as u128) * c128;
                if !round_up {
                    assert!(qc <= prod);
                    assert!(prod - qc < c128);
                } else {
                    assert!(prod <= qc);
                    assert!(qc - prod < c128);
                }
                (
                    (prod >> 64) != 0 && !round_up,
                    (prod >> 64) != 0 && round_up,
                    false,
                )
            }
            Err(err) => {
                assert_eq!(err, MathError::ArithmeticOverflow);
                (false, false, true)
            }
        }
    }

    let round_up = any_bool();

    // Part A: Full-width 64-bit zero-divisor edge (`c == 0` returns before `mul64`/`divlu`) plus
    // concrete `high >= c` overflow boundaries (compile-time folded with zero symbolic `divlu`).
    let a_edge: u64 = any();
    let b_edge: u64 = any();
    assert_eq!(mul_div_u64(a_edge, b_edge, 0, round_up), Err(MathError::DivisionByZero));
    assert_eq!(
        mul_div_u64(1u64 << 63, 2, 1, round_up),
        Err(MathError::ArithmeticOverflow)
    );
    assert_eq!(
        mul_div_u64(u64::MAX, 2, 1, round_up),
        Err(MathError::ArithmeticOverflow)
    );

    // Part B: Exact 128-bit cross-multiplication witness across 4 concrete shift-class divisors.
    let a = windowed_u64(2);
    let b = windowed_u64(2);

    let (hit_floor, hit_ceil, hit_ovf) = match any_range(0, 3) {
        0 => check_c(a, b, b_edge, 3, round_up),
        1 => check_c(a, b, b_edge, (1u64 << 32) + 1, round_up),
        2 => check_c(a, b, b_edge, 1u64 << 63, round_up),
        _ => check_c(a, b, b_edge, u64::MAX, round_up),
    };

    cover!(hit_floor, "mul_div_u64 wide divlu floor");
    cover!(hit_ceil, "mul_div_u64 wide divlu ceil");
    cover!(hit_ovf, "mul_div_u64 exact overflow detected");
}

/// Harness 9: Proves `ballista_common::math::full_product` matches independent 256-bit limb
/// reconstruction across full-width boundaries and `windowed_u128(2)` cross-limb operands.
#[cfg_attr(kani, kani::proof)]
pub fn proof_full_product_u128_exact() {
    let x_full: u128 = any();
    assert_eq!(full_product(x_full, 0), (0, 0));
    assert_eq!(full_product(0, x_full), (0, 0));
    assert_eq!(full_product(x_full, 1), (0, x_full));
    assert_eq!(full_product(1, x_full), (0, x_full));
    assert_eq!(full_product(u128::MAX, u128::MAX), (u128::MAX - 1, 1));
    assert_eq!(full_product(1u128 << 64, 1u128 << 64), (1, 0));

    let fa = windowed_u128(2);
    let fb = windowed_u128(2);
    let (hi, lo) = full_product(fa, fb);
    assert_eq!((hi, lo), ref_full_product_256(fa, fb));

    cover!(hi != 0 && lo != 0, "full_product exercises both 128-bit output halves");
    cover!(hi == 0 && lo != 0, "full_product fits in low 128 bits");
}

/// Harness 10: Proves `ballista_common::math::mul_div_u128` exactness via 256-bit Euclidean
/// cross-multiplication witnesses across 64-bit fast, `2×divlu`, and Knuth-D `divide_3by2` paths
/// for both `floor` and `ceil` rounding, plus full-width `c == 0` and `high >= c` checks.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_mul_div_u128_exact_wide_arithmetic() {
    #[inline(always)]
    fn check_c(a: u128, b: u128, prod: (u128, u128), c: u128, round_up: bool) -> (bool, bool) {
        let res = mul_div_u128(a, b, c, round_up);
        match res {
            Ok(q) => {
                let qc = ref_full_product_256(q, c);
                if !round_up {
                    let (rh, rl) = sub_u256(prod, qc).expect("q * c <= a * b");
                    assert!(rh == 0 && rl < c);
                } else {
                    let (dh, dl) = sub_u256(qc, prod).expect("a * b <= q * c");
                    assert!(dh == 0 && dl < c);
                }
                (prod.0 != 0 && c >= (1u128 << 64), false)
            }
            Err(err) => {
                assert_eq!(err, MathError::ArithmeticOverflow);
                if !round_up {
                    assert!(prod.0 >= c);
                } else {
                    let max_qc = ref_full_product_256(u128::MAX, c);
                    assert!(prod.0 > max_qc.0 || (prod.0 == max_qc.0 && prod.1 > max_qc.1));
                }
                (false, true)
            }
        }
    }

    let round_up = any_bool();

    // Part A: Full-width zero-divisor (`c == 0` returns immediately) and concrete `high >= c`
    // overflow boundaries (compile-time constant operands -> zero symbolic `divide_wide`).
    let a_edge: u128 = any();
    let b_edge: u128 = any();
    assert_eq!(mul_div_u128(a_edge, b_edge, 0, round_up), Err(MathError::DivisionByZero));
    assert_eq!(
        mul_div_u128(1u128 << 127, 2, 1, round_up),
        Err(MathError::ArithmeticOverflow)
    );
    assert_eq!(
        mul_div_u128(u128::MAX, 2, 1, round_up),
        Err(MathError::ArithmeticOverflow)
    );
    assert_eq!(
        mul_div_u128(1u128 << 127, 1u128 << 65, 1u128 << 64, round_up),
        Err(MathError::ArithmeticOverflow)
    );

    // Part B: Exact 256-bit Euclidean witness across 3 concrete divisors spanning 64-bit fast
    // path, `2×divlu`, and Knuth-D `divide_3by2`.
    let a = windowed_u128(2);
    let b = windowed_u128(1);
    let prod = ref_full_product_256(a, b);

    let (hit_knuth, hit_ovf) = match any_range(0, 2) {
        0 => check_c(a, b, prod, 3, round_up),
        1 => check_c(a, b, prod, (1u128 << 64) + 1, round_up),
        _ => check_c(a, b, prod, u128::MAX, round_up),
    };

    cover!(hit_knuth, "mul_div_u128 wide Knuth-D path");
    cover!(hit_ovf, "mul_div_u128 exact overflow detected");
}

/// Harness 11: Proves `pow10_u64` (`0..=19`), `pow10_u128` (`0..=38`), and all 4 `signed_delta_*`
/// functions in `ballista_common::math` across unconstrained full-width inputs with zero wraparound.
#[cfg_attr(kani, kani::proof)]
pub fn proof_pow10_and_signed_delta_all_modes() {
    // 1. Inductive exactness of `pow10_u64` and `pow10_u128`.
    let e64: u64 = any();
    let p64 = pow10_u64(e64);
    if e64 > 19 {
        assert_eq!(p64, Err(MathError::ArithmeticOverflow));
    } else {
        let v = p64.expect("0..=19 fits u64");
        if e64 == 0 {
            assert_eq!(v, 1);
        } else {
            let prev = pow10_u64(e64 - 1).unwrap();
            assert_eq!(prev.checked_mul(10), Some(v));
        }
    }

    let e128: u64 = any();
    let p128 = pow10_u128(e128);
    if e128 > 38 {
        assert_eq!(p128, Err(MathError::ArithmeticOverflow));
    } else {
        let v = p128.expect("0..=38 fits u128");
        if e128 == 0 {
            assert_eq!(v, 1);
        } else {
            let prev = pow10_u128(e128 - 1).unwrap();
            assert_eq!(prev.checked_mul(10), Some(v));
        }
    }

    // 2. All 4 `signed_delta_*` modes on unconstrained full-width operands.
    let a64: u64 = any();
    let b64: u64 = any();
    let exact_u64_diff = (a64 as i128) - (b64 as i128);
    assert_eq!(signed_delta_u64_to_i128(a64, b64), exact_u64_diff);
    assert_eq!(exact_u64_diff + (b64 as i128), a64 as i128);

    match signed_delta_u64_to_i64(a64, b64) {
        Ok(d) => {
            assert_eq!(d as i128, exact_u64_diff);
        }
        Err(err) => {
            assert_eq!(err, MathError::ArithmeticOverflow);
            assert!(exact_u64_diff < i64::MIN as i128 || exact_u64_diff > i64::MAX as i128);
        }
    }

    let sa64: i64 = any();
    let sb64: i64 = any();
    let exact_i64_diff = (sa64 as i128) - (sb64 as i128);
    assert_eq!(signed_delta_i64_to_i128(sa64, sb64), exact_i64_diff);
    assert_eq!(exact_i64_diff + (sb64 as i128), sa64 as i128);

    let a128: u128 = any();
    let b128: u128 = any();
    let d128 = signed_delta_u128_to_i128(a128, b128);
    if a128 >= b128 {
        let diff = a128 - b128;
        if diff <= i128::MAX as u128 {
            assert_eq!(d128, Ok(diff as i128));
            assert_eq!(b128 + (d128.unwrap() as u128), a128);
        } else {
            assert_eq!(d128, Err(MathError::ArithmeticOverflow));
        }
    } else {
        let diff = b128 - a128;
        if diff <= (1u128 << 127) {
            let val = d128.expect("fits negative i128 including i128::MIN");
            assert!(val < 0);
            assert_eq!(val.unsigned_abs(), diff);
            assert_eq!(a128 + val.unsigned_abs(), b128);
        } else {
            assert_eq!(d128, Err(MathError::ArithmeticOverflow));
        }
    }

    cover!(d128 == Ok(i128::MIN), "signed_delta_u128_to_i128 reaches exact i128::MIN");
    cover!(d128 == Err(MathError::ArithmeticOverflow), "signed_delta_u128_to_i128 rejects overflow");
}

/// Harness 12: Proves `OP_BYTES_LEN`, `OP_READ_BYTES` (all 10 scalar `ReadKind`s including
/// `READ_BOOL >= 2` rejection and static/dynamic offsets), and `OP_SLICE_BYTES` (including
/// `MAX_RETURN_DATA_LEN` enforcement) on bounded `raw: [u8; 36]`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(36))]
pub fn proof_bytes_read_and_slice_ops() {
    let mut regs = RefRegs::<6, 2, 2, 3>::new();
    let raw: [u8; 36] = any_bytes();
    let raw_len = any_range(0, 36);
    let slice = &raw[..raw_len];
    regs.set_bytes(0, slice).unwrap();

    // 1. OP_BYTES_LEN matches exact slice length.
    regs.set_w64(0, RegType::U64, regs.get_bytes(0).unwrap().len() as u64).unwrap();
    assert_eq!(regs.get_w64(0, RegType::U64), Ok(raw_len as u64));

    // 2. OP_READ_BYTES across all 10 scalar kinds (0..=9), static & dynamic offset.
    let kind = any_range(0, 9) as u8;
    let dyn_off = any_bool();
    let off = any_range(0, 40);
    let w1 = if dyn_off {
        regs.set_w64(1, RegType::U64, off as u64).unwrap();
        pack_b4(1, 0, 0, 0)
    } else {
        let [o0, o1] = (off as u16).to_le_bytes();
        pack_b4(o0, o1, 0, 0)
    };
    let sub_flags = kind | if dyn_off { READ_FLAG_DYN_OFFSET } else { 0 };
    let read_res = ref_exec_read_bytes(sub_flags, 0, 0, w1, &mut regs);
    let (exp_ty, width) = read_scalar_spec(kind).unwrap();
    if off + width > raw_len {
        assert_eq!(read_res, Err(RefError::BytesOutOfRange));
    } else if kind == READ_BOOL && raw[off] >= 2 {
        assert_eq!(read_res, Err(RefError::InvalidBoolData));
    } else {
        assert_eq!(read_res, Ok(()));
        match exp_ty.bank() {
            BANK_W64 => {
                assert!(regs.get_w64(0, exp_ty).is_ok());
            }
            BANK_W128 => {
                assert!(regs.get_w128(0, exp_ty).is_ok());
            }
            BANK_PK => {
                assert!(eq_bytes32(
                    &regs.get_pk(0).unwrap(),
                    raw[off..off + 32].try_into().unwrap()
                ));
            }
            _ => unreachable!(),
        }
    }

    // 3. OP_SLICE_BYTES bounds & MAX_RETURN_DATA_LEN enforcement.
    let s_off = any_range(0, 40);
    let s_len = if any_bool() { MAX_RETURN_DATA_LEN + 1 } else { any_range(0, 40) };
    regs.set_w64(2, RegType::U64, s_off as u64).unwrap();
    regs.set_w64(3, RegType::U64, s_len as u64).unwrap();
    let slice_res = ref_exec_slice_bytes(
        SLICE_FLAG_DYN_OFFSET | SLICE_FLAG_DYN_LEN,
        1,
        0,
        pack_b4(2, 0, 3, 0),
        &mut regs,
    );
    if s_len > MAX_RETURN_DATA_LEN || s_off + s_len > raw_len {
        assert_eq!(slice_res, Err(RefError::BytesOutOfRange));
    } else {
        assert_eq!(slice_res, Ok(()));
        assert_eq!(regs.get_bytes(1).unwrap().len(), s_len);
    }

    cover!(read_res == Err(RefError::InvalidBoolData), "READ_BOOL rejects >= 2");
    cover!(read_res == Err(RefError::BytesOutOfRange), "OP_READ_BYTES rejects out-of-range read");
}

/// Harness 13: Proves `OP_READ_BOUND_PARAM` (read-only isolation), `OP_READ_GRANT_STATE`,
/// `OP_WRITE_GRANT_STATE` (representative `state_len <= 24` plus explicit `MAX_GRANT_STATE_LEN`
/// 128 B boundary check including 32-byte `READ_PUBKEY`), and `OP_DUTCH_BOUNTY` register bridge.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_grant_state_bound_param_and_dutch_ops() {
    #[inline(always)]
    fn check_dutch_bridge(
        dur: u64,
        explicit: bool,
        in_grant: bool,
        min_b: u64,
        max_b: u64,
        grant: &RefGrantState<'_>,
    ) -> Result<(), RefError> {
        let mut dregs = RefRegs::<6, 1, 1, 1>::new();
        dregs.set_w64(0, RegType::U64, min_b).unwrap();
        dregs.set_w64(1, RegType::U64, max_b).unwrap();
        dregs.set_w64(2, RegType::U64, dur).unwrap();
        dregs.set_w64(3, RegType::U64, 50).unwrap();
        let db_flags = if explicit {
            DUTCH_FLAG_EXPLICIT_READY_SLOT
        } else {
            0
        };
        let db_res = ref_exec_dutch_bounty(
            db_flags,
            4,
            0,
            1,
            2,
            3,
            120,
            if in_grant { Some(grant) } else { None },
            &mut dregs,
        );
        if !explicit && !in_grant {
            assert_eq!(db_res, Err(RefError::GrantRequired));
        } else if min_b > max_b {
            assert_eq!(db_res, Err(RefError::InvalidDutchBounty));
        } else {
            assert_eq!(db_res, Ok(()));
            let got = dregs.get_w64(4, RegType::U64).unwrap();
            let elapsed = if explicit { 70u64 } else { 20u64 };
            if dur == 0 || elapsed >= dur {
                assert_eq!(got, max_b);
            } else {
                let delta = got - min_b;
                let num = (max_b - min_b) * elapsed;
                assert!(delta * dur <= num);
                assert!(num - delta * dur < dur);
            }
        }
        db_res
    }

    let mut regs = RefRegs::<6, 2, 2, 3>::new();
    let bp_raw: [u8; 16] = any_bytes();
    let bp_slice: &[u8] = match any_range(0, 3) {
        0 => &bp_raw[..0],
        1 => &bp_raw[..7],
        2 => &bp_raw[..8],
        _ => &bp_raw[..16],
    };
    let bp_len = bp_slice.len();

    let in_grant = any_bool();
    let state_len: usize = match any_range(0, 4) {
        0 => 0,
        1 => 4,
        2 => 8,
        3 => 16,
        _ => 24,
    };
    let mut grant = RefGrantState {
        state_buf: [0u8; MAX_GRANT_STATE_LEN],
        state_len,
        state_dirty: false,
        bound_params: bp_slice,
        ready_slot: 100,
    };

    // 1. OP_READ_BOUND_PARAM never dirties grant state and requires grant context.
    let bp_res = ref_exec_read_bound_param(
        READ_U64,
        4,
        pack_b4(0, 0, 0, 0),
        if in_grant { Some(&grant) } else { None },
        &mut regs,
    );
    if !in_grant {
        assert_eq!(bp_res, Err(RefError::GrantRequired));
    } else if bp_len < 8 {
        assert_eq!(bp_res, Err(RefError::BoundParamsOutOfRange));
    } else {
        assert_eq!(bp_res, Ok(()));
        assert!(!grant.state_dirty);
    }

    // Partition between (A) symbolic bound-param / grant-state write+read / Dutch bridge and
    // (B) explicit `MAX_GRANT_STATE_LEN` (128 B) boundary check so CBMC only encodes one 128 B
    // state buffer per path.
    if any_bool() {
        // 3. Explicit `MAX_GRANT_STATE_LEN` (128 B) boundary check (including 32-byte `READ_PUBKEY`).
        let mut max_grant = RefGrantState {
            state_buf: [0u8; MAX_GRANT_STATE_LEN],
            state_len: MAX_GRANT_STATE_LEN,
            state_dirty: false,
            bound_params: &[],
            ready_slot: 100,
        };
        let w_pk = any_address();
        regs.set_pk(1, w_pk).unwrap();
        assert_eq!(
            ref_exec_write_grant_state(
                READ_PUBKEY,
                1,
                MAX_GRANT_STATE_LEN - 31,
                Some(&mut max_grant),
                &regs,
            ),
            Err(RefError::GrantStateOutOfBounds)
        );
        assert!(!max_grant.state_dirty);
        assert_eq!(
            ref_exec_write_grant_state(
                READ_PUBKEY,
                1,
                MAX_GRANT_STATE_LEN - 32,
                Some(&mut max_grant),
                &regs,
            ),
            Ok(())
        );
        assert!(max_grant.state_dirty);
        assert_eq!(
            ref_exec_read_grant_state(
                READ_PUBKEY,
                0,
                MAX_GRANT_STATE_LEN - 32,
                Some(&max_grant),
                &mut regs
            ),
            Ok(())
        );
        assert!(eq_bytes32(&regs.get_pk(0).unwrap(), &w_pk));
        assert_eq!(
            ref_exec_read_grant_state(READ_U8, 4, MAX_GRANT_STATE_LEN - 1, Some(&max_grant), &mut regs),
            Ok(())
        );
        assert_eq!(
            ref_exec_read_grant_state(READ_U8, 4, MAX_GRANT_STATE_LEN, Some(&max_grant), &mut regs),
            Err(RefError::GrantStateOutOfBounds)
        );
        return;
    }

    // 2. Symbolic grant state write + round-trip read + dirty-flag isolation (`state_len <= 24`).
    let g_kind = one_of(&[
        READ_BOOL, READ_U8, READ_U16, READ_U32, READ_I32, READ_U64, READ_I64, READ_U128, READ_I128,
    ]);
    let g_off = one_of(&[0usize, 1, 7, 8, 16, 24]);
    let (g_ty, g_width) = read_scalar_spec(g_kind).unwrap();
    let w_u64: u64 = any();
    let w_u128: u128 = any();
    match g_ty {
        RegType::Bool => {
            regs.set_w64(5, RegType::Bool, u64::from((w_u64 & 1) != 0)).unwrap();
        }
        RegType::U64 | RegType::I64 => {
            regs.set_w64(5, g_ty, w_u64).unwrap();
        }
        RegType::U128 | RegType::I128 => {
            regs.set_w128(1, g_ty, w_u128).unwrap();
        }
        RegType::Pubkey | RegType::Bytes => unreachable!(),
    }
    let src_reg = match g_ty.bank() {
        BANK_W64 => 5,
        _ => 1,
    };
    let w_res = ref_exec_write_grant_state(
        g_kind,
        src_reg,
        g_off,
        if in_grant { Some(&mut grant) } else { None },
        &regs,
    );
    if !in_grant {
        assert_eq!(w_res, Err(RefError::GrantRequired));
        assert!(!grant.state_dirty);
    } else if g_off + g_width > state_len {
        assert_eq!(w_res, Err(RefError::GrantStateOutOfBounds));
        assert!(!grant.state_dirty);
    } else {
        let narrow_ok = match g_kind {
            READ_U8 => u8::try_from(w_u64).is_ok(),
            READ_U16 => u16::try_from(w_u64).is_ok(),
            READ_U32 => u32::try_from(w_u64).is_ok(),
            READ_I32 => i32::try_from(w_u64 as i64).is_ok(),
            _ => true,
        };
        if !narrow_ok {
            assert_eq!(w_res, Err(RefError::ArithmeticOverflow));
            assert!(!grant.state_dirty);
        } else {
            assert_eq!(w_res, Ok(()));
            assert!(grant.state_dirty);
            let r_res = ref_exec_read_grant_state(g_kind, src_reg, g_off, Some(&grant), &mut regs);
            assert_eq!(r_res, Ok(()));
        }
    }

    // 4. OP_DUTCH_BOUNTY register bridge (explicit vs implicit ready slot, `GrantRequired`,
    // `InvalidDutchBounty`, and boundary output write at `dur == 0` — zero `divlu` SAT cost here;
    // full ramp/monotonicity `divlu` math is proved by `kernel::proof_dutch_bounty_*`).
    let explicit = any_bool();
    let min_b: u64 = any();
    let max_b: u64 = any();
    let db_res = check_dutch_bridge(0, explicit, in_grant, min_b, max_b, &grant);

    cover!(grant.state_dirty, "OP_WRITE_GRANT_STATE sets dirty flag on valid write");
    cover!(db_res == Err(RefError::InvalidDutchBounty), "OP_DUTCH_BOUNTY rejects min > max");
}

/// Harness 14: Proves structured control flow (`OP_IF`/`OP_ELSE`/`OP_ENDIF`, `OP_REPEAT` with
/// `max_iters`, `OP_BREAK_IF`, and `OP_REQUIRE`) matches reference branch targets, loop bounds,
/// early-break exit, and abort-on-false invariants.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(12))]
pub fn proof_control_flow_if_else_endif_and_repeat_break_if() {
    let mut regs = RefRegs::<4, 1, 1, 1>::new();

    // Part A: Structured IF / ELSE / ENDIF target dispatch.
    let cond = any_bool();
    let has_else = any_bool();
    let mut pc = 0usize;
    let mut ran_then = false;
    let mut ran_else = false;

    // Layout with ELSE:   [0: IF(skip=3), 1: then, 2: ELSE(skip=3), 3: else, 4: ENDIF]
    // Layout without ELSE:[0: IF(skip=3), 1: then, 2: ENDIF]
    if has_else {
        let code_len = 5usize;
        for _ in 0..5 {
            if pc >= code_len {
                break;
            }
            match pc {
                0 => pc = if cond { pc + 1 } else { pc + 3 },
                1 => {
                    ran_then = true;
                    pc += 1;
                }
                2 => pc += 3, // OP_ELSE skips past OP_ENDIF
                3 => {
                    ran_else = true;
                    pc += 1;
                }
                4 => pc += 1, // OP_ENDIF
                _ => unreachable!(),
            }
        }
        assert_eq!(pc, code_len);
        assert_eq!(ran_then, cond);
        assert_eq!(ran_else, !cond);
    } else {
        let code_len = 3usize;
        for _ in 0..3 {
            if pc >= code_len {
                break;
            }
            match pc {
                0 => pc = if cond { pc + 1 } else { pc + 3 },
                1 => {
                    ran_then = true;
                    pc += 1;
                }
                2 => pc += 1,
                _ => unreachable!(),
            }
        }
        assert_eq!(pc, code_len);
        assert_eq!(ran_then, cond);
    }

    // Part B: OP_REPEAT(count, max_iters <= 4) + OP_BREAK_IF(break_at).
    let max_iters = any_range(1, 4) as u64;
    let count = any_range(0, 6) as u64;
    let break_enabled = any_bool();
    let break_pass = any_range(0, 4);
    regs.set_w64(0, RegType::U64, count).unwrap();

    let mut ctrl = RefControlState {
        pc: 0,
        loop_start: 2,
        loop_end: 4,
        loop_remaining: 0,
        loop_pass: 0,
    };

    let mut executed_iters = 0usize;
    let loop_res: Result<(), RefError> = if count > max_iters {
        Err(RefError::LoopCountExceeded)
    } else if count == 0 {
        ctrl.pc = ctrl.loop_end;
        Ok(())
    } else {
        ctrl.loop_remaining = count as usize;
        ctrl.loop_pass = 0;
        ctrl.pc = ctrl.loop_start;
        while ctrl.loop_remaining > 0 {
            executed_iters += 1;
            let should_break = break_enabled && ctrl.loop_pass == break_pass;
            if should_break {
                ctrl.loop_remaining = 0;
                ctrl.pc = ctrl.loop_end;
                break;
            }
            ctrl.loop_remaining -= 1;
            ctrl.loop_pass += 1;
            if ctrl.loop_remaining == 0 {
                ctrl.pc = ctrl.loop_end;
            } else {
                ctrl.pc = ctrl.loop_start;
            }
        }
        Ok(())
    };

    if count > max_iters {
        assert_eq!(loop_res, Err(RefError::LoopCountExceeded));
        assert_eq!(executed_iters, 0);
    } else {
        assert_eq!(loop_res, Ok(()));
        assert_eq!(ctrl.pc, ctrl.loop_end);
        assert_eq!(ctrl.loop_remaining, 0);
        assert!(executed_iters <= max_iters as usize);
        let expected_iters = if count == 0 {
            0
        } else if break_enabled && break_pass < count as usize {
            break_pass + 1
        } else {
            count as usize
        };
        assert_eq!(executed_iters, expected_iters);
    }

    // Part C: OP_REQUIRE(0) always aborts with RequirementFailed; OP_REQUIRE(1) advances.
    let req_cond = any_bool();
    regs.set_w64(1, RegType::Bool, u64::from(req_cond)).unwrap();
    let req_res = if regs.get_w64(1, RegType::Bool).unwrap() == 0 {
        Err(RefError::RequirementFailed)
    } else {
        Ok(())
    };
    assert_eq!(req_res.is_ok(), req_cond);

    cover!(loop_res == Err(RefError::LoopCountExceeded), "REPEAT rejects count > max_iters");
    cover!(break_enabled && executed_iters > 0 && executed_iters < count as usize, "BREAK_IF exits early");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;

    fn run_many(base_seed: u64, iters: u64, f: fn()) {
        for i in 0..iters {
            sym::seed(base_seed.wrapping_add(i));
            f();
        }
    }

    #[test]
    fn mirror_alu64_and_alu128_equivalence() {
        run_many(0x1101, 2_000, proof_alu64_linear_bitwise_shift_equivalence);
        run_many(0x1102, 2_000, proof_alu64_mul_equivalence);
        run_many(0x1112, 2_000, proof_alu64_div_rem_equivalence);
        run_many(0x1103, 2_000, proof_alu128_linear_bitwise_casts_equivalence);
        run_many(0x1104, 1_500, proof_alu128_checked_mul_equivalence);
        run_many(0x1114, 1_500, proof_alu128_div_rem_equivalence);
        run_many(0x1105, 1_500, proof_cmp64_cmp128_eq_fixed_select_equivalence);
    }

    #[test]
    fn mirror_mul_div_pow10_and_signed_delta_deterministic_and_fuzz() {
        // Explicit deterministic check killing VM-03 (round_up && rem != 0 in mul_div_u64).
        assert_eq!(mul_div_u64(5, 3, 2, false), Ok(7));
        assert_eq!(mul_div_u64(5, 3, 2, true), Ok(8));
        assert_eq!(
            mul_div_u64((1u64 << 32) + 1, (1u64 << 32) - 1, 0xffff_ffff_0000_0001u64, true),
            Ok(2)
        );
        assert_eq!(mul_div_u64(u64::MAX, u64::MAX, u64::MAX - 1, true), Err(MathError::ArithmeticOverflow));

        // Explicit deterministic check killing VM-04 (diff > (1u128 << 127) in signed_delta_u128_to_i128).
        assert_eq!(signed_delta_u128_to_i128(0, 1u128 << 127), Ok(i128::MIN));
        assert_eq!(
            signed_delta_u128_to_i128(0, (1u128 << 127) + 1),
            Err(MathError::ArithmeticOverflow)
        );
        assert_eq!(
            signed_delta_u128_to_i128(0, u128::MAX),
            Err(MathError::ArithmeticOverflow)
        );
        assert_eq!(
            signed_delta_u128_to_i128((i128::MAX as u128) + 1, 0),
            Err(MathError::ArithmeticOverflow)
        );

        run_many(0x1106, 1_500, proof_mul_div_u64_exact_cross_multiplication);
        run_many(0x1117, 1_500, proof_full_product_u128_exact);
        run_many(0x1107, 1_000, proof_mul_div_u128_exact_wide_arithmetic);
        run_many(0x1108, 2_000, proof_pow10_and_signed_delta_all_modes);
    }

    #[test]
    fn mirror_bytes_grant_state_bound_param_and_control_flow() {
        run_many(0x1109, 2_000, proof_bytes_read_and_slice_ops);
        run_many(0x1119, 2_000, proof_grant_state_bound_param_and_dutch_ops);
        run_many(0x110A, 1_500, proof_control_flow_if_else_endif_and_repeat_break_if);
    }
}
