//! `BVM2` runtime executor: typed untagged register banks, zero-copy streaming `InputReader`,
//! two-loop account validation, lazy right-sized `Scratch`, tiered stack trampolines
//! `invoke_bounded::<8/16/32/64>`, and 42-opcode structured execution (including Phase 2
//! `PolicyVault` / `Grant` / `OP_DUTCH_BOUNTY` extensions).

use core::mem::MaybeUninit;

use ballista_common::{
    instruction::RunFlags,
    kernel::{
        authorize_cpi_account_flags_ex, authorize_vault_cpi_signer,
        check_writable_vault_cpi_target_masked, compute_dutch_bounty, instruction_word_len,
    },
    template::*,
};
use pinocchio::{
    cpi::{invoke_signed_unchecked, CpiAccount, Seed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    sysvars::clock::Clock,
    AccountView, ProgramResult,
};
use solana_address::Address;

use super::{guard, introspect, math, trailer};
use crate::{
    error::{vm_error, BallistaError},
    utils::{
        hash::{pubkey_eq, sha256, sha256_pair},
        pda,
    },
};

#[cfg(all(test, not(target_os = "solana")))]
pub(crate) mod test_clock {
    use core::cell::Cell;
    use pinocchio::sysvars::clock::Clock;

    std::thread_local! {
        static SLOT: Cell<u64> = const { Cell::new(0) };
        static UNIX_TIMESTAMP: Cell<i64> = const { Cell::new(0) };
        static EPOCH: Cell<u64> = const { Cell::new(0) };
    }

    pub fn set(slot: u64, unix_timestamp: i64, epoch: u64) {
        SLOT.with(|c| c.set(slot));
        UNIX_TIMESTAMP.with(|c| c.set(unix_timestamp));
        EPOCH.with(|c| c.set(epoch));
    }

    pub fn get() -> Clock {
        Clock {
            slot: SLOT.with(Cell::get),
            epoch_start_timestamp: 0,
            epoch: EPOCH.with(Cell::get),
            leader_schedule_epoch: 0,
            unix_timestamp: UNIX_TIMESTAMP.with(Cell::get),
        }
    }
}

/// Reads the Solana `Clock` sysvar (or the thread-local clock fixture during host unit tests).
#[inline(always)]
pub(crate) fn read_clock() -> Result<Clock, ProgramError> {
    #[cfg(all(test, not(target_os = "solana")))]
    {
        Ok(test_clock::get())
    }
    #[cfg(not(all(test, not(target_os = "solana"))))]
    {
        use pinocchio::sysvars::Sysvar;
        Clock::get()
    }
}

/// Active `RunAsGrant` context passed to the executor.
///
/// Holds a 128-byte stack copy of `grant.state` while `grant_pda` is held under a shared borrow
/// during VM execution; dirty bytes are flushed back to `grant_pda` before Lighthouse
/// post-conditions run.
pub struct GrantExecContext<'data> {
    pub owner: [u8; 32],
    pub policy_template: [u8; 32],
    pub delegate: [u8; 32],
    pub caller: [u8; 32],
    pub vault_addr: [u8; 32],
    pub salt_le: [u8; 2],
    pub vault_bump: [u8; 1],
    pub max_runs: u32,
    pub runs_used_before: u32,
    pub expiry_ts: i64,
    pub ready_slot: u64,
    pub state_len: u8,
    pub state_dirty: bool,
    pub bound_params: &'data [u8],
    pub state_buf: [u8; MAX_GRANT_STATE_LEN],
}

/// Out-of-line metadata for `RunOrigin::Grant`, keeping `size_of::<RunOrigin>() == 16`
/// (identical to Commit 1 so non-grant `Run` pays zero extra stack/register pressure).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantOrigin<'data> {
    pub template: &'data Address,
    pub template_writable: bool,
    pub grant: &'data Address,
    pub vault: &'data Address,
}

/// Whether a run originated from a stored `TemplateAccount` (`Run` / `RunChecked`), ephemeral
/// inline bytecode (`RunInline`), or a capability grant (`RunAsGrant`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunOrigin<'data> {
    /// Stored template account at `address`. `writable` is `template.is_writable()` (the SVM
    /// tx-wide writable union): when `false`, no runtime account in the transaction can alias
    /// `address` with `is_writable == true`, so CPI writable-target checks against `address` can
    /// be skipped safely.
    Stored {
        address: &'data Address,
        writable: bool,
    },
    Inline,
    /// Capability grant execution (`RunAsGrant`): `grant` is always writable and protected from
    /// writable CPI aliases; `vault` is the active `PolicyVault` PDA for `ACCOUNT_VAULT_SIGNER`.
    Grant(&'data GrantOrigin<'data>),
}

const _: () = {
    assert!(core::mem::size_of::<RunOrigin<'_>>() == 16);
};

impl<'data> RunOrigin<'data> {
    #[inline(always)]
    const fn template_guard_bytes(&self) -> Option<&'data [u8; 32]> {
        match self {
            Self::Stored {
                address,
                writable: true,
            } => Some(address.as_array()),
            Self::Grant(g) if g.template_writable => Some(g.template.as_array()),
            _ => None,
        }
    }

    #[inline(always)]
    const fn grant_guard_bytes(&self) -> Option<&'data [u8; 32]> {
        match self {
            Self::Grant(g) => Some(g.grant.as_array()),
            _ => None,
        }
    }

    #[inline(always)]
    const fn has_writable_guard(&self) -> bool {
        matches!(
            self,
            Self::Stored { writable: true, .. } | Self::Grant(_)
        )
    }

    #[inline(always)]
    const fn active_vault_bytes(&self) -> Option<&'data [u8; 32]> {
        match self {
            Self::Grant(g) => Some(g.vault.as_array()),
            _ => None,
        }
    }
}

/// A failure raised while running a template, before it is mapped to a `ProgramError`.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError {
    /// A VM failure whose context (word PC) is attached by the dispatch loop.
    Vm(BallistaError),
    /// A VM failure that already knows its context (account index, input index, post-condition
    /// index, total CPI accounts, or `0xFFFF`).
    VmAt(BallistaError, u16),
    /// A runtime or invoked-program failure passed through unchanged.
    Program(ProgramError),
}

impl From<BallistaError> for RunError {
    fn from(kind: BallistaError) -> Self {
        Self::Vm(kind)
    }
}

impl From<ProgramError> for RunError {
    fn from(error: ProgramError) -> Self {
        Self::Program(error)
    }
}

pub type RunResult<T> = Result<T, RunError>;

impl RunError {
    #[cold]
    #[inline(never)]
    pub(crate) fn at(self, pc: usize, w0: u32) -> ProgramError {
        let (op, f1, f2, f3) = unpack_b4(w0);
        match self {
            Self::Program(error) => error,
            Self::Vm(kind) => {
                log_failure(pc as u64, op as u64, f1 as u64, f2 as u64, f3 as u64);
                vm_error(kind, clamp(pc))
            }
            Self::VmAt(kind, context) => {
                log_failure(
                    pc as u64,
                    op as u64,
                    kind.code() as u64,
                    context as u64,
                    0,
                );
                vm_error(kind, context)
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn before_execution(self) -> ProgramError {
        match self {
            Self::Program(error) => error,
            Self::Vm(kind) => {
                log_failure(u64::MAX, kind.code() as u64, 0, 0, 0);
                vm_error(kind, 0)
            }
            Self::VmAt(kind, context) => {
                log_failure(u64::MAX, kind.code() as u64, context as u64, 0, 0);
                vm_error(kind, context)
            }
        }
    }
}

#[cold]
#[inline(never)]
fn dispatch_err(err: RunError, code: &[[u8; 4]], pc: usize) -> ProgramError {
    let w0 = code.get(pc).copied().map(u32::from_le_bytes).unwrap_or(0);
    err.at(pc, w0)
}

#[inline(always)]
pub(crate) fn clamp(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

#[inline(always)]
fn log_failure(a: u64, b: u64, c: u64, d: u64, e: u64) {
    #[cfg(target_os = "solana")]
    // SAFETY: `sol_log_64_` takes five scalar registers and has no pointer preconditions.
    unsafe {
        pinocchio::syscalls::sol_log_64_(a, b, c, d, e);
    }
    #[cfg(not(target_os = "solana"))]
    let _ = (a, b, c, d, e);
}

/// Zero-`unsafe` byte-slice register representation: either borrowed directly from instruction
/// data / blob / read-only account / sysvar, or referencing an immutable captured return buffer
/// owned by [`Scratch::return_bufs`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BytesSlice<'data> {
    Borrowed(&'data [u8]),
    Captured { buf_idx: u16, start: u16, len: u16 },
}

impl Default for BytesSlice<'_> {
    #[inline(always)]
    fn default() -> Self {
        Self::Borrowed(&[])
    }
}

impl<'data> BytesSlice<'data> {
    #[inline(always)]
    pub fn len(&self) -> usize {
        match *self {
            Self::Borrowed(s) => s.len(),
            Self::Captured { len, .. } => len as usize,
        }
    }

    #[inline(always)]
    pub fn as_slice<'a>(&self, return_bufs: &'a [Box<[u8]>]) -> RunResult<&'a [u8]>
    where
        'data: 'a,
    {
        match *self {
            Self::Borrowed(s) => Ok(s),
            Self::Captured {
                buf_idx,
                start,
                len,
            } => {
                let buf = return_bufs
                    .get(buf_idx as usize)
                    .ok_or(BallistaError::InvalidRegister)?;
                let s = start as usize;
                let e = s
                    .checked_add(len as usize)
                    .ok_or(BallistaError::BytesOutOfRange)?;
                buf.get(s..e)
                    .ok_or_else(|| BallistaError::BytesOutOfRange.into())
            }
        }
    }

    #[inline(always)]
    pub fn subslice(&self, offset: usize, len: usize) -> RunResult<Self> {
        match *self {
            Self::Borrowed(s) => {
                let end = offset
                    .checked_add(len)
                    .ok_or(BallistaError::BytesOutOfRange)?;
                let sub = s.get(offset..end).ok_or(BallistaError::BytesOutOfRange)?;
                Ok(Self::Borrowed(sub))
            }
            Self::Captured {
                buf_idx,
                start,
                len: cur_len,
            } => {
                let end = offset
                    .checked_add(len)
                    .ok_or(BallistaError::BytesOutOfRange)?;
                if end > cur_len as usize {
                    return Err(BallistaError::BytesOutOfRange.into());
                }
                Ok(Self::Captured {
                    buf_idx,
                    start: start + offset as u16,
                    len: len as u16,
                })
            }
        }
    }
}

/// Borrowed view over the four typed untagged register banks (`w64`, `w128`, `pks`, `slices`).
pub struct Regs<'run, 'data> {
    pub w64: &'run mut [u64],
    pub w128: &'run mut [u128],
    pub pks: &'run mut [[u8; 32]],
    pub slices: &'run mut [BytesSlice<'data>],
}

impl<'run, 'data> Regs<'run, 'data> {
    #[inline(always)]
    pub fn new(
        w64: &'run mut [u64],
        w128: &'run mut [u128],
        pks: &'run mut [[u8; 32]],
        slices: &'run mut [BytesSlice<'data>],
    ) -> Self {
        Self {
            w64,
            w128,
            pks,
            slices,
        }
    }

    #[inline(always)]
    pub fn get_w64(&self, reg: u8) -> RunResult<u64> {
        self.w64
            .get(reg as usize)
            .copied()
            .ok_or_else(|| BallistaError::InvalidRegister.into())
    }

    #[inline(always)]
    pub fn set_w64(&mut self, reg: u8, value: u64) -> RunResult<()> {
        let slot = self
            .w64
            .get_mut(reg as usize)
            .ok_or(BallistaError::InvalidRegister)?;
        *slot = value;
        Ok(())
    }

    #[inline(always)]
    pub fn get_w128(&self, reg: u8) -> RunResult<u128> {
        self.w128
            .get(reg as usize)
            .copied()
            .ok_or_else(|| BallistaError::InvalidRegister.into())
    }

    #[inline(always)]
    pub fn set_w128(&mut self, reg: u8, value: u128) -> RunResult<()> {
        let slot = self
            .w128
            .get_mut(reg as usize)
            .ok_or(BallistaError::InvalidRegister)?;
        *slot = value;
        Ok(())
    }

    #[inline(always)]
    pub fn get_pk(&self, reg: u8) -> RunResult<[u8; 32]> {
        self.pks
            .get(reg as usize)
            .copied()
            .ok_or_else(|| BallistaError::InvalidRegister.into())
    }

    #[inline(always)]
    pub fn set_pk(&mut self, reg: u8, value: [u8; 32]) -> RunResult<()> {
        let slot = self
            .pks
            .get_mut(reg as usize)
            .ok_or(BallistaError::InvalidRegister)?;
        *slot = value;
        Ok(())
    }

    #[inline(always)]
    pub fn get_bytes(&self, reg: u8) -> RunResult<BytesSlice<'data>> {
        self.slices
            .get(reg as usize)
            .copied()
            .ok_or_else(|| BallistaError::InvalidRegister.into())
    }

    #[inline(always)]
    pub fn set_bytes(&mut self, reg: u8, value: BytesSlice<'data>) -> RunResult<()> {
        let slot = self
            .slices
            .get_mut(reg as usize)
            .ok_or(BallistaError::InvalidRegister)?;
        *slot = value;
        Ok(())
    }
}

/// Zero-copy validated view over `run_inputs` (fixed + batch row inputs).
///
/// Stores only `u16` byte offsets into the borrowed instruction slice: zero heap allocation for
/// fixed inputs and fixed-width row inputs, and at most `256 × 2B = 512B` when a batch row
/// includes a variable-length `INPUT_BYTES` descriptor.
pub struct RunInputs<'data> {
    data: &'data [u8],
    fixed_offsets: [u16; MAX_INPUTS],
    row_layout: RowInputOffsets,
}

enum RowInputOffsets {
    None,
    Uniform {
        base: u16,
        stride_bytes: u16,
        field_offsets: [u16; MAX_ROW_INPUTS],
    },
    Variable(Vec<u16>),
}

/// Framing error context sentinel for `InvalidRunInputs`.
pub const INPUT_FRAMING_CONTEXT: u16 = 0xFFFF;

impl<'data> RunInputs<'data> {
    const EMPTY: Self = Self {
        data: &[],
        fixed_offsets: [0; MAX_INPUTS],
        row_layout: RowInputOffsets::None,
    };

    /// Streams and validates fixed + row inputs from `data` (already stripped of `group_lengths`),
    /// returning `(RunInputs, trailing_bytes)` where `trailing_bytes` is the exact slice starting
    /// at the optional post-condition trailer.
    #[inline(always)]
    pub fn parse(
        program: &ProgramView<'_>,
        data: &'data [u8],
        iterations: usize,
        group_prefix_len: usize,
        run_flags: RunFlags,
    ) -> RunResult<(Self, &'data [u8])> {
        let fixed_count = program.header.fixed_input_count();
        let row_count = program.header.row_input_count();
        if fixed_count == 0 && row_count == 0 {
            if !run_flags.has_trailer() && !data.is_empty() {
                return Err(RunError::VmAt(
                    BallistaError::InvalidRunInputs,
                    INPUT_FRAMING_CONTEXT,
                ));
            }
            return Ok((Self::EMPTY, data));
        }
        Self::parse_nonempty(
            program,
            data,
            iterations,
            group_prefix_len,
            run_flags,
            fixed_count,
            row_count,
        )
    }

    #[inline(never)]
    fn parse_nonempty(
        program: &ProgramView<'_>,
        data: &'data [u8],
        iterations: usize,
        group_prefix_len: usize,
        run_flags: RunFlags,
        fixed_count: usize,
        row_count: usize,
    ) -> RunResult<(Self, &'data [u8])> {
        if fixed_count + row_count > program.inputs.len()
            || fixed_count > MAX_INPUTS
            || row_count > MAX_ROW_INPUTS
        {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }
        let fixed_descs = &program.inputs[..fixed_count];
        let row_descs = &program.inputs[fixed_count..fixed_count + row_count];

        let mut cursor = 0usize;
        let mut fixed_offsets = [0u16; MAX_INPUTS];
        for (i, desc) in fixed_descs.iter().enumerate() {
            fixed_offsets[i] = cursor as u16;
            cursor = scan_one_input(data, cursor, desc)
                .ok_or(RunError::VmAt(BallistaError::InvalidRunInputs, i as u16))?;
        }

        let row_layout = if row_count == 0 || iterations == 0 {
            RowInputOffsets::None
        } else {
            let has_var_row = row_descs.iter().any(|d| d.input_type == INPUT_BYTES);
            if !has_var_row {
                let base = cursor as u16;
                let mut field_offsets = [0u16; MAX_ROW_INPUTS];
                let mut stride_bytes = 0usize;
                for (j, desc) in row_descs.iter().enumerate() {
                    field_offsets[j] = stride_bytes as u16;
                    stride_bytes += input_fixed_wire_width(desc.input_type)
                        .ok_or(BallistaError::InvalidTemplateProgram)?;
                }
                for row in 0..iterations {
                    for (j, desc) in row_descs.iter().enumerate() {
                        let err_ctx = clamp(fixed_count + row * row_count + j);
                        cursor = scan_one_input(data, cursor, desc)
                            .ok_or(RunError::VmAt(BallistaError::InvalidRunInputs, err_ctx))?;
                    }
                }
                RowInputOffsets::Uniform {
                    base,
                    stride_bytes: stride_bytes as u16,
                    field_offsets,
                }
            } else {
                let total_row_vals = iterations.wrapping_mul(row_count);
                let mut offsets = Vec::with_capacity(total_row_vals.min(MAX_INPUT_VALUES));
                for row in 0..iterations {
                    for (j, desc) in row_descs.iter().enumerate() {
                        let err_ctx = clamp(fixed_count + row * row_count + j);
                        offsets.push(cursor as u16);
                        cursor = scan_one_input(data, cursor, desc)
                            .ok_or(RunError::VmAt(BallistaError::InvalidRunInputs, err_ctx))?;
                    }
                }
                RowInputOffsets::Variable(offsets)
            }
        };

        let total_input_bytes = group_prefix_len.wrapping_add(cursor);
        if total_input_bytes > MAX_INPUT_BYTES {
            return Err(RunError::VmAt(
                BallistaError::InvalidRunInputs,
                INPUT_FRAMING_CONTEXT,
            ));
        }

        let (consumed, trailing) = data.split_at(cursor);
        if !run_flags.has_trailer() && !trailing.is_empty() {
            return Err(RunError::VmAt(
                BallistaError::InvalidRunInputs,
                INPUT_FRAMING_CONTEXT,
            ));
        }

        Ok((
            Self {
                data: consumed,
                fixed_offsets,
                row_layout,
            },
            trailing,
        ))
    }

    /// Loads fixed or row input `input_ref` directly into `regs` at `dst`.
    #[inline(always)]
    fn load_into(
        &self,
        program: &ProgramView<'_>,
        input_ref: u8,
        dst: u8,
        row_iter: Option<usize>,
        regs: &mut Regs<'_, 'data>,
    ) -> RunResult<()> {
        let (desc, offset) = if (input_ref & ITERATION_INPUT_BIT) == 0 {
            let idx = input_ref as usize;
            if idx >= program.header.fixed_input_count() {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let desc = program
                .inputs
                .get(idx)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            (desc, self.fixed_offsets[idx] as usize)
        } else {
            let iter = row_iter.ok_or(BallistaError::InvalidTemplateProgram)?;
            let j = (input_ref & !ITERATION_INPUT_BIT) as usize;
            let row_count = program.header.row_input_count();
            if j >= row_count {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let desc = program
                .inputs
                .get(program.header.fixed_input_count() + j)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            let offset = match &self.row_layout {
                RowInputOffsets::Uniform {
                    base,
                    stride_bytes,
                    field_offsets,
                } => {
                    (*base as usize)
                        .wrapping_add(iter.wrapping_mul(*stride_bytes as usize))
                        .wrapping_add(field_offsets[j] as usize)
                }
                RowInputOffsets::Variable(offsets) => {
                    *offsets
                        .get(iter.wrapping_mul(row_count).wrapping_add(j))
                        .ok_or(BallistaError::InvalidTemplateProgram)? as usize
                }
                RowInputOffsets::None => return Err(BallistaError::InvalidTemplateProgram.into()),
            };
            (desc, offset)
        };

        let bytes = self.data;
        match desc.input_type {
            INPUT_BOOL => {
                let &b = bytes.get(offset).ok_or(BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, u64::from(b != 0))
            }
            INPUT_U8 => {
                let &b = bytes.get(offset).ok_or(BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, b as u64)
            }
            INPUT_U16 => {
                let arr = read_arr::<2>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, u16::from_le_bytes(*arr) as u64)
            }
            INPUT_U32 => {
                let arr = read_arr::<4>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, u32::from_le_bytes(*arr) as u64)
            }
            INPUT_I32 => {
                let arr = read_arr::<4>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, (i32::from_le_bytes(*arr) as i64) as u64)
            }
            INPUT_U64 => {
                let arr = read_arr::<8>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, u64::from_le_bytes(*arr))
            }
            INPUT_I64 => {
                let arr = read_arr::<8>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w64(dst, i64::from_le_bytes(*arr) as u64)
            }
            INPUT_U128 => {
                let arr = read_arr::<16>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_w128(dst, u128::from_le_bytes(*arr))
            }
            INPUT_PUBKEY => {
                let arr = read_arr::<32>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                regs.set_pk(dst, *arr)
            }
            INPUT_BYTES => {
                let len_arr = read_arr::<2>(bytes, offset, BallistaError::InvalidTemplateProgram)?;
                let len = u16::from_le_bytes(*len_arr) as usize;
                let start = offset + 2;
                let slice = bytes
                    .get(start..start + len)
                    .ok_or(BallistaError::InvalidTemplateProgram)?;
                regs.set_bytes(dst, BytesSlice::Borrowed(slice))
            }
            _ => Err(BallistaError::InvalidTemplateProgram.into()),
        }
    }
}

#[inline(always)]
fn scan_one_input(data: &[u8], cursor: usize, desc: &InputDescriptor) -> Option<usize> {
    match desc.input_type {
        INPUT_BOOL => {
            let &b = data.get(cursor)?;
            if b > 1 {
                return None;
            }
            Some(cursor + 1)
        }
        INPUT_BYTES => {
            let len_bytes: &[u8; 2] = data.get(cursor..cursor.checked_add(2)?)?.try_into().ok()?;
            let len = u16::from_le_bytes(*len_bytes) as usize;
            if len > desc.max_len() {
                return None;
            }
            let end = cursor.checked_add(2)?.checked_add(len)?;
            if end > data.len() {
                return None;
            }
            Some(end)
        }
        other => {
            let width = input_fixed_wire_width(other)?;
            let end = cursor.checked_add(width)?;
            if end > data.len() {
                return None;
            }
            Some(end)
        }
    }
}

/// Runtime account layout computed by [`validate_runtime_accounts`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunLayout {
    pub iterations: usize,
    pub declared: usize,
    pub groups: [(u8, u8); MAX_ACCOUNT_GROUPS],
    /// Bit `i` (`0..64`) is set iff runtime account `i` was declared with `ACCOUNT_STRICT_READONLY`.
    pub strict_ro_mask: u64,
}

impl RunLayout {
    const EMPTY: Self = Self {
        iterations: 0,
        declared: 0,
        groups: [(0, 0); MAX_ACCOUNT_GROUPS],
        strict_ro_mask: 0,
    };
}

/// Splits the account-group length prefix off `run_data`.
#[inline(always)]
pub fn split_group_prefix<'data>(
    program: &ProgramView<'_>,
    data: &'data [u8],
) -> RunResult<(&'data [u8], &'data [u8])> {
    let group_count = program.header.account_group_count();
    if group_count == 0 {
        return Ok((&[], data));
    }
    data.split_at_checked(group_count).ok_or(RunError::VmAt(
        BallistaError::InvalidRunInputs,
        INPUT_FRAMING_CONTEXT,
    ))
}

/// Two-loop runtime account validation for non-grant runs (`Run`, `RunChecked`, `RunInline`):
/// fixed 3-arg signature fits SBF registers without stack spills.
#[inline(never)]
pub fn validate_runtime_accounts(
    program: &ProgramView<'_>,
    accounts: &[AccountView],
    group_lengths: &[u8],
) -> RunResult<RunLayout> {
    validate_runtime_accounts_inner(program, accounts, group_lengths, None)
}

/// Two-loop runtime account validation for `RunAsGrant` with an active `PolicyVault` PDA.
#[inline(never)]
pub fn validate_runtime_accounts_grant(
    program: &ProgramView<'_>,
    accounts: &[AccountView],
    group_lengths: &[u8],
    active_vault: &[u8; 32],
) -> RunResult<RunLayout> {
    validate_runtime_accounts_inner(program, accounts, group_lengths, Some(active_vault))
}

#[inline(always)]
fn validate_runtime_accounts_inner(
    program: &ProgramView<'_>,
    accounts: &[AccountView],
    group_lengths: &[u8],
    active_vault: Option<&[u8; 32]>,
) -> RunResult<RunLayout> {
    let fixed = program.header.fixed_account_count();
    let stride = program.header.batch_stride();
    if accounts.is_empty() && fixed == 0 && stride == 0 && group_lengths.is_empty() {
        return Ok(RunLayout::EMPTY);
    }

    let range_error =
        |context: usize| RunError::VmAt(BallistaError::InvalidAccountRange, clamp(context));
    if accounts.len() > MAX_RUNTIME_ACCOUNTS {
        return Err(range_error(accounts.len()));
    }
    if group_lengths.len() != program.header.account_group_count() {
        return Err(RunError::VmAt(
            BallistaError::InvalidRunInputs,
            INPUT_FRAMING_CONTEXT,
        ));
    }
    let group_total: usize = if group_lengths.is_empty() {
        0
    } else {
        group_lengths.iter().map(|&len| len as usize).sum()
    };
    if program.accounts.len() < fixed + stride {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }

    let rows = accounts
        .len()
        .checked_sub(fixed)
        .and_then(|rest| rest.checked_sub(group_total))
        .ok_or_else(|| range_error(accounts.len()))?;
    let iterations = if stride == 0 {
        if rows != 0 {
            return Err(range_error(accounts.len()));
        }
        0
    } else {
        if !rows.is_multiple_of(stride) {
            return Err(range_error(accounts.len()));
        }
        let iterations = rows / stride;
        if iterations > program.header.batch_max_iterations()
            || iterations < program.header.batch_min_iterations()
        {
            return Err(range_error(iterations));
        }
        iterations
    };

    let declared = fixed + rows;
    let mut groups = [(0u8, 0u8); MAX_ACCOUNT_GROUPS];
    if !group_lengths.is_empty() {
        let mut start = declared;
        for (slot, &len) in groups.iter_mut().zip(group_lengths) {
            *slot = (clamp(start) as u8, len);
            start += len as usize;
        }
    }

    let mut strict_ro_mask: u64 = 0;

    // Loop 1: fixed accounts (`0..fixed`).
    // Under SVM's transaction lock table, every account sharing a pubkey shares a single
    // tx-wide `is_writable` bit. Therefore a `STRICT_READONLY` slot with `!account.is_writable()`
    // can never alias any writable CPI meta, so `strict_ro_mask` only needs to track slots that
    // are BOTH `ACCOUNT_STRICT_READONLY` and `account.is_writable()`.
    for (idx, (account, constraint)) in accounts[..fixed]
        .iter()
        .zip(&program.accounts[..fixed])
        .enumerate()
    {
        validate_account(program, account, constraint, idx, active_vault)?;
        if (constraint.flags & ACCOUNT_STRICT_READONLY) != 0 && account.is_writable() {
            strict_ro_mask |= 1u64 << idx;
        }
    }

    // Loop 2: batch row accounts (`fixed..declared`), chunked by `stride` (no `% stride`).
    if stride > 0 && iterations > 0 {
        let row_constraints = &program.accounts[fixed..fixed + stride];
        let mut runtime_idx = fixed;
        for chunk in accounts[fixed..declared].chunks_exact(stride) {
            for (account, constraint) in chunk.iter().zip(row_constraints) {
                validate_account(program, account, constraint, runtime_idx, None)?;
                if (constraint.flags & ACCOUNT_STRICT_READONLY) != 0 && account.is_writable() {
                    strict_ro_mask |= 1u64 << runtime_idx;
                }
                runtime_idx += 1;
            }
        }
    }

    Ok(RunLayout {
        iterations,
        declared,
        groups,
        strict_ro_mask,
    })
}

/// Validates a single account against its `AccountConstraint` v2 without borrowing account data
/// unless a discriminator pin (`disc_len > 0`) is declared.
///
/// Exact semantic equivalent of `ballista_common::kernel::check_account_constraint_ex`, except
/// missing `ACCOUNT_VAULT_SIGNER` vault context returns `BallistaError::GrantRequired`, missing
/// `ACCOUNT_SIGNER` returns `ProgramError::MissingRequiredSignature`, and any other mismatch
/// returns `AccountConstraintFailed(runtime_idx)`. Never rejects `is_writable()` on
/// `ACCOUNT_STRICT_READONLY` slots (enforced on CPI writable metas in [`invoke_cpi_build`]).
#[inline(always)]
pub fn validate_account(
    program: &ProgramView<'_>,
    account: &AccountView,
    constraint: &AccountConstraint,
    runtime_idx: usize,
    active_vault: Option<&[u8; 32]>,
) -> RunResult<()> {
    let flags = constraint.flags;
    if flags != 0 {
        if (flags & ACCOUNT_VAULT_SIGNER) != 0 {
            let Some(vault) = active_vault else {
                return Err(BallistaError::GrantRequired.into());
            };
            if !pubkey_eq(account.address().as_array(), vault) {
                return Err(RunError::VmAt(
                    BallistaError::AccountConstraintFailed,
                    clamp(runtime_idx),
                ));
            }
        }
        if (flags & ACCOUNT_SIGNER) != 0 && !account.is_signer() {
            return Err(ProgramError::MissingRequiredSignature.into());
        }
        if ((flags & ACCOUNT_WRITABLE) != 0 && !account.is_writable())
            || ((flags & ACCOUNT_EXECUTABLE) != 0 && !account.executable())
        {
            return Err(RunError::VmAt(
                BallistaError::AccountConstraintFailed,
                clamp(runtime_idx),
            ));
        }
    }
    if constraint.address_index != NO_INDEX {
        let Some(expected) = program.pubkeys.get(constraint.address_index as usize) else {
            return Err(RunError::VmAt(
                BallistaError::AccountConstraintFailed,
                clamp(runtime_idx),
            ));
        };
        if !pubkey_eq(account.address().as_array(), &expected.bytes) {
            return Err(RunError::VmAt(
                BallistaError::AccountConstraintFailed,
                clamp(runtime_idx),
            ));
        }
    }
    if constraint.owner_a_index != NO_INDEX {
        let Some(owner_a) = program.pubkeys.get(constraint.owner_a_index as usize) else {
            return Err(RunError::VmAt(
                BallistaError::AccountConstraintFailed,
                clamp(runtime_idx),
            ));
        };
        let acct_owner = account.owner().as_array();
        if !pubkey_eq(acct_owner, &owner_a.bytes) {
            let matches_b = constraint.owner_b_index != NO_INDEX
                && program
                    .pubkeys
                    .get(constraint.owner_b_index as usize)
                    .is_some_and(|owner_b| pubkey_eq(acct_owner, &owner_b.bytes));
            if !matches_b {
                return Err(RunError::VmAt(
                    BallistaError::AccountConstraintFailed,
                    clamp(runtime_idx),
                ));
            }
        }
    }
    let min_len = constraint.min_data_len();
    if min_len != 0 && account.data_len() < min_len {
        return Err(RunError::VmAt(
            BallistaError::AccountConstraintFailed,
            clamp(runtime_idx),
        ));
    }
    if constraint.disc_len != 0 {
        check_account_discriminator(program, account, constraint, runtime_idx)?;
    }
    Ok(())
}

/// Out-of-line discriminator check: only borrows account data when `constraint.disc_len > 0`.
#[inline(never)]
fn check_account_discriminator(
    program: &ProgramView<'_>,
    account: &AccountView,
    constraint: &AccountConstraint,
    runtime_idx: usize,
) -> RunResult<()> {
    let disc_len = constraint.disc_len();
    let data_off = constraint.disc_offset();
    let blob_off = constraint.disc_blob_offset();
    let data = account.try_borrow()?;
    let matches = data_off
        .checked_add(disc_len)
        .and_then(|data_end| data.get(data_off..data_end))
        .zip(
            blob_off
                .checked_add(disc_len)
                .and_then(|blob_end| program.blob.get(blob_off..blob_end)),
        )
        .is_some_and(|(actual, expected)| actual == expected);
    if !matches {
        return Err(RunError::VmAt(
            BallistaError::AccountConstraintFailed,
            clamp(runtime_idx),
        ));
    }
    Ok(())
}

/// Per-run scratch state: lazy right-sized CPI buffers, lazy output/return buffers, invoke trace,
/// `strict_ro_mask`, and single-CPI loop cache. Zero loop snapshot, zero `Box::leak`.
pub struct Scratch<'data> {
    metas: Vec<InstructionAccount<'data>>,
    views: Vec<&'data AccountView>,
    data: Vec<u8>,
    /// Lazy output buffer for `OP_EMIT`, `OP_SET_RETURN_DATA`, and `OP_SHA256`.
    output: Vec<u8>,
    /// Lazy captured return-data buffers for `OP_CAPTURE_RETURN_DATA`.
    return_bufs: Vec<Box<[u8]>>,
    last_invoked: Option<&'data Address>,
    expanded: u8,
    executed: u64,
    groups: [(u8, u8); MAX_ACCOUNT_GROUPS],
    strict_ro_mask: u64,
    cache_cpi: Option<usize>,
    cache_cpi_vault: bool,
    check_writable: bool,
    built: bool,
    data_invariant: bool,
    built_call: Option<BuiltCall<'data>>,
}

#[derive(Clone, Copy)]
struct BuiltCall<'data> {
    records: &'data [CpiAccountRecord],
    segments: &'data [DataSegment],
    max_data_len: usize,
    program_account: u8,
    program: Option<&'data AccountView>,
}

impl<'data> Scratch<'data> {
    pub fn new(program: &ProgramView<'data>, layout: &RunLayout, has_writable_guard: bool) -> Self {
        let (metas, views, data) = if program.cpis.is_empty() {
            (Vec::new(), Vec::new(), Vec::new())
        } else {
            let mut max_accts = 0usize;
            let mut max_data = 0usize;
            for cpi in program.cpis {
                let c = if cpi.account_group().is_some() {
                    MAX_CPI_ACCOUNTS
                } else {
                    cpi.account_len as usize
                };
                if c > max_accts {
                    max_accts = c;
                }
                let d = cpi.max_data_len();
                if d > max_data {
                    max_data = d;
                }
            }
            let max_accts = max_accts.min(MAX_CPI_ACCOUNTS);
            let max_data = max_data.min(MAX_CPI_DATA_LEN);
            (
                Vec::with_capacity(max_accts),
                Vec::with_capacity(max_accts),
                Vec::with_capacity(max_data),
            )
        };
        Self {
            metas,
            views,
            data,
            output: Vec::new(),
            return_bufs: Vec::new(),
            last_invoked: None,
            expanded: 0,
            executed: 0,
            groups: layout.groups,
            strict_ro_mask: layout.strict_ro_mask,
            cache_cpi: None,
            cache_cpi_vault: false,
            check_writable: has_writable_guard || layout.strict_ro_mask != 0,
            built: false,
            data_invariant: false,
            built_call: None,
        }
    }
}

/// Top-level entry point called by `Run`, `RunChecked`, and `RunInline`.
pub fn run<'data>(
    program: &ProgramView<'data>,
    run_flags: RunFlags,
    run_data: &'data [u8],
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
) -> ProgramResult {
    let (group_lengths, after_groups) =
        split_group_prefix(program, run_data).map_err(RunError::before_execution)?;
    let layout = validate_runtime_accounts(program, runtime_accounts, group_lengths)
        .map_err(RunError::before_execution)?;
    crate::profile::mark(crate::profile::TAG_ACCOUNTS_VALIDATED);
    let (inputs, trailer_bytes) = RunInputs::parse(
        program,
        after_groups,
        layout.iterations,
        group_lengths.len(),
        run_flags,
    )
    .map_err(RunError::before_execution)?;
    crate::profile::mark(crate::profile::TAG_INPUTS_PARSED);

    if run_flags.has_trailer() {
        run_with_trailer(
            program,
            &inputs,
            &layout,
            runtime_accounts,
            origin,
            trailer_bytes,
        )
    } else {
        execute_and_emit(program, &inputs, &layout, runtime_accounts, origin)
    }
}

/// Top-level execution helper for `RunAsGrant`: holds a shared borrow of `grant_pda` throughout
/// VM execution, flushes dirty `grant.state` back to `grant_pda` BEFORE verifying Lighthouse
/// post-conditions, and returns `(iterations, expanded, executed)` so the caller can auto-close
/// `grant_pda` and emit `BEV2` afterwards.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn run_grant<'data>(
    program: &ProgramView<'data>,
    run_flags: RunFlags,
    run_data: &'data [u8],
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
    grant_pda: &mut AccountView,
    grant_ctx: &mut GrantExecContext<'data>,
) -> Result<(usize, u8, u64), ProgramError> {
    let (group_lengths, after_groups) =
        split_group_prefix(program, run_data).map_err(RunError::before_execution)?;
    let layout = validate_runtime_accounts_grant(
        program,
        runtime_accounts,
        group_lengths,
        &grant_ctx.vault_addr,
    )
    .map_err(RunError::before_execution)?;
    crate::profile::mark(crate::profile::TAG_ACCOUNTS_VALIDATED);
    let (inputs, trailer_bytes) = RunInputs::parse(
        program,
        after_groups,
        layout.iterations,
        group_lengths.len(),
        run_flags,
    )
    .map_err(RunError::before_execution)?;
    crate::profile::mark(crate::profile::TAG_INPUTS_PARSED);

    let (expanded, executed) = if run_flags.has_trailer() {
        run_grant_with_trailer(
            program,
            &inputs,
            &layout,
            runtime_accounts,
            origin,
            grant_pda,
            grant_ctx,
            trailer_bytes,
        )?
    } else {
        let pair = {
            let _grant_borrow = grant_pda.try_borrow()?;
            execute_program_grant(
                program,
                &inputs,
                &layout,
                runtime_accounts,
                origin,
                grant_ctx,
            )?
        };
        flush_grant_state_if_dirty(grant_pda, grant_ctx)?;
        pair
    };
    Ok((layout.iterations, expanded, executed))
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn run_grant_with_trailer<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
    grant_pda: &mut AccountView,
    grant_ctx: &mut GrantExecContext<'data>,
    trailer_bytes: &'data [u8],
) -> Result<(u8, u64), ProgramError> {
    let (parsed_trailer, snapshots) = trailer::parse_and_snapshot(trailer_bytes, runtime_accounts)
        .map_err(RunError::before_execution)?;
    let pair = {
        let _grant_borrow = grant_pda.try_borrow()?;
        execute_program_grant(
            program,
            inputs,
            layout,
            runtime_accounts,
            origin,
            grant_ctx,
        )?
    };
    // Flush dirty `grant.state` BEFORE Lighthouse post-conditions verify account state.
    flush_grant_state_if_dirty(grant_pda, grant_ctx)?;
    trailer::verify_post_conditions(&parsed_trailer, &snapshots, runtime_accounts)
        .map_err(RunError::before_execution)?;
    Ok(pair)
}

#[inline(never)]
fn flush_grant_state_if_dirty(
    grant_pda: &mut AccountView,
    grant_ctx: &GrantExecContext<'_>,
) -> ProgramResult {
    if !grant_ctx.state_dirty {
        return Ok(());
    }
    let state_len = grant_ctx.state_len as usize;
    let mut data = grant_pda.try_borrow_mut()?;
    let end = GRANT_ACCOUNT_HEADER_LEN + state_len;
    let dst = data
        .get_mut(GRANT_ACCOUNT_HEADER_LEN..end)
        .ok_or(BallistaError::InvalidGrantAccount)?;
    dst.copy_from_slice(&grant_ctx.state_buf[..state_len]);
    Ok(())
}

/// Out-of-line wrapper entered ONLY when `RUN_FLAG_HAS_TRAILER != 0`, isolating the 512B
/// `Snapshots` stack frame so non-trailer runs pay 0B stack and 0 CU.
#[inline(never)]
fn run_with_trailer<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
    trailer_bytes: &'data [u8],
) -> ProgramResult {
    let (parsed_trailer, snapshots) = trailer::parse_and_snapshot(trailer_bytes, runtime_accounts)
        .map_err(RunError::before_execution)?;
    let (expanded, executed) =
        execute_program(program, inputs, layout, runtime_accounts, origin)?;
    trailer::verify_post_conditions(&parsed_trailer, &snapshots, runtime_accounts)
        .map_err(RunError::before_execution)?;
    if (program.header.flags() & PROGRAM_FLAG_EMIT_EVENT) != 0 {
        emit_run_event(&encode_event(layout.iterations, expanded, executed, origin));
    }
    Ok(())
}

fn execute_and_emit<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
) -> ProgramResult {
    let (expanded, executed) =
        execute_program(program, inputs, layout, runtime_accounts, origin)?;
    if (program.header.flags() & PROGRAM_FLAG_EMIT_EVENT) != 0 {
        emit_run_event(&encode_event(layout.iterations, expanded, executed, origin));
    }
    Ok(())
}

fn execute_program<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
) -> Result<(u8, u64), ProgramError> {
    let h = program.header;
    let nw64 = h.regs_w64();
    if nw64 <= 16 && h.regs_w128() == 0 && h.regs_pk() == 0 && h.regs_bytes() == 0 {
        let mut w64 = [0u64; 16];
        crate::profile::mark(crate::profile::TAG_REGISTERS_ALLOCATED);
        let mut scratch = Scratch::new(program, layout, origin.has_writable_guard());
        crate::profile::mark(crate::profile::TAG_STATE_ALLOCATED);
        let mut machine = Machine {
            program,
            inputs,
            accounts: runtime_accounts,
            regs: Regs::new(&mut w64[..nw64], &mut [], &mut [], &mut []),
            scratch: &mut scratch,
            iterations: layout.iterations,
            origin,
            grant: None,
            loop_remaining: 0,
            loop_start: 0,
            loop_pass: 0,
            row_base: NO_ROWS,
            row_stride: 0,
        };
        dispatch(&mut machine)?;
        crate::profile::mark(crate::profile::TAG_EXECUTED);
        return Ok((scratch.expanded, scratch.executed));
    }
    execute_program_heap(program, inputs, layout, runtime_accounts, origin, None)
}

#[inline(never)]
fn execute_program_grant<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
    grant: &mut GrantExecContext<'data>,
) -> Result<(u8, u64), ProgramError> {
    execute_program_heap(
        program,
        inputs,
        layout,
        runtime_accounts,
        origin,
        Some(grant),
    )
}

#[inline(never)]
fn execute_program_heap<'data>(
    program: &ProgramView<'data>,
    inputs: &RunInputs<'data>,
    layout: &RunLayout,
    runtime_accounts: &'data [AccountView],
    origin: RunOrigin<'data>,
    grant: Option<&mut GrantExecContext<'data>>,
) -> Result<(u8, u64), ProgramError> {
    let h = program.header;
    let mut w64 = if h.regs_w64() == 0 {
        Vec::new()
    } else {
        vec![0u64; h.regs_w64()]
    };
    let mut w128 = if h.regs_w128() == 0 {
        Vec::new()
    } else {
        vec![0u128; h.regs_w128()]
    };
    let mut pks = if h.regs_pk() == 0 {
        Vec::new()
    } else {
        vec![[0u8; 32]; h.regs_pk()]
    };
    let mut slices = if h.regs_bytes() == 0 {
        Vec::new()
    } else {
        vec![BytesSlice::default(); h.regs_bytes()]
    };
    crate::profile::mark(crate::profile::TAG_REGISTERS_ALLOCATED);

    let mut scratch = Scratch::new(program, layout, origin.has_writable_guard());
    crate::profile::mark(crate::profile::TAG_STATE_ALLOCATED);

    let mut machine = Machine {
        program,
        inputs,
        accounts: runtime_accounts,
        regs: Regs::new(&mut w64, &mut w128, &mut pks, &mut slices),
        scratch: &mut scratch,
        iterations: layout.iterations,
        origin,
        grant,
        loop_remaining: 0,
        loop_start: 0,
        loop_pass: 0,
        row_base: NO_ROWS,
        row_stride: 0,
    };
    dispatch(&mut machine)?;
    crate::profile::mark(crate::profile::TAG_EXECUTED);
    Ok((scratch.expanded, scratch.executed))
}

/// Encodes the 48-byte `BEV2` run event (spec §5.4 and Phase 2 §4.6).
pub fn encode_event(
    iterations: usize,
    expanded: u8,
    executed: u64,
    origin: RunOrigin<'_>,
) -> [u8; RUN_EVENT_LEN] {
    let mut event = [0u8; RUN_EVENT_LEN];
    event[0..4].copy_from_slice(&RUN_EVENT_MAGIC);
    event[4] = RUN_EVENT_VERSION;
    event[5] = match origin {
        RunOrigin::Stored { .. } => RUN_EVENT_ORIGIN_STORED,
        RunOrigin::Inline => RUN_EVENT_ORIGIN_INLINE,
        RunOrigin::Grant { .. } => RUN_EVENT_ORIGIN_GRANT,
    };
    event[6] = u8::try_from(iterations).unwrap_or(u8::MAX);
    event[7] = expanded;
    event[8..16].copy_from_slice(&executed.to_le_bytes());
    match origin {
        RunOrigin::Stored { address, .. } => event[16..48].copy_from_slice(address.as_ref()),
        RunOrigin::Grant(g) => event[16..48].copy_from_slice(g.grant.as_ref()),
        RunOrigin::Inline => {}
    }
    event
}

/// C-layout slice descriptor for `sol_log_data`.
#[cfg(target_os = "solana")]
#[repr(C)]
struct LogSlice {
    ptr: *const u8,
    len: u64,
}

/// Logs the single-slice 48-byte `BEV2` run event via `sol_log_data`.
#[inline(always)]
pub(crate) fn emit_run_event(event: &[u8]) {
    #[cfg(target_os = "solana")]
    // SAFETY: `slice` points to the live `event` buffer.
    unsafe {
        let slice = LogSlice {
            ptr: event.as_ptr(),
            len: event.len() as u64,
        };
        pinocchio::syscalls::sol_log_data((&slice as *const LogSlice).cast(), 1);
    }
    #[cfg(not(target_os = "solana"))]
    let _ = event;
}

/// Logs `OP_EMIT` as a 2-slice `sol_log_data(&[origin, bytes])`.
#[inline(always)]
fn emit_two_slices(origin: &[u8], bytes: &[u8]) {
    #[cfg(target_os = "solana")]
    // SAFETY: both `LogSlice` descriptors point to live borrowed slices.
    unsafe {
        let slices = [
            LogSlice {
                ptr: origin.as_ptr(),
                len: origin.len() as u64,
            },
            LogSlice {
                ptr: bytes.as_ptr(),
                len: bytes.len() as u64,
            },
        ];
        pinocchio::syscalls::sol_log_data(slices.as_ptr().cast(), 2);
    }
    #[cfg(not(target_os = "solana"))]
    let _ = (origin, bytes);
}

struct Machine<'run, 'data> {
    program: &'run ProgramView<'data>,
    inputs: &'run RunInputs<'data>,
    accounts: &'data [AccountView],
    regs: Regs<'run, 'data>,
    scratch: &'run mut Scratch<'data>,
    iterations: usize,
    origin: RunOrigin<'data>,
    grant: Option<&'run mut GrantExecContext<'data>>,
    /// Active loop state lives on `Machine` so `dispatch` keeps its 4 hot loop values
    /// (`machine`, `pc`, `cur_code.ptr`, `cur_code.len`) in SBF's 4 callee-saved registers
    /// `r6..r9` without stack spills.
    loop_remaining: usize,
    loop_start: usize,
    loop_pass: usize,
    row_base: usize,
    row_stride: usize,
}

impl Machine<'_, '_> {
    #[inline(always)]
    const fn row_opt(&self) -> Option<usize> {
        if self.row_base != NO_ROWS {
            Some(self.row_base)
        } else {
            None
        }
    }
}

/// Sentinel `row_base` when not inside a `FOREACH` row loop (`REPEAT` or root).
const NO_ROWS: usize = usize::MAX / 2;

/// Single-match 37-opcode `BVM2` dispatch loop: decodes `[op, f1, f2, f3]` directly with zero
/// `w0` reconstruction on the hot path, keeps only 4 live locals (`machine`, `pc`, `cur_code`)
/// across calls to fit SBF's 4 callee-saved registers `r6..r9`, and uses zero register snapshots.
#[inline(never)]
fn dispatch<'data>(machine: &mut Machine<'_, 'data>) -> ProgramResult {
    let mut cur_code = machine.program.code;
    let mut pc = 0usize;

    loop {
        let Some(&[op, f1, f2, f3]) = cur_code.get(pc) else {
            let rem = machine.loop_remaining;
            if rem <= 1 {
                if rem == 0 {
                    return Ok(());
                }
                finish_loop(machine.scratch);
                let body_end = cur_code.len();
                machine.loop_remaining = 0;
                machine.row_base = NO_ROWS;
                pc = body_end;
                cur_code = machine.program.code;
                continue;
            }
            machine.loop_remaining = rem - 1;
            machine.loop_pass = machine.loop_pass.wrapping_add(1);
            machine.row_base = machine.row_base.wrapping_add(machine.row_stride);
            pc = machine.loop_start;
            continue;
        };

        match op {
            OP_LOAD_INPUT => {
                let row_iter = if machine.row_base != NO_ROWS {
                    Some(machine.loop_pass)
                } else {
                    None
                };
                if let Err(e) =
                    machine
                        .inputs
                        .load_into(machine.program, f2, f1, row_iter, &mut machine.regs)
                {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1);
            }

            OP_CONST => match f1 {
                CONST_BOOL => {
                    if f3 > 1 {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    }
                    if let Err(e) = machine.regs.set_w64(f2, f3 as u64) {
                        return Err(dispatch_err(e, cur_code, pc));
                    }
                    pc = pc.wrapping_add(1);
                }
                CONST_U64 | CONST_I64 => {
                    let Some(c) = machine.program.consts_u64.get(f3 as usize) else {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    };
                    if let Err(e) = machine.regs.set_w64(f2, c.value()) {
                        return Err(dispatch_err(e, cur_code, pc));
                    }
                    pc = pc.wrapping_add(1);
                }
                CONST_PUBKEY => {
                    let Some(pk) = machine.program.pubkeys.get(f3 as usize) else {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    };
                    if let Err(e) = machine.regs.set_pk(f2, pk.bytes) {
                        return Err(dispatch_err(e, cur_code, pc));
                    }
                    pc = pc.wrapping_add(1);
                }
                _ => {
                    let Some(&raw1) = cur_code.get(pc.wrapping_add(1)) else {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    };
                    if let Err(e) = exec_const_wide(
                        machine.program,
                        f1,
                        f2,
                        u32::from_le_bytes(raw1),
                        &mut machine.regs,
                    ) {
                        return Err(dispatch_err(e, cur_code, pc));
                    }
                    pc = pc.wrapping_add(2);
                }
            },

            OP_MOVE => {
                let res = if f1 == BANK_W64 {
                    machine
                        .regs
                        .get_w64(f3)
                        .and_then(|v| machine.regs.set_w64(f2, v))
                } else {
                    exec_move_other(f1, f2, f3, &mut machine.regs)
                };
                if let Err(e) = res {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1);
            }

            OP_ALU_64 => {
                let dst = f1 & 0x3F;
                let a_reg = (f1 >> 6) | ((f2 & 0x0F) << 2);
                let b_reg = (f2 >> 4) | ((f3 & 0x03) << 4);
                let sub = f3 >> 2;
                let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
                let w1 = if imm {
                    let Some(&raw1) = cur_code.get(pc.wrapping_add(1)) else {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    };
                    u32::from_le_bytes(raw1)
                } else {
                    0
                };
                if let Err(e) = exec_alu_64(dst, a_reg, b_reg, sub, w1, &mut machine.regs) {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1 + usize::from(imm));
            }

            OP_CMP_64 => {
                let dst = f1 & 0x3F;
                let a_reg = (f1 >> 6) | ((f2 & 0x0F) << 2);
                let b_reg = (f2 >> 4) | ((f3 & 0x03) << 4);
                let sub = f3 >> 2;
                let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
                let w1 = if imm {
                    let Some(&raw1) = cur_code.get(pc.wrapping_add(1)) else {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    };
                    u32::from_le_bytes(raw1)
                } else {
                    0
                };
                if let Err(e) = exec_cmp_64(dst, a_reg, b_reg, sub, w1, &mut machine.regs) {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1 + usize::from(imm));
            }

            OP_EQ_FIXED => {
                let dst = f1 & 0x3F;
                let a_reg = (f1 >> 6) | ((f2 & 0x0F) << 2);
                let b_reg = (f2 >> 4) | ((f3 & 0x03) << 4);
                let sub = f3 >> 2;
                let res = if (sub & EQ_FIXED_FLAG_BYTES) == 0 {
                    let is_ne = (sub & EQ_FIXED_FLAG_NE) != 0;
                    machine.regs.get_pk(a_reg).and_then(|pa| {
                        let pb = machine.regs.get_pk(b_reg)?;
                        machine.regs.set_w64(dst, u64::from(pubkey_eq(&pa, &pb) ^ is_ne))
                    })
                } else {
                    exec_eq_fixed_bytes(
                        dst,
                        a_reg,
                        b_reg,
                        sub,
                        &mut machine.regs,
                        &machine.scratch.return_bufs,
                    )
                };
                if let Err(e) = res {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1);
            }

            OP_REQUIRE => {
                let v = match machine.regs.get_w64(f1) {
                    Ok(v) => v,
                    Err(e) => return Err(dispatch_err(e, cur_code, pc)),
                };
                if v == 0 {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::RequirementFailed),
                        cur_code,
                        pc,
                    ));
                }
                pc = pc.wrapping_add(1);
            }

            OP_IF => {
                let cond = match machine.regs.get_w64(f1) {
                    Ok(v) => v,
                    Err(e) => return Err(dispatch_err(e, cur_code, pc)),
                };
                if cond == 0 {
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    let target = pc.wrapping_add(skip);
                    if skip < 3 || target > cur_code.len() {
                        return Err(dispatch_err(
                            RunError::Vm(BallistaError::InvalidTemplateProgram),
                            cur_code,
                            pc,
                        ));
                    }
                    pc = target;
                } else {
                    pc = pc.wrapping_add(1);
                }
            }

            OP_ELSE => {
                let skip = u16::from_le_bytes([f2, f3]) as usize;
                let target = pc.wrapping_add(skip);
                if skip < 3 || target > cur_code.len() {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                pc = target;
            }

            OP_ENDIF => {
                pc = pc.wrapping_add(1);
            }

            OP_FOREACH => {
                if machine.loop_remaining != 0 {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                let body_words = u16::from_le_bytes([f2, f3]) as usize;
                let body_start = pc.wrapping_add(1);
                let body_end = body_start.wrapping_add(body_words);
                let full_code = machine.program.code;
                if body_words == 0 || body_end > full_code.len() {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                if machine.iterations == 0 {
                    pc = body_end;
                } else {
                    setup_loop_cache(
                        machine.program,
                        &full_code[body_start..body_end],
                        machine.scratch,
                    );
                    machine.loop_start = body_start;
                    machine.loop_remaining = machine.iterations;
                    machine.loop_pass = 0;
                    machine.row_base = machine.program.header.fixed_account_count();
                    machine.row_stride = machine.program.header.batch_stride();
                    cur_code = &full_code[..body_end];
                    pc = body_start;
                }
            }

            OP_REPEAT => {
                if machine.loop_remaining != 0 {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                let Some(&raw1) = cur_code.get(pc.wrapping_add(1)) else {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                };
                let body_words = u16::from_le_bytes([raw1[0], raw1[1]]) as usize;
                let body_start = pc.wrapping_add(2);
                let body_end = body_start.wrapping_add(body_words);
                let full_code = machine.program.code;
                if f2 == 0 || body_words == 0 || body_end > full_code.len() {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                let count = match machine.regs.get_w64(f1) {
                    Ok(v) => v,
                    Err(e) => return Err(dispatch_err(e, cur_code, pc)),
                };
                if count > f2 as u64 {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::LoopCountExceeded),
                        cur_code,
                        pc,
                    ));
                }
                if count == 0 {
                    pc = body_end;
                } else {
                    setup_loop_cache(
                        machine.program,
                        &full_code[body_start..body_end],
                        machine.scratch,
                    );
                    machine.loop_start = body_start;
                    machine.loop_remaining = count as usize;
                    machine.loop_pass = 0;
                    machine.row_base = NO_ROWS;
                    machine.row_stride = 0;
                    cur_code = &full_code[..body_end];
                    pc = body_start;
                }
            }

            OP_BREAK_IF => {
                if machine.loop_remaining == 0 {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                }
                let cond = match machine.regs.get_w64(f1) {
                    Ok(v) => v,
                    Err(e) => return Err(dispatch_err(e, cur_code, pc)),
                };
                if cond != 0 {
                    finish_loop(machine.scratch);
                    let body_end = cur_code.len();
                    machine.loop_remaining = 0;
                    machine.row_base = NO_ROWS;
                    pc = body_end;
                    cur_code = machine.program.code;
                } else {
                    pc = pc.wrapping_add(1);
                }
            }

            OP_ACCOUNT_META => {
                if f1 >= META_GRANT_OWNER {
                    pc = exec_phase2(machine, pc, cur_code.len())?;
                    continue;
                }
                let res = match f1 {
                    META_LOOP_INDEX => {
                        if machine.loop_remaining == 0 {
                            Err(BallistaError::InvalidTemplateProgram.into())
                        } else {
                            machine.regs.set_w64(f2, machine.loop_pass as u64)
                        }
                    }
                    META_GROUP_LEN => {
                        let group = f3 as usize;
                        if group >= machine.program.header.account_group_count() {
                            Err(BallistaError::InvalidTemplateProgram.into())
                        } else {
                            machine
                                .regs
                                .set_w64(f2, machine.scratch.groups[group].1 as u64)
                        }
                    }
                    _ => resolve_account(machine.program, machine.accounts, f3, machine.row_opt())
                        .and_then(|a| match f1 {
                            META_KEY => machine.regs.set_pk(f2, a.address().to_bytes()),
                            META_OWNER => machine.regs.set_pk(f2, a.owner().to_bytes()),
                            META_LAMPORTS => machine.regs.set_w64(f2, a.lamports()),
                            META_DATA_LEN => machine.regs.set_w64(f2, a.data_len() as u64),
                            META_IS_EMPTY => {
                                machine.regs.set_w64(f2, u64::from(a.is_data_empty()))
                            }
                            META_IS_WRITABLE => {
                                machine.regs.set_w64(f2, u64::from(a.is_writable()))
                            }
                            _ => Err(BallistaError::InvalidTemplateProgram.into()),
                        }),
                };
                if let Err(e) = res {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(1);
            }

            OP_READ_ACCOUNT => {
                let Some(&raw1) = cur_code.get(pc.wrapping_add(1)) else {
                    return Err(dispatch_err(
                        RunError::Vm(BallistaError::InvalidTemplateProgram),
                        cur_code,
                        pc,
                    ));
                };
                if let Err(e) = exec_read_account(
                    machine.program,
                    machine.accounts,
                    f1,
                    f2,
                    f3,
                    raw1,
                    machine.row_opt(),
                    &mut machine.regs,
                ) {
                    return Err(dispatch_err(e, cur_code, pc));
                }
                pc = pc.wrapping_add(2);
            }

            OP_INVOKE => {
                let slot = machine.scratch.expanded;
                machine.scratch.expanded = machine.scratch.expanded.saturating_add(1);
                machine.scratch.last_invoked = None;
                let run_cpi = if f2 == NO_INDEX {
                    true
                } else {
                    match machine.regs.get_w64(f2) {
                        Ok(v) => v != 0,
                        Err(e) => return Err(dispatch_err(e, cur_code, pc)),
                    }
                };
                if run_cpi {
                    let cpi_idx = f1 as usize;
                    let cpi_res = if machine.scratch.built
                        && !machine.scratch.cache_cpi_vault
                        && machine.scratch.cache_cpi == Some(cpi_idx)
                    {
                        invoke_cpi_reused(machine)
                    } else {
                        invoke_cpi_build::<false>(machine, cpi_idx)
                    };
                    if let Err(e) = cpi_res {
                        return Err(dispatch_err(e, cur_code, pc));
                    }
                    if slot < 64 {
                        machine.scratch.executed |= 1u64 << slot;
                    }
                }
                pc = pc.wrapping_add(1);
            }

            _ => {
                pc = exec_extended(machine, pc, cur_code.len())?;
            }
        }
    }
}

/// Out-of-line router for the 21 colder/wider opcodes, taking 3 scalar registers (`r1..r3`) so
/// `dispatch` incurs zero stack spills and keeps a compact comparison tree for hot instructions.
#[inline(never)]
fn exec_extended<'data>(
    machine: &mut Machine<'_, 'data>,
    pc: usize,
    cur_end: usize,
) -> Result<usize, ProgramError> {
    let cur_code = &machine.program.code[..cur_end];
    let w0 = u32::from_le_bytes(cur_code[pc]);
    let (op, f1, f2, f3) = unpack_b4(w0);
    let row_base = machine.row_opt();

    let load_w = |idx: usize| -> RunResult<u32> {
        cur_code
            .get(idx)
            .copied()
            .map(u32::from_le_bytes)
            .ok_or_else(|| BallistaError::InvalidTemplateProgram.into())
    };

    let (res, words): (RunResult<()>, usize) = match op {
        OP_ALU_128 => {
            let (_, _, _, _, sub) = unpack_r3(w0);
            let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
            let r = if imm {
                load_w(pc.wrapping_add(1)).and_then(|w1| exec_alu_128(w0, w1, &mut machine.regs))
            } else {
                exec_alu_128(w0, 0, &mut machine.regs)
            };
            (r, 1 + usize::from(imm))
        }
        OP_CMP_128 => {
            let (_, _, _, _, sub) = unpack_r3(w0);
            let imm = (sub & CMP_FLAG_IMM_RHS) != 0;
            let r = if imm {
                load_w(pc.wrapping_add(1)).and_then(|w1| exec_cmp_128(w0, w1, &mut machine.regs))
            } else {
                exec_cmp_128(w0, 0, &mut machine.regs)
            };
            (r, 1 + usize::from(imm))
        }
        OP_MUL_DIV => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                let (b_reg, c_reg, _, _) = unpack_b4(w1);
                let round_up = (f1 & MUL_DIV_FLAG_ROUND_UP) != 0;
                if (f1 & MUL_DIV_FLAG_IS_U128) != 0 {
                    let a = machine.regs.get_w128(f3)?;
                    let b = machine.regs.get_w128(b_reg)?;
                    let c = machine.regs.get_w128(c_reg)?;
                    let q = math::mul_div_u128(a, b, c, round_up)?;
                    machine.regs.set_w128(f2, q)
                } else {
                    let a = machine.regs.get_w64(f3)?;
                    let b = machine.regs.get_w64(b_reg)?;
                    let c = machine.regs.get_w64(c_reg)?;
                    let q = math::mul_div_u64(a, b, c, round_up)?;
                    machine.regs.set_w64(f2, q)
                }
            });
            (r, 2)
        }
        OP_POW10 => {
            let r = machine.regs.get_w64(f3).and_then(|exp| match f1 {
                POW10_FLAG_U128 => machine.regs.set_w128(f2, math::pow10_u128(exp)?),
                POW10_FLAG_U64 => machine.regs.set_w64(f2, math::pow10_u64(exp)?),
                _ => Err(BallistaError::InvalidTemplateProgram.into()),
            });
            (r, 1)
        }
        OP_SIGNED_DELTA => (exec_signed_delta(w0, &mut machine.regs), 1),
        OP_SELECT => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                let (if_true, if_false, _, _) = unpack_b4(w1);
                let src = if machine.regs.get_w64(f3)? != 0 {
                    if_true
                } else {
                    if_false
                };
                exec_move(f1, f2, src, &mut machine.regs)
            });
            (r, 2)
        }
        OP_REVALIDATE_ACCOUNT => {
            let r = resolve_account_with_index(machine.program, machine.accounts, f1, row_base)
                .and_then(|(account, runtime_idx)| {
                    let constraint = machine
                        .program
                        .account_constraint(f1, row_base.is_some())
                        .ok_or(BallistaError::InvalidRuntimeAccount)?;
                    let active_vault = if (f1 & ITERATION_ACCOUNT_BIT) == 0 {
                        machine.origin.active_vault_bytes()
                    } else {
                        None
                    };
                    validate_account(
                        machine.program,
                        account,
                        constraint,
                        runtime_idx,
                        active_vault,
                    )
                });
            (r, 1)
        }
        OP_READ_BYTES => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_read_bytes(
                    f1,
                    f2,
                    f3,
                    w1,
                    &mut machine.regs,
                    &machine.scratch.return_bufs,
                )
            });
            (r, 2)
        }
        OP_SLICE_BYTES => {
            let r = load_w(pc.wrapping_add(1))
                .and_then(|w1| exec_slice_bytes(f1, f2, f3, w1, &mut machine.regs));
            (r, 2)
        }
        OP_BYTES_LEN => {
            let r = machine
                .regs
                .get_bytes(f2)
                .and_then(|b| machine.regs.set_w64(f1, b.len() as u64));
            (r, 1)
        }
        OP_CAPTURE_RETURN_DATA => (
            exec_capture_return_data(
                machine.program,
                machine.accounts,
                f1,
                f2,
                row_base,
                &mut machine.regs,
                machine.scratch,
            ),
            1,
        ),
        OP_SHA256 => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_sha256(
                    machine.program,
                    f1,
                    f2,
                    w1,
                    &mut machine.regs,
                    machine.scratch,
                )
            });
            (r, 2)
        }
        OP_VERIFY_MERKLE => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_verify_merkle(w0, w1, &mut machine.regs, &machine.scratch.return_bufs)
            });
            (r, 2)
        }
        OP_DERIVE_PDA | OP_CREATE_PDA => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_pda(
                    machine.program,
                    machine.accounts,
                    op == OP_CREATE_PDA,
                    f2,
                    f3,
                    w1,
                    row_base,
                    &mut machine.regs,
                    &machine.scratch.return_bufs,
                )
            });
            (r, 2)
        }
        OP_CLOCK => {
            let r = read_clock()
                .map_err(RunError::from)
                .and_then(|clock| {
                    let value = match f1 {
                        CLOCK_SLOT => clock.slot,
                        CLOCK_UNIX_TIMESTAMP => clock.unix_timestamp as u64,
                        CLOCK_EPOCH => clock.epoch,
                        _ => return Err(BallistaError::InvalidTemplateProgram.into()),
                    };
                    machine.regs.set_w64(f2, value)
                });
            (r, 1)
        }
        OP_IX_META => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                let sysvar = resolve_account(machine.program, machine.accounts, f3, None)?;
                introspect::ix_meta(sysvar, w0, w1, &mut machine.regs)
            });
            (r, 2)
        }
        OP_IX_READ => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                let sysvar = resolve_account(machine.program, machine.accounts, f3, None)?;
                introspect::ix_read(sysvar, w0, w1, &mut machine.regs)
            });
            (r, 2)
        }
        OP_GUARD_SIGNER_GROUP => {
            let r = load_w(pc.wrapping_add(1))
                .and_then(|w1| load_w(pc.wrapping_add(2)).map(|w2| (w1, w2)))
                .and_then(|(w1, w2)| {
                    let group = f2 as usize;
                    if group >= machine.program.header.account_group_count() {
                        return Err(BallistaError::InvalidTemplateProgram.into());
                    }
                    let (start, len) = machine.scratch.groups[group];
                    let signer = resolve_account(machine.program, machine.accounts, f3, row_base)?;
                    let allowed_mask = (w1 as u64) | ((w2 as u64) << 32);
                    guard::guard_signer_group(&guard::GuardContext {
                        accounts: machine.accounts,
                        group_start: start as usize,
                        group_len: len as usize,
                        signer,
                        flags: f1,
                        allowed_mask,
                        fixed_count: machine.program.header.fixed_account_count(),
                        batch_stride: machine.program.header.batch_stride(),
                        row_base,
                    })
                });
            (r, 3)
        }
        OP_EMIT | OP_SET_RETURN_DATA => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_output(
                    machine.program,
                    op == OP_EMIT,
                    f2,
                    w1,
                    machine.origin,
                    &machine.regs,
                    machine.scratch,
                )
            });
            (r, 2)
        }
        _ => return exec_phase2(machine, pc, cur_end),
    };

    if let Err(e) = res {
        return Err(e.at(pc, w0));
    }
    Ok(pc.wrapping_add(words))
}

/// Dedicated out-of-line router for Phase 2 opcodes (`OP_ACCOUNT_META` `8..=14` and `38..=42`),
/// keeping `exec_extended` register pressure and prologue cost identical to Commit 1.
#[cold]
#[inline(never)]
fn exec_phase2<'data>(
    machine: &mut Machine<'_, 'data>,
    pc: usize,
    cur_end: usize,
) -> Result<usize, ProgramError> {
    let cur_code = &machine.program.code[..cur_end];
    let w0 = u32::from_le_bytes(cur_code[pc]);
    let (op, f1, f2, f3) = unpack_b4(w0);
    let load_w = |idx: usize| -> RunResult<u32> {
        cur_code
            .get(idx)
            .copied()
            .map(u32::from_le_bytes)
            .ok_or_else(|| BallistaError::InvalidTemplateProgram.into())
    };

    let (res, words): (RunResult<()>, usize) = match op {
        OP_ACCOUNT_META => (
            exec_grant_meta(f1, f2, f3, machine.grant.as_deref(), &mut machine.regs),
            1,
        ),
        OP_INVOKE_VAULT_SIGNED => {
            let r = if f3 != 0 {
                Err(BallistaError::InvalidTemplateProgram.into())
            } else if machine.grant.is_none() {
                Err(BallistaError::GrantRequired.into())
            } else {
                let slot = machine.scratch.expanded;
                machine.scratch.expanded = machine.scratch.expanded.saturating_add(1);
                machine.scratch.last_invoked = None;
                let run_cpi = if f2 == NO_INDEX {
                    Ok(true)
                } else {
                    machine.regs.get_w64(f2).map(|v| v != 0)
                };
                run_cpi.and_then(|do_run| {
                    if do_run {
                        let cpi_idx = f1 as usize;
                        if machine.scratch.built
                            && machine.scratch.cache_cpi_vault
                            && machine.scratch.cache_cpi == Some(cpi_idx)
                        {
                            invoke_cpi_reused_vault(machine)?;
                        } else {
                            invoke_cpi_build::<true>(machine, cpi_idx)?;
                        }
                        if slot < 64 {
                            machine.scratch.executed |= 1u64 << slot;
                        }
                    }
                    Ok(())
                })
            };
            (r, 1)
        }
        OP_READ_BOUND_PARAM => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_read_bound_param(f1, f2, f3, w1, machine.grant.as_deref(), &mut machine.regs)
            });
            (r, 2)
        }
        OP_READ_GRANT_STATE => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_read_grant_state(f1, f2, f3, w1, machine.grant.as_deref(), &mut machine.regs)
            });
            (r, 2)
        }
        OP_WRITE_GRANT_STATE => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_write_grant_state(
                    f1,
                    f2,
                    f3,
                    w1,
                    machine.grant.as_deref_mut(),
                    &machine.regs,
                )
            });
            (r, 2)
        }
        OP_DUTCH_BOUNTY => {
            let r = load_w(pc.wrapping_add(1)).and_then(|w1| {
                exec_dutch_bounty(f1, f2, f3, w1, machine.grant.as_deref(), &mut machine.regs)
            });
            (r, 2)
        }
        _ => (Err(BallistaError::InvalidTemplateProgram.into()), 1),
    };

    if let Err(e) = res {
        return Err(e.at(pc, w0));
    }
    Ok(pc.wrapping_add(words))
}

#[cold]
#[inline(never)]
fn exec_grant_meta(
    sub: u8,
    dst: u8,
    arg: u8,
    grant: Option<&GrantExecContext<'_>>,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    if !(META_GRANT_OWNER..=META_GRANT_MAX_RUNS).contains(&sub) || arg != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let ctx = grant.ok_or(BallistaError::GrantRequired)?;
    match sub {
        META_GRANT_OWNER => regs.set_pk(dst, ctx.owner),
        META_GRANT_DELEGATE => regs.set_pk(dst, ctx.delegate),
        META_GRANT_CALLER => regs.set_pk(dst, ctx.caller),
        META_GRANT_READY_SLOT => regs.set_w64(dst, ctx.ready_slot),
        META_GRANT_EXPIRY_TS => regs.set_w64(dst, ctx.expiry_ts as u64),
        META_GRANT_RUNS_USED => regs.set_w64(dst, ctx.runs_used_before as u64),
        META_GRANT_MAX_RUNS => regs.set_w64(dst, ctx.max_runs as u64),
        _ => unreachable!(),
    }
}

#[inline(never)]
fn exec_read_bound_param<'data>(
    sub_flags: u8,
    dst: u8,
    arg3: u8,
    w1: u32,
    grant: Option<&GrantExecContext<'data>>,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    if arg3 != 0 || (sub_flags & 0x30) != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let kind = sub_flags & READ_KIND_MASK;
    if kind > READ_BYTES {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let dyn_off = (sub_flags & READ_FLAG_DYN_OFFSET) != 0;
    let dyn_len = (sub_flags & READ_FLAG_DYN_LEN) != 0;
    if kind != READ_BYTES && dyn_len {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let ctx = grant.ok_or(BallistaError::GrantRequired)?;
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let offset = if dyn_off {
        if w1_1 != 0 {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }
        usize::try_from(regs.get_w64(w1_0)?).map_err(|_| BallistaError::BoundParamsOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    if kind == READ_BYTES {
        let len = if dyn_len {
            if w1_3 != 0 {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let d = usize::try_from(regs.get_w64(w1_2)?)
                .map_err(|_| BallistaError::BoundParamsOutOfRange)?;
            if d == 0 || d > MAX_BOUND_PARAMS_BYTES {
                return Err(BallistaError::BoundParamsOutOfRange.into());
            }
            d
        } else {
            let s = u16::from_le_bytes([w1_2, w1_3]) as usize;
            if s == 0 || s > MAX_BOUND_PARAMS_BYTES {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            s
        };
        let slice = offset
            .checked_add(len)
            .and_then(|end| ctx.bound_params.get(offset..end))
            .ok_or(BallistaError::BoundParamsOutOfRange)?;
        return regs.set_bytes(dst, BytesSlice::Borrowed(slice));
    }
    if w1_2 != 0 || w1_3 != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    decode_scalar_into(
        kind,
        ctx.bound_params,
        offset,
        dst,
        regs,
        BallistaError::BoundParamsOutOfRange,
    )
}

#[inline(never)]
fn exec_read_grant_state(
    kind: u8,
    dst: u8,
    arg3: u8,
    w1: u32,
    grant: Option<&GrantExecContext<'_>>,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    if kind >= READ_BYTES || arg3 != 0 || w1_2 != 0 || w1_3 != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let ctx = grant.ok_or(BallistaError::GrantRequired)?;
    let offset = u16::from_le_bytes([w1_0, w1_1]) as usize;
    let state = &ctx.state_buf[..ctx.state_len as usize];
    decode_scalar_into(
        kind,
        state,
        offset,
        dst,
        regs,
        BallistaError::GrantStateOutOfBounds,
    )
}

#[inline(never)]
fn exec_write_grant_state(
    kind: u8,
    src: u8,
    arg3: u8,
    w1: u32,
    grant: Option<&mut GrantExecContext<'_>>,
    regs: &Regs<'_, '_>,
) -> RunResult<()> {
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    if kind >= READ_BYTES || arg3 != 0 || w1_2 != 0 || w1_3 != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let Some((_, width)) = read_scalar_spec(kind) else {
        return Err(BallistaError::InvalidTemplateProgram.into());
    };
    let ctx = grant.ok_or(BallistaError::GrantRequired)?;
    let offset = u16::from_le_bytes([w1_0, w1_1]) as usize;
    let state_len = ctx.state_len as usize;
    let end = offset
        .checked_add(width)
        .filter(|&e| e <= state_len)
        .ok_or(BallistaError::GrantStateOutOfBounds)?;
    let dst = &mut ctx.state_buf[offset..end];
    match kind {
        READ_BOOL => dst[0] = u8::from(regs.get_w64(src)? != 0),
        READ_U8 => {
            dst[0] = u8::try_from(regs.get_w64(src)?).map_err(|_| BallistaError::ArithmeticOverflow)?;
        }
        READ_U16 => {
            let v = u16::try_from(regs.get_w64(src)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_U32 => {
            let v = u32::try_from(regs.get_w64(src)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_I32 => {
            let v = i32::try_from(regs.get_w64(src)? as i64)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            dst.copy_from_slice(&v.to_le_bytes());
        }
        READ_U64 | READ_I64 => {
            dst.copy_from_slice(&regs.get_w64(src)?.to_le_bytes());
        }
        READ_U128 | READ_I128 => {
            dst.copy_from_slice(&regs.get_w128(src)?.to_le_bytes());
        }
        READ_PUBKEY => {
            dst.copy_from_slice(&regs.get_pk(src)?);
        }
        _ => return Err(BallistaError::InvalidTemplateProgram.into()),
    }
    ctx.state_dirty = true;
    Ok(())
}

#[inline(never)]
fn exec_dutch_bounty(
    flags: u8,
    dst: u8,
    min_reg: u8,
    w1: u32,
    grant: Option<&GrantExecContext<'_>>,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    let (max_reg, dur_reg, ready_reg, w1_3) = unpack_b4(w1);
    if (flags & !DUTCH_FLAGS_MASK) != 0 || w1_3 != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let explicit_ready = (flags & DUTCH_FLAG_EXPLICIT_READY_SLOT) != 0;
    let ready_slot = if explicit_ready {
        regs.get_w64(ready_reg)?
    } else {
        if ready_reg != 0 {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }
        grant.ok_or(BallistaError::GrantRequired)?.ready_slot
    };
    let min_bounty = regs.get_w64(min_reg)?;
    let max_bounty = regs.get_w64(max_reg)?;
    let duration_slots = regs.get_w64(dur_reg)?;
    let current_slot = read_clock().map_err(RunError::from)?.slot;
    let bounty = compute_dutch_bounty(
        min_bounty,
        max_bounty,
        ready_slot,
        duration_slots,
        current_slot,
    )
    .ok_or(BallistaError::InvalidDutchBounty)?;
    regs.set_w64(dst, bounty)
}

#[inline(never)]
fn exec_const_wide<'data>(
    program: &ProgramView<'data>,
    kind: u8,
    dst: u8,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    match kind {
        CONST_U128 | CONST_I128 => {
            let (o0, o1, l0, l1) = unpack_b4(w1);
            let off = u16::from_le_bytes([o0, o1]) as usize;
            let len = u16::from_le_bytes([l0, l1]) as usize;
            if len != 16 {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let arr = read_arr::<16>(program.blob, off, BallistaError::InvalidTemplateProgram)?;
            regs.set_w128(dst, u128::from_le_bytes(*arr))
        }
        CONST_BYTES => {
            let (o0, o1, l0, l1) = unpack_b4(w1);
            let off = u16::from_le_bytes([o0, o1]) as usize;
            let len = u16::from_le_bytes([l0, l1]) as usize;
            if len > MAX_RETURN_DATA_LEN {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let end = off
                .checked_add(len)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            let slice = program
                .blob
                .get(off..end)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            regs.set_bytes(dst, BytesSlice::Borrowed(slice))
        }
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(never)]
fn exec_move_other<'data>(bank: u8, dst: u8, src: u8, regs: &mut Regs<'_, 'data>) -> RunResult<()> {
    match bank {
        BANK_W128 => regs.set_w128(dst, regs.get_w128(src)?),
        BANK_PK => regs.set_pk(dst, regs.get_pk(src)?),
        BANK_BYTES => regs.set_bytes(dst, regs.get_bytes(src)?),
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(always)]
fn exec_move<'data>(bank: u8, dst: u8, src: u8, regs: &mut Regs<'_, 'data>) -> RunResult<()> {
    if bank == BANK_W64 {
        regs.set_w64(dst, regs.get_w64(src)?)
    } else {
        exec_move_other(bank, dst, src, regs)
    }
}

#[inline(always)]
fn exec_alu_64(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;
    let a = regs.get_w64(a_reg)?;

    let out = if alu_op <= ALU64_MAX_U64 {
        let b = if imm { w1 as u64 } else { regs.get_w64(b_reg)? };
        match alu_op {
            ALU64_ADD_U64 => a.checked_add(b).ok_or(BallistaError::ArithmeticOverflow)?,
            ALU64_SUB_U64 => a.checked_sub(b).ok_or(BallistaError::ArithmeticOverflow)?,
            ALU64_MUL_U64 => a.checked_mul(b).ok_or(BallistaError::ArithmeticOverflow)?,
            ALU64_DIV_U64 => {
                if b == 0 {
                    return Err(BallistaError::DivisionByZero.into());
                }
                a / b
            }
            ALU64_REM_U64 => {
                if b == 0 {
                    return Err(BallistaError::DivisionByZero.into());
                }
                a % b
            }
            ALU64_MIN_U64 => a.min(b),
            ALU64_MAX_U64 => a.max(b),
            _ => unreachable!(),
        }
    } else {
        match alu_op {
            ALU64_BOOL_AND => u64::from(a != 0 && regs.get_w64(b_reg)? != 0),
            ALU64_BOOL_OR => u64::from(a != 0 || regs.get_w64(b_reg)? != 0),
            ALU64_BOOL_NOT => u64::from(a == 0),
            _ => return exec_alu_64_slow(dst, a, b_reg, alu_op, imm, w1, regs),
        }
    };
    regs.set_w64(dst, out)
}

#[inline(never)]
fn exec_alu_64_slow(
    dst: u8,
    a: u64,
    b_reg: u8,
    alu_op: u8,
    imm: bool,
    w1: u32,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    let out = match alu_op {
        ALU64_SHL_U64..=ALU64_BIT_XOR_U64 => {
            let b = if imm { w1 as u64 } else { regs.get_w64(b_reg)? };
            match alu_op {
                ALU64_SHL_U64 => math::shl_u64(a, b)?,
                ALU64_SHR_U64 => math::shr_u64(a, b),
                ALU64_BIT_AND_U64 => a & b,
                ALU64_BIT_OR_U64 => a | b,
                ALU64_BIT_XOR_U64 => a ^ b,
                _ => unreachable!(),
            }
        }
        ALU64_ADD_I64..=ALU64_MAX_I64 => {
            let sa = a as i64;
            let sb = if imm {
                (w1 as i32) as i64
            } else {
                regs.get_w64(b_reg)? as i64
            };
            let res = match alu_op {
                ALU64_ADD_I64 => sa.checked_add(sb).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU64_SUB_I64 => sa.checked_sub(sb).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU64_MUL_I64 => sa.checked_mul(sb).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU64_DIV_I64 => {
                    if sb == 0 {
                        return Err(BallistaError::DivisionByZero.into());
                    }
                    sa.checked_div(sb).ok_or(BallistaError::ArithmeticOverflow)?
                }
                ALU64_REM_I64 => {
                    if sb == 0 {
                        return Err(BallistaError::DivisionByZero.into());
                    }
                    sa.checked_rem(sb).ok_or(BallistaError::ArithmeticOverflow)?
                }
                ALU64_MIN_I64 => sa.min(sb),
                ALU64_MAX_I64 => sa.max(sb),
                _ => unreachable!(),
            };
            res as u64
        }
        ALU64_CAST_U64_TO_I64 => {
            i64::try_from(a).map_err(|_| BallistaError::ArithmeticOverflow)? as u64
        }
        ALU64_CAST_I64_TO_U64 => {
            u64::try_from(a as i64).map_err(|_| BallistaError::ArithmeticOverflow)?
        }
        ALU64_NEG_I64 => (a as i64)
            .checked_neg()
            .ok_or(BallistaError::ArithmeticOverflow)? as u64,
        ALU64_ABS_I64 => (a as i64).unsigned_abs(),
        _ => return Err(BallistaError::InvalidTemplateProgram.into()),
    };
    regs.set_w64(dst, out)
}

#[inline(never)]
fn exec_alu_128(w0: u32, w1: u32, regs: &mut Regs<'_, '_>) -> RunResult<()> {
    let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
    let imm = (sub & ALU_FLAG_IMM_RHS) != 0;
    let alu_op = sub & ALU_SUB_MASK;

    match alu_op {
        ALU128_ADD_U128..=ALU128_MAX_U128 | ALU128_BIT_AND_U128..=ALU128_BIT_XOR_U128 => {
            let a = regs.get_w128(a_reg)?;
            let b = if imm {
                w1 as u128
            } else {
                regs.get_w128(b_reg)?
            };
            let out = match alu_op {
                ALU128_ADD_U128 => a.checked_add(b).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU128_SUB_U128 => a.checked_sub(b).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU128_MUL_U128 => math::checked_mul_u128(a, b)?,
                ALU128_DIV_U128 => math::div_rem_u128(a, b)?.0,
                ALU128_REM_U128 => math::div_rem_u128(a, b)?.1,
                ALU128_MIN_U128 => a.min(b),
                ALU128_MAX_U128 => a.max(b),
                ALU128_BIT_AND_U128 => a & b,
                ALU128_BIT_OR_U128 => a | b,
                ALU128_BIT_XOR_U128 => a ^ b,
                _ => unreachable!(),
            };
            regs.set_w128(dst, out)
        }
        ALU128_SHL_U128 | ALU128_SHR_U128 => {
            let a = regs.get_w128(a_reg)?;
            let bits = if imm { w1 as u64 } else { regs.get_w64(b_reg)? };
            let out = if alu_op == ALU128_SHL_U128 {
                math::shl_u128(a, bits)?
            } else {
                math::shr_u128(a, bits)
            };
            regs.set_w128(dst, out)
        }
        ALU128_ADD_I128..=ALU128_MAX_I128 => {
            let sa = regs.get_w128(a_reg)? as i128;
            let sb = if imm {
                (w1 as i32) as i128
            } else {
                regs.get_w128(b_reg)? as i128
            };
            let out = match alu_op {
                ALU128_ADD_I128 => sa.checked_add(sb).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU128_SUB_I128 => sa.checked_sub(sb).ok_or(BallistaError::ArithmeticOverflow)?,
                ALU128_MUL_I128 => math::checked_mul_i128(sa, sb)?,
                ALU128_DIV_I128 => math::div_rem_i128(sa, sb)?.0,
                ALU128_REM_I128 => math::div_rem_i128(sa, sb)?.1,
                ALU128_MIN_I128 => sa.min(sb),
                ALU128_MAX_I128 => sa.max(sb),
                _ => unreachable!(),
            };
            regs.set_w128(dst, out as u128)
        }
        ALU128_CAST_U64_TO_U128 => regs.set_w128(dst, regs.get_w64(a_reg)? as u128),
        ALU128_CAST_I64_TO_U128 => {
            let v = u128::try_from(regs.get_w64(a_reg)? as i64)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w128(dst, v)
        }
        ALU128_CAST_U64_TO_I128 => regs.set_w128(dst, (regs.get_w64(a_reg)? as i128) as u128),
        ALU128_CAST_I64_TO_I128 => {
            regs.set_w128(dst, ((regs.get_w64(a_reg)? as i64) as i128) as u128)
        }
        ALU128_CAST_U128_TO_U64 => {
            let v = u64::try_from(regs.get_w128(a_reg)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w64(dst, v)
        }
        ALU128_CAST_U128_TO_I64 => {
            let v = i64::try_from(regs.get_w128(a_reg)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w64(dst, v as u64)
        }
        ALU128_CAST_I128_TO_I64 => {
            let v = i64::try_from(regs.get_w128(a_reg)? as i128)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w64(dst, v as u64)
        }
        ALU128_CAST_I128_TO_U64 => {
            let v = u64::try_from(regs.get_w128(a_reg)? as i128)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w64(dst, v)
        }
        ALU128_CAST_U128_TO_I128 => {
            let v = i128::try_from(regs.get_w128(a_reg)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w128(dst, v as u128)
        }
        ALU128_CAST_I128_TO_U128 => {
            let v = u128::try_from(regs.get_w128(a_reg)? as i128)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            regs.set_w128(dst, v)
        }
        ALU128_NEG_I128 => {
            let v = (regs.get_w128(a_reg)? as i128)
                .checked_neg()
                .ok_or(BallistaError::ArithmeticOverflow)?;
            regs.set_w128(dst, v as u128)
        }
        ALU128_ABS_I128 => regs.set_w128(dst, (regs.get_w128(a_reg)? as i128).unsigned_abs()),
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(always)]
fn exec_signed_delta(w0: u32, regs: &mut Regs<'_, '_>) -> RunResult<()> {
    let (_, dst, after_reg, before_reg, mode) = unpack_r3(w0);
    match mode {
        DELTA_U64_TO_I64 => {
            let narrowed = ballista_common::math::signed_delta_u64_to_i64(
                regs.get_w64(after_reg)?,
                regs.get_w64(before_reg)?,
            )
            .map_err(math::map_math_error)?;
            regs.set_w64(dst, narrowed as u64)
        }
        DELTA_U64_TO_I128 => {
            let diff = ballista_common::math::signed_delta_u64_to_i128(
                regs.get_w64(after_reg)?,
                regs.get_w64(before_reg)?,
            );
            regs.set_w128(dst, diff as u128)
        }
        DELTA_I64_TO_I128 => {
            let diff = ballista_common::math::signed_delta_i64_to_i128(
                regs.get_w64(after_reg)? as i64,
                regs.get_w64(before_reg)? as i64,
            );
            regs.set_w128(dst, diff as u128)
        }
        DELTA_U128_TO_I128 => {
            let res = ballista_common::math::signed_delta_u128_to_i128(
                regs.get_w128(after_reg)?,
                regs.get_w128(before_reg)?,
            )
            .map_err(math::map_math_error)?;
            regs.set_w128(dst, res as u128)
        }
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(always)]
fn cmp_ord<T: Ord>(cc: u8, a: T, b: T) -> RunResult<bool> {
    Ok(match cc {
        CMP_EQ => a == b,
        CMP_NE => a != b,
        CMP_LT => a < b,
        CMP_LTE => a <= b,
        CMP_GT => a > b,
        CMP_GTE => a >= b,
        _ => return Err(BallistaError::InvalidTemplateProgram.into()),
    })
}

#[inline(always)]
fn exec_cmp_64(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    w1: u32,
    regs: &mut Regs<'_, '_>,
) -> RunResult<()> {
    let cc = sub & CMP_CC_MASK;
    let signed = (sub & CMP_FLAG_SIGNED) != 0;
    let is_bool = (sub & CMP_FLAG_BOOL) != 0;
    let imm = (sub & CMP_FLAG_IMM_RHS) != 0;

    let res = if is_bool {
        let a = regs.get_w64(a_reg)? != 0;
        let b = regs.get_w64(b_reg)? != 0;
        match cc {
            CMP_EQ => a == b,
            CMP_NE => a != b,
            _ => return Err(BallistaError::InvalidTemplateProgram.into()),
        }
    } else if signed {
        let a = regs.get_w64(a_reg)? as i64;
        let b = if imm {
            (w1 as i32) as i64
        } else {
            regs.get_w64(b_reg)? as i64
        };
        cmp_ord(cc, a, b)?
    } else {
        let a = regs.get_w64(a_reg)?;
        let b = if imm { w1 as u64 } else { regs.get_w64(b_reg)? };
        cmp_ord(cc, a, b)?
    };
    regs.set_w64(dst, u64::from(res))
}

#[inline(never)]
fn exec_cmp_128(w0: u32, w1: u32, regs: &mut Regs<'_, '_>) -> RunResult<()> {
    let (_, dst, a_reg, b_reg, sub) = unpack_r3(w0);
    let cc = sub & CMP_CC_MASK;
    let signed = (sub & CMP_FLAG_SIGNED) != 0;
    let imm = (sub & CMP_FLAG_IMM_RHS) != 0;

    let res = if signed {
        let a = regs.get_w128(a_reg)? as i128;
        let b = if imm {
            (w1 as i32) as i128
        } else {
            regs.get_w128(b_reg)? as i128
        };
        cmp_ord(cc, a, b)?
    } else {
        let a = regs.get_w128(a_reg)?;
        let b = if imm {
            w1 as u128
        } else {
            regs.get_w128(b_reg)?
        };
        cmp_ord(cc, a, b)?
    };
    regs.set_w64(dst, u64::from(res))
}

#[inline(never)]
fn exec_eq_fixed_bytes<'data>(
    dst: u8,
    a_reg: u8,
    b_reg: u8,
    sub: u8,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    let is_ne = (sub & EQ_FIXED_FLAG_NE) != 0;
    let sa = regs.get_bytes(a_reg)?;
    let sb = regs.get_bytes(b_reg)?;
    let eq = sa.as_slice(return_bufs)? == sb.as_slice(return_bufs)?;
    regs.set_w64(dst, u64::from(eq ^ is_ne))
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn exec_read_account<'data>(
    program: &ProgramView<'_>,
    accounts: &'data [AccountView],
    sub_flags: u8,
    dst: u8,
    acct_ref: u8,
    raw1: [u8; 4],
    row_base: Option<usize>,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    let kind = sub_flags & READ_KIND_MASK;
    if kind == READ_BYTES {
        return exec_read_account_bytes(
            program,
            accounts,
            sub_flags,
            dst,
            acct_ref,
            u32::from_le_bytes(raw1),
            row_base,
            regs,
        );
    }
    let account = resolve_account(program, accounts, acct_ref, row_base)?;
    let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(raw1[0])?).map_err(|_| BallistaError::InvalidRuntimeAccount)?
    } else {
        u16::from_le_bytes([raw1[0], raw1[1]]) as usize
    };
    let data = account.try_borrow()?;
    if kind == READ_U64 {
        let bytes = read_arr::<8>(&data, offset, BallistaError::InvalidRuntimeAccount)?;
        return regs.set_w64(dst, u64::from_le_bytes(*bytes));
    }
    decode_scalar_into(
        kind,
        &data,
        offset,
        dst,
        regs,
        BallistaError::InvalidRuntimeAccount,
    )
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn exec_read_account_bytes<'data>(
    program: &ProgramView<'_>,
    accounts: &'data [AccountView],
    sub_flags: u8,
    dst: u8,
    acct_ref: u8,
    w1: u32,
    row_base: Option<usize>,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    let account = resolve_account(program, accounts, acct_ref, row_base)?;
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(w1_0)?).map_err(|_| BallistaError::InvalidRuntimeAccount)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    let constraint = program
        .account_constraint(acct_ref, row_base.is_some())
        .ok_or(BallistaError::InvalidRuntimeAccount)?;
    let safe_borrow = (constraint.flags & ACCOUNT_STRICT_READONLY) != 0
        || (program.cpis.is_empty()
            && (constraint.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) == 0);
    if !safe_borrow {
        return Err(BallistaError::WritableAccountBytesRead.into());
    }
    let len = if (sub_flags & READ_FLAG_DYN_LEN) != 0 {
        let dyn_len = usize::try_from(regs.get_w64(w1_2)?)
            .map_err(|_| BallistaError::InvalidRuntimeAccount)?;
        if dyn_len == 0 || dyn_len > MAX_RETURN_DATA_LEN {
            return Err(BallistaError::InvalidRuntimeAccount.into());
        }
        dyn_len
    } else {
        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
        if static_len == 0 || static_len > MAX_RETURN_DATA_LEN {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }
        static_len
    };
    // SAFETY: `safe_borrow` guarantees either (a) `program.cpis.is_empty()` so nothing can
    // write or resize any runtime account during this run, or (b) this slot has
    // `ACCOUNT_STRICT_READONLY`, so `validate_runtime_accounts` recorded it in `strict_ro_mask`
    // and `invoke_cpi` refuses any writable CPI meta aliasing its address. `borrow_unchecked`
    // leaves the borrow flag untouched so read-only CPIs can still borrow the account.
    let data = unsafe { account.borrow_unchecked() };
    let slice = offset
        .checked_add(len)
        .and_then(|end| data.get(offset..end))
        .ok_or(BallistaError::InvalidRuntimeAccount)?;
    regs.set_bytes(dst, BytesSlice::Borrowed(slice))
}

#[inline(always)]
fn exec_read_bytes<'data>(
    sub_flags: u8,
    dst: u8,
    src_reg: u8,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    let (w1_0, w1_1, _, _) = unpack_b4(w1);
    let kind = sub_flags & READ_KIND_MASK;
    let offset = if (sub_flags & READ_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(w1_0)?).map_err(|_| BallistaError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    let src = regs.get_bytes(src_reg)?;
    let slice = src.as_slice(return_bufs)?;
    decode_scalar_into(kind, slice, offset, dst, regs, BallistaError::BytesOutOfRange)
}

#[inline(always)]
fn exec_slice_bytes<'data>(
    flags: u8,
    dst: u8,
    src_reg: u8,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
) -> RunResult<()> {
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let offset = if (flags & SLICE_FLAG_DYN_OFFSET) != 0 {
        usize::try_from(regs.get_w64(w1_0)?).map_err(|_| BallistaError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_0, w1_1]) as usize
    };
    let len = if (flags & SLICE_FLAG_DYN_LEN) != 0 {
        usize::try_from(regs.get_w64(w1_2)?).map_err(|_| BallistaError::BytesOutOfRange)?
    } else {
        u16::from_le_bytes([w1_2, w1_3]) as usize
    };
    if len > MAX_RETURN_DATA_LEN {
        return Err(BallistaError::BytesOutOfRange.into());
    }
    let src = regs.get_bytes(src_reg)?;
    let sub = src.subslice(offset, len)?;
    regs.set_bytes(dst, sub)
}

/// Decodes a `ReadKind` scalar (`0..=9`) at `offset` directly into `regs[dst]`.
#[inline(never)]
pub(crate) fn decode_scalar_into<'data>(
    kind: u8,
    data: &[u8],
    offset: usize,
    dst: u8,
    regs: &mut Regs<'_, 'data>,
    oob_error: BallistaError,
) -> RunResult<()> {
    match kind {
        READ_BOOL => {
            let &[byte] = read_arr::<1>(data, offset, oob_error)?;
            match byte {
                0 | 1 => regs.set_w64(dst, byte as u64),
                _ => Err(BallistaError::InvalidBoolData.into()),
            }
        }
        READ_U8 => regs.set_w64(dst, read_arr::<1>(data, offset, oob_error)?[0] as u64),
        READ_U16 => regs.set_w64(
            dst,
            u16::from_le_bytes(*read_arr::<2>(data, offset, oob_error)?) as u64,
        ),
        READ_U32 => regs.set_w64(
            dst,
            u32::from_le_bytes(*read_arr::<4>(data, offset, oob_error)?) as u64,
        ),
        READ_I32 => regs.set_w64(
            dst,
            (i32::from_le_bytes(*read_arr::<4>(data, offset, oob_error)?) as i64) as u64,
        ),
        READ_U64 => regs.set_w64(dst, u64::from_le_bytes(*read_arr::<8>(data, offset, oob_error)?)),
        READ_I64 => regs.set_w64(
            dst,
            i64::from_le_bytes(*read_arr::<8>(data, offset, oob_error)?) as u64,
        ),
        READ_U128 => regs.set_w128(
            dst,
            u128::from_le_bytes(*read_arr::<16>(data, offset, oob_error)?),
        ),
        READ_I128 => regs.set_w128(
            dst,
            i128::from_le_bytes(*read_arr::<16>(data, offset, oob_error)?) as u128,
        ),
        READ_PUBKEY => regs.set_pk(dst, *read_arr::<32>(data, offset, oob_error)?),
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(always)]
fn read_arr<const N: usize>(
    data: &[u8],
    offset: usize,
    oob_error: BallistaError,
) -> RunResult<&[u8; N]> {
    offset
        .checked_add(N)
        .and_then(|end| data.get(offset..end))
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| oob_error.into())
}

/// `OP_CAPTURE_RETURN_DATA` in its own frame (isolates the 1 KiB syscall buffer from `dispatch`).
#[inline(never)]
fn exec_capture_return_data<'data>(
    program: &ProgramView<'_>,
    accounts: &'data [AccountView],
    dst: u8,
    expected_prog: u8,
    row_base: Option<usize>,
    regs: &mut Regs<'_, 'data>,
    scratch: &mut Scratch<'data>,
) -> RunResult<()> {
    let expected_addr: &[u8; 32] = if expected_prog == NO_INDEX {
        scratch
            .last_invoked
            .ok_or(BallistaError::MissingReturnData)?
            .as_array()
    } else {
        resolve_account(program, accounts, expected_prog, row_base)?
            .address()
            .as_array()
    };

    let mut buffer = [0u8; MAX_RETURN_DATA_LEN];
    let mut program_id = [0u8; 32];
    let size = fetch_return_data(&mut buffer, &mut program_id);
    if size == 0 {
        return Err(BallistaError::MissingReturnData.into());
    }
    if !pubkey_eq(&program_id, expected_addr) {
        return Err(BallistaError::ReturnDataMismatch.into());
    }
    let actual = size.min(MAX_RETURN_DATA_LEN);
    let buf_idx = u16::try_from(scratch.return_bufs.len())
        .map_err(|_| BallistaError::InvalidTemplateProgram)?;
    scratch
        .return_bufs
        .push(buffer[..actual].to_vec().into_boxed_slice());
    regs.set_bytes(
        dst,
        BytesSlice::Captured {
            buf_idx,
            start: 0,
            len: actual as u16,
        },
    )
}

#[inline(always)]
fn fetch_return_data(buffer: &mut [u8; MAX_RETURN_DATA_LEN], program_id: &mut [u8; 32]) -> usize {
    #[cfg(target_os = "solana")]
    // SAFETY: `buffer` is valid for `MAX_RETURN_DATA_LEN` writable bytes and `program_id` for 32B.
    {
        let size = unsafe {
            pinocchio::syscalls::sol_get_return_data(
                buffer.as_mut_ptr(),
                buffer.len() as u64,
                program_id.as_mut_ptr(),
            )
        };
        size as usize
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = (buffer, program_id);
        0
    }
}

#[inline(never)]
fn exec_sha256<'data>(
    program: &ProgramView<'data>,
    dst_pk: u8,
    seg_len: u8,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
    scratch: &mut Scratch<'data>,
) -> RunResult<()> {
    let seg_len = seg_len as usize;
    if seg_len == 0 || seg_len > MAX_SHA256_SEGMENTS {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let (s0, s1, _, _) = unpack_b4(w1);
    let seg_start = u16::from_le_bytes([s0, s1]) as usize;
    let seg_end = seg_start
        .checked_add(seg_len)
        .ok_or(BallistaError::InvalidTemplateProgram)?;
    let segments = program
        .data_segments
        .get(seg_start..seg_end)
        .ok_or(BallistaError::InvalidTemplateProgram)?;

    let Scratch {
        output,
        return_bufs,
        ..
    } = scratch;
    if output.capacity() == 0 {
        output.reserve_exact(MAX_RETURN_DATA_LEN);
    }
    output.clear();
    for seg in segments {
        encode_segment(program, regs, return_bufs, seg, output)?;
    }
    if output.len() > MAX_RETURN_DATA_LEN {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let digest = sha256(output);
    regs.set_pk(dst_pk, digest)
}

#[inline(never)]
fn exec_verify_merkle<'data>(
    w0: u32,
    w1: u32,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    let (_, flags, dst_w64, leaf_pk) = unpack_b4(w0);
    let (root_pk, proof_bytes, _, _) = unpack_b4(w1);
    if (flags & !MERKLE_FLAGS_MASK) != 0 {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let mut h = regs.get_pk(leaf_pk)?;
    let root = regs.get_pk(root_pk)?;
    let proof_ref = regs.get_bytes(proof_bytes)?;
    let proof = proof_ref.as_slice(return_bufs)?;

    if (flags & MERKLE_FLAG_POSITIONAL) == 0 {
        // SORTED_PAIR: N × 32B, 0 <= N <= 32.
        if !proof.len().is_multiple_of(32) || proof.len() / 32 > MAX_MERKLE_DEPTH {
            return regs.set_w64(dst_w64, 0);
        }
        for sib in proof.chunks_exact(32) {
            h = if h.as_slice() <= sib {
                sha256_pair(&h, sib)
            } else {
                sha256_pair(sib, &h)
            };
        }
    } else {
        // POSITIONAL: N × 33B, 0 <= N <= 31; [side: u8, sib: [u8; 32]].
        if !proof.len().is_multiple_of(33) || proof.len() / 33 > 31 {
            return regs.set_w64(dst_w64, 0);
        }
        for entry in proof.chunks_exact(33) {
            let side = entry[0];
            let sib = &entry[1..33];
            match side {
                0 => h = sha256_pair(sib, &h),
                1 => h = sha256_pair(&h, sib),
                _ => return regs.set_w64(dst_w64, 0),
            }
        }
    }

    regs.set_w64(dst_w64, u64::from(pubkey_eq(&h, &root)))
}

const _: () = {
    assert!(MAX_PDA_SEEDS < pda::MAX_SEEDS);
};

struct PreimageSink<'a, const N: usize> {
    buf: &'a mut [u8; N],
    pos: usize,
}

impl<const N: usize> ByteSink for PreimageSink<'_, N> {
    #[cfg_attr(feature = "spec-api", inline(never))]
    #[cfg_attr(not(feature = "spec-api"), inline(always))]
    fn push_bytes(&mut self, bytes: &[u8]) -> RunResult<()> {
        let len = bytes.len();
        if len > pda::MAX_SEED_LEN {
            return Err(BallistaError::InvalidPdaDerivation.into());
        }
        let start = self.pos;
        let end = start.wrapping_add(len);
        if end > N - pda::PREIMAGE_SUFFIX_LEN {
            return Err(BallistaError::InvalidPdaDerivation.into());
        }
        if let Some(dst) = self.buf.get_mut(start..end) {
            dst.copy_from_slice(bytes);
        } else {
            return Err(BallistaError::InvalidPdaDerivation.into());
        }
        self.pos = end;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn exec_pda<'data>(
    program: &ProgramView<'data>,
    accounts: &'data [AccountView],
    create_with_bump: bool,
    dst_pk: u8,
    prog_acct: u8,
    w1: u32,
    row_base: Option<usize>,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    let program_account = resolve_account(program, accounts, prog_acct, row_base)?;
    let (s0, s1, seg_len, bump_reg) = unpack_b4(w1);
    let seg_start = u16::from_le_bytes([s0, s1]) as usize;
    let seg_len = seg_len as usize;
    if seg_len == 0 || seg_len > MAX_PDA_SEEDS {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let seg_end = seg_start
        .checked_add(seg_len)
        .ok_or(BallistaError::InvalidTemplateProgram)?;
    let segments = program
        .data_segments
        .get(seg_start..seg_end)
        .ok_or(BallistaError::InvalidTemplateProgram)?;

    if seg_len <= 3 {
        exec_pda_with::<{ pda::preimage_capacity(3 * 32) }>(
            program,
            program_account.address(),
            segments,
            create_with_bump,
            dst_pk,
            bump_reg,
            regs,
            return_bufs,
        )
    } else {
        exec_pda_large(
            program,
            program_account.address(),
            segments,
            create_with_bump,
            dst_pk,
            bump_reg,
            regs,
            return_bufs,
        )
    }
}

#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
fn exec_pda_large<'data>(
    program: &ProgramView<'data>,
    program_id: &Address,
    segments: &[DataSegment],
    create_with_bump: bool,
    dst_pk: u8,
    bump_reg: u8,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    exec_pda_with::<{ pda::GENERAL_PREIMAGE_LEN }>(
        program,
        program_id,
        segments,
        create_with_bump,
        dst_pk,
        bump_reg,
        regs,
        return_bufs,
    )
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn exec_pda_with<'data, const N: usize>(
    program: &ProgramView<'data>,
    program_id: &Address,
    segments: &[DataSegment],
    create_with_bump: bool,
    dst_pk: u8,
    bump_reg: u8,
    regs: &mut Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
) -> RunResult<()> {
    let mut buf = [0u8; N];
    let bump_at = {
        let mut sink = PreimageSink {
            buf: &mut buf,
            pos: 0,
        };
        for seg in segments {
            encode_segment(program, regs, return_bufs, seg, &mut sink)?;
        }
        sink.pos
    };

    let bump = if create_with_bump {
        u8::try_from(regs.get_w64(bump_reg)?).map_err(|_| BallistaError::InvalidPdaDerivation)?
    } else {
        u8::MAX
    };
    let end = bump_at.wrapping_add(pda::PREIMAGE_SUFFIX_LEN);
    let Some(tail) = buf.get_mut(bump_at..end) else {
        return Err(BallistaError::InvalidPdaDerivation.into());
    };
    tail[0] = bump;
    tail[1..33].copy_from_slice(program_id.as_array());
    tail[33..54].copy_from_slice(pda::PDA_MARKER);

    let Some(preimage) = buf.get_mut(..end) else {
        return Err(BallistaError::InvalidPdaDerivation.into());
    };
    let mut derived = [0u8; 32];
    let ok = if create_with_bump {
        pda::create_from_preimage(preimage, &mut derived)
    } else {
        pda::find_from_preimage(preimage, bump_at, &mut derived).is_some()
    };
    if !ok {
        return Err(BallistaError::InvalidPdaDerivation.into());
    }
    regs.set_pk(dst_pk, derived)
}

#[cold]
#[inline(never)]
fn exec_output<'data>(
    program: &ProgramView<'data>,
    is_emit: bool,
    seg_len: u8,
    w1: u32,
    origin: RunOrigin<'data>,
    regs: &Regs<'_, 'data>,
    scratch: &mut Scratch<'data>,
) -> RunResult<()> {
    let seg_len = seg_len as usize;
    if seg_len == 0 || seg_len > MAX_OUTPUT_SEGMENTS {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    let (s0, s1, _, _) = unpack_b4(w1);
    let seg_start = u16::from_le_bytes([s0, s1]) as usize;
    let seg_end = seg_start
        .checked_add(seg_len)
        .ok_or(BallistaError::InvalidTemplateProgram)?;
    let segments = program
        .data_segments
        .get(seg_start..seg_end)
        .ok_or(BallistaError::InvalidTemplateProgram)?;

    let Scratch {
        output,
        return_bufs,
        ..
    } = scratch;
    if output.capacity() == 0 {
        output.reserve_exact(MAX_RETURN_DATA_LEN);
    }
    output.clear();
    for seg in segments {
        encode_segment(program, regs, return_bufs, seg, output)?;
    }
    if output.len() > MAX_RETURN_DATA_LEN {
        return Err(BallistaError::InvalidTemplateProgram.into());
    }
    if is_emit {
        match origin {
            RunOrigin::Stored { address, .. } => emit_two_slices(address.as_ref(), output),
            RunOrigin::Inline => emit_two_slices(&INLINE_EMIT_ORIGIN, output),
            RunOrigin::Grant(g) => {
                let mut origin_buf = [0u8; GRANT_EMIT_ORIGIN_LEN];
                origin_buf[..32].copy_from_slice(g.template.as_ref());
                origin_buf[32..64].copy_from_slice(g.grant.as_ref());
                emit_two_slices(&origin_buf, output);
            }
        }
    } else {
        pinocchio::cpi::set_return_data(output);
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn is_writable_cpi_target_allowed_origin(
    addr: &[u8; 32],
    origin: &RunOrigin<'_>,
    strict_ro_mask: u64,
    accounts: &[AccountView],
) -> bool {
    check_writable_vault_cpi_target_masked(
        addr,
        true,
        origin.template_guard_bytes(),
        origin.grant_guard_bytes(),
        strict_ro_mask,
        |idx| accounts.get(idx).map(|ro| ro.address().as_array()),
    )
}

#[cfg(test)]
fn is_writable_cpi_target_allowed(
    addr: &[u8; 32],
    template_addr: Option<&[u8; 32]>,
    grant_addr: Option<&[u8; 32]>,
    strict_ro_mask: u64,
    accounts: &[AccountView],
) -> bool {
    let tpl_addr = template_addr.map(|b| Address::new_from_array(*b));
    let grt_addr = grant_addr.map(|b| Address::new_from_array(*b));
    let zero_addr = Address::new_from_array([0u8; 32]);
    let grant_origin = grt_addr.as_ref().map(|g| GrantOrigin {
        template: tpl_addr.as_ref().unwrap_or(&zero_addr),
        template_writable: tpl_addr.is_some(),
        grant: g,
        vault: &zero_addr,
    });
    let origin = match (&grant_origin, &tpl_addr) {
        (Some(g), _) => RunOrigin::Grant(g),
        (None, Some(t)) => RunOrigin::Stored {
            address: t,
            writable: true,
        },
        (None, None) => RunOrigin::Inline,
    };
    is_writable_cpi_target_allowed_origin(addr, &origin, strict_ro_mask, accounts)
}

/// Encodes CPI instruction data segments into `machine.scratch.data` (5 scalar regs, 0 stack args).
#[inline(never)]
fn encode_cpi_data<'data>(
    machine: &mut Machine<'_, 'data>,
    segments: &[DataSegment],
    max_data_len: usize,
) -> RunResult<()> {
    let Machine {
        program,
        regs,
        scratch,
        ..
    } = machine;
    let Scratch {
        data, return_bufs, ..
    } = scratch;
    data.clear();
    for segment in segments {
        encode_segment(program, regs, return_bufs, segment, data)?;
    }
    if data.len() > max_data_len || data.len() > MAX_CPI_DATA_LEN {
        return Err(BallistaError::CpiDataTooLarge.into());
    }
    Ok(())
}

/// Lean cached-loop CPI path for standard `OP_INVOKE` (`signers = &[]`): zero `Vec::reserve`,
/// zero group/authorization/segment-encoding code in its frame so SBF register pressure stays
/// minimal on repeated batch invocations.
#[inline(never)]
fn invoke_cpi_reused<'data>(machine: &mut Machine<'_, 'data>) -> RunResult<()> {
    crate::profile::setup_begin();
    let row_base = machine.row_opt();
    let Some(call) = machine.scratch.built_call else {
        return Err(BallistaError::InvalidTemplateProgram.into());
    };
    rebind_row_accounts(
        machine.program,
        machine.accounts,
        call.records,
        row_base,
        &machine.origin,
        machine.scratch,
    )?;
    if !machine.scratch.data_invariant {
        encode_cpi_data(machine, call.segments, call.max_data_len)?;
    }
    let program_account = match call.program {
        Some(account) => account,
        None => resolve_account(
            machine.program,
            machine.accounts,
            call.program_account,
            row_base,
        )?,
    };
    let instruction = InstructionView {
        program_id: program_account.address(),
        accounts: machine.scratch.metas.as_slice(),
        data: machine.scratch.data.as_slice(),
    };
    crate::profile::setup_end();
    crate::profile::cpi_begin();
    let invoked = dispatch_invoke(&instruction, machine.scratch.views.as_slice());
    crate::profile::cpi_end();
    invoked?;
    machine.scratch.last_invoked = Some(program_account.address());
    Ok(())
}

/// Cached-loop CPI path for `OP_INVOKE_VAULT_SIGNED` (signs strictly with active vault seeds).
#[inline(never)]
fn invoke_cpi_reused_vault<'data>(machine: &mut Machine<'_, 'data>) -> RunResult<()> {
    crate::profile::setup_begin();
    let row_base = machine.row_opt();
    if machine.grant.is_none() {
        return Err(BallistaError::GrantRequired.into());
    }
    let Some(call) = machine.scratch.built_call else {
        return Err(BallistaError::InvalidTemplateProgram.into());
    };
    rebind_row_accounts(
        machine.program,
        machine.accounts,
        call.records,
        row_base,
        &machine.origin,
        machine.scratch,
    )?;
    if !machine.scratch.data_invariant {
        encode_cpi_data(machine, call.segments, call.max_data_len)?;
    }
    let program_account = match call.program {
        Some(account) => account,
        None => resolve_account(
            machine.program,
            machine.accounts,
            call.program_account,
            row_base,
        )?,
    };
    let instruction = InstructionView {
        program_id: program_account.address(),
        accounts: machine.scratch.metas.as_slice(),
        data: machine.scratch.data.as_slice(),
    };
    let grant_ctx = machine
        .grant
        .as_deref()
        .ok_or(BallistaError::GrantRequired)?;
    crate::profile::setup_end();
    crate::profile::cpi_begin();
    let invoked = invoke_with_vault_signer(&instruction, machine.scratch.views.as_slice(), grant_ctx);
    crate::profile::cpi_end();
    invoked?;
    machine.scratch.last_invoked = Some(program_account.address());
    Ok(())
}

#[inline(never)]
fn invoke_cpi_build<'data, const VAULT_SIGNED: bool>(
    machine: &mut Machine<'_, 'data>,
    cpi_index: usize,
) -> RunResult<()> {
    crate::profile::setup_begin();
    let row_base = machine.row_opt();
    let (records, segments, max_data_len, program_reference, cacheable) = {
        let Machine {
            program,
            accounts,
            scratch,
            origin,
            grant,
            ..
        } = machine;
        let active_vault = if VAULT_SIGNED {
            Some(&grant.as_deref().ok_or(BallistaError::GrantRequired)?.vault_addr)
        } else {
            None
        };
        let strict_ro_mask = scratch.strict_ro_mask;
        let check_writable = scratch.check_writable;
        let cacheable =
            scratch.cache_cpi_vault == VAULT_SIGNED && scratch.cache_cpi == Some(cpi_index);

        let descriptor = program
            .cpis
            .get(cpi_index)
            .ok_or(BallistaError::InvalidTemplateProgram)?;
        let account_len = descriptor.account_len as usize;
        if account_len > MAX_CPI_ACCOUNTS {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }
        let account_end = descriptor
            .account_start()
            .checked_add(account_len)
            .ok_or(BallistaError::InvalidTemplateProgram)?;
        let records = program
            .cpi_accounts
            .get(descriptor.account_start()..account_end)
            .ok_or(BallistaError::InvalidTemplateProgram)?;
        let segment_end = descriptor
            .segment_start()
            .checked_add(descriptor.segment_len as usize)
            .ok_or(BallistaError::InvalidTemplateProgram)?;
        let segments = program
            .data_segments
            .get(descriptor.segment_start()..segment_end)
            .ok_or(BallistaError::InvalidTemplateProgram)?;

        scratch.built = false;
        scratch.metas.clear();
        scratch.views.clear();

        if scratch.metas.capacity() < account_len {
            scratch.metas.reserve(account_len);
            scratch.views.reserve(account_len);
        }
        let fixed_count = program.header.fixed_account_count();
        let stride = program.header.batch_stride();
        let mut has_vault_signer = false;
        for record in records {
            let (acct_idx, constraint_idx) = if (record.account & ITERATION_ACCOUNT_BIT) == 0 {
                let idx = record.account as usize;
                if idx >= fixed_count {
                    return Err(BallistaError::InvalidRuntimeAccount.into());
                }
                (idx, idx)
            } else {
                let base = row_base.ok_or(BallistaError::InvalidRuntimeAccount)?;
                let off = (record.account & !ITERATION_ACCOUNT_BIT) as usize;
                if off >= stride {
                    return Err(BallistaError::InvalidRuntimeAccount.into());
                }
                (base.wrapping_add(off), fixed_count.wrapping_add(off))
            };
            let account = accounts
                .get(acct_idx)
                .ok_or(BallistaError::InvalidRuntimeAccount)?;
            let constraint = program
                .accounts
                .get(constraint_idx)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            let dyn_w = (record.flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;
            let auth = authorize_cpi_account_flags_ex(
                constraint.flags,
                record.flags,
                if dyn_w { account.is_writable() } else { false },
                VAULT_SIGNED,
            )
            .map_err(|_| BallistaError::InvalidTemplateProgram)?;
            if VAULT_SIGNED {
                authorize_vault_cpi_signer(
                    account.address().as_array(),
                    record.flags,
                    active_vault,
                )
                .map_err(|_| BallistaError::InvalidVaultAccount)?;
                if (record.flags & ACCOUNT_VAULT_SIGNER) != 0 {
                    has_vault_signer = true;
                }
            }
            if auth.is_writable
                && check_writable
                && !is_writable_cpi_target_allowed_origin(
                    account.address().as_array(),
                    origin,
                    strict_ro_mask,
                    accounts,
                )
            {
                return Err(BallistaError::StrictReadonlyViolation.into());
            }
            scratch.metas.push(InstructionAccount::new(
                account.address(),
                auth.is_writable,
                auth.is_signer,
            ));
            scratch.views.push(account);
        }
        if VAULT_SIGNED && !has_vault_signer {
            return Err(BallistaError::InvalidTemplateProgram.into());
        }

        if let Some(group) = descriptor.account_group() {
            if group >= program.header.account_group_count() {
                return Err(BallistaError::InvalidTemplateProgram.into());
            }
            let (start, len) = scratch.groups[group];
            let total = account_len + len as usize;
            if total > MAX_CPI_ACCOUNTS {
                return Err(RunError::VmAt(
                    BallistaError::CpiAccountLimitExceeded,
                    clamp(total),
                ));
            }
            let range = start as usize..start as usize + len as usize;
            let group_accounts = accounts
                .get(range)
                .ok_or(BallistaError::InvalidRuntimeAccount)?;
            for account in group_accounts {
                let is_w = account.is_writable();
                if is_w
                    && check_writable
                    && !is_writable_cpi_target_allowed_origin(
                        account.address().as_array(),
                        origin,
                        strict_ro_mask,
                        accounts,
                    )
                {
                    return Err(BallistaError::StrictReadonlyViolation.into());
                }
                scratch.metas.push(InstructionAccount::new(
                    account.address(),
                    is_w,
                    false,
                ));
                scratch.views.push(account);
            }
        }

        (
            records,
            segments,
            descriptor.max_data_len(),
            descriptor.program_account,
            cacheable,
        )
    };

    encode_cpi_data(machine, segments, max_data_len)?;

    let program_account = resolve_account(machine.program, machine.accounts, program_reference, row_base)?;
    if cacheable {
        machine.scratch.built = true;
        machine.scratch.built_call = Some(BuiltCall {
            records,
            segments,
            max_data_len,
            program_account: program_reference,
            program: (program_reference & ITERATION_ACCOUNT_BIT == 0).then_some(program_account),
        });
    }

    let instruction = InstructionView {
        program_id: program_account.address(),
        accounts: machine.scratch.metas.as_slice(),
        data: machine.scratch.data.as_slice(),
    };
    crate::profile::setup_end();
    crate::profile::cpi_begin();
    let invoked = if VAULT_SIGNED {
        let ctx = machine
            .grant
            .as_deref()
            .ok_or(BallistaError::GrantRequired)?;
        invoke_with_vault_signer(&instruction, machine.scratch.views.as_slice(), ctx)
    } else {
        dispatch_invoke(&instruction, machine.scratch.views.as_slice())
    };
    crate::profile::cpi_end();
    invoked?;
    machine.scratch.last_invoked = Some(program_account.address());
    Ok(())
}

/// Out-of-line vault-signed CPI helper so `[Seed; 5]` stays off `invoke_cpi_build`'s stack frame.
#[inline(never)]
fn invoke_with_vault_signer(
    instruction: &InstructionView,
    views: &[&AccountView],
    grant_ctx: &GrantExecContext<'_>,
) -> ProgramResult {
    let seeds = [
        Seed::from(VAULT_SEED),
        Seed::from(grant_ctx.owner.as_ref()),
        Seed::from(grant_ctx.policy_template.as_ref()),
        Seed::from(grant_ctx.salt_le.as_ref()),
        Seed::from(grant_ctx.vault_bump.as_ref()),
    ];
    let signer = Signer::from(seeds.as_slice());
    dispatch_invoke_signed(instruction, views, &[signer])
}

/// Tiered stack trampolines (`<8>`, `<16>`, `<32>`, `<64>`) pulling 95% of CPIs away from the
/// 4 KiB SBF stack cliff. Standard `OP_INVOKE` NEVER passes PDA signer seeds (`&[]`).
#[cfg_attr(feature = "spec-api", inline(never))]
#[cfg_attr(not(feature = "spec-api"), inline(always))]
pub fn dispatch_invoke(instruction: &InstructionView, views: &[&AccountView]) -> ProgramResult {
    match instruction.accounts.len() {
        0..=8 => invoke_bounded::<8>(instruction, views),
        9..=16 => invoke_bounded::<16>(instruction, views),
        17..=32 => invoke_bounded::<32>(instruction, views),
        33..=MAX_CPI_ACCOUNTS => invoke_bounded::<MAX_CPI_ACCOUNTS>(instruction, views),
        _ => Err(ProgramError::InvalidArgument),
    }
}

/// Tiered stack trampolines (`<8>`, `<16>`, `<32>`, `<64>`) with explicit PDA `signers`.
/// Used by `OP_INVOKE_VAULT_SIGNED` and `VaultOwnerInvoke` with `PolicyVault` seeds only.
#[cfg_attr(feature = "spec-api", inline(never))]
#[cfg_attr(not(feature = "spec-api"), inline(always))]
pub fn dispatch_invoke_signed(
    instruction: &InstructionView,
    views: &[&AccountView],
    signers: &[Signer],
) -> ProgramResult {
    match instruction.accounts.len() {
        0..=8 => invoke_bounded_signed::<8>(instruction, views, signers),
        9..=16 => invoke_bounded_signed::<16>(instruction, views, signers),
        17..=32 => invoke_bounded_signed::<32>(instruction, views, signers),
        33..=MAX_CPI_ACCOUNTS => {
            invoke_bounded_signed::<MAX_CPI_ACCOUNTS>(instruction, views, signers)
        }
        _ => Err(ProgramError::InvalidArgument),
    }
}

#[inline(never)]
fn invoke_bounded<const N: usize>(
    instruction: &InstructionView,
    views: &[&AccountView],
) -> ProgramResult {
    let count = instruction.accounts.len();
    if count > N {
        return Err(ProgramError::InvalidArgument);
    }
    if views.len() < count {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let mut infos = [const { MaybeUninit::<CpiAccount>::uninit() }; N];
    for ((info, meta), view) in infos.iter_mut().zip(instruction.accounts).zip(views) {
        if meta.is_writable {
            view.check_borrow_mut()?;
        }
        CpiAccount::init_from_account_view(view, info);
    }
    // SAFETY: the loop initialized `0..count` (`count <= N`), no writable account is borrowed,
    // and standard `OP_INVOKE` NEVER passes PDA signer seeds (`&[]`).
    unsafe {
        invoke_signed_unchecked(
            instruction,
            core::slice::from_raw_parts(infos.as_ptr().cast::<CpiAccount>(), count),
            &[],
        );
    }
    Ok(())
}

#[inline(never)]
fn invoke_bounded_signed<const N: usize>(
    instruction: &InstructionView,
    views: &[&AccountView],
    signers: &[Signer],
) -> ProgramResult {
    let count = instruction.accounts.len();
    if count > N {
        return Err(ProgramError::InvalidArgument);
    }
    if views.len() < count {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let mut infos = [const { MaybeUninit::<CpiAccount>::uninit() }; N];
    for ((info, meta), view) in infos.iter_mut().zip(instruction.accounts).zip(views) {
        if meta.is_writable {
            view.check_borrow_mut()?;
        }
        CpiAccount::init_from_account_view(view, info);
    }
    // SAFETY: the loop initialized `0..count` (`count <= N`), no writable account is borrowed,
    // and `signers` carries `PolicyVault` seeds for `OP_INVOKE_VAULT_SIGNED` / `VaultOwnerInvoke`.
    unsafe {
        invoke_signed_unchecked(
            instruction,
            core::slice::from_raw_parts(infos.as_ptr().cast::<CpiAccount>(), count),
            signers,
        );
    }
    Ok(())
}

/// Rebinds row-account slots on a cached single-CPI loop iteration, refreshing
/// `ACCOUNT_DYNAMIC_WRITABLE` flags and enforcing `template` / `grant` / `STRICT_READONLY`
/// protection ONLY on newly rebound writable row slots (fixed & group slots were validated on
/// pass 0).
#[inline(always)]
fn rebind_row_accounts<'data>(
    program: &ProgramView<'data>,
    accounts: &'data [AccountView],
    records: &[CpiAccountRecord],
    row_base: Option<usize>,
    origin: &RunOrigin<'data>,
    scratch: &mut Scratch<'data>,
) -> RunResult<()> {
    let strict_ro_mask = scratch.strict_ro_mask;
    let check_writable = scratch.check_writable;
    let metas = scratch.metas.as_mut_slice();
    let views = scratch.views.as_mut_slice();
    for (i, record) in records.iter().enumerate() {
        if (record.account & ITERATION_ACCOUNT_BIT) == 0 {
            continue;
        }
        let account = resolve_account(program, accounts, record.account, row_base)?;
        let Some(meta) = metas.get_mut(i) else {
            return Err(BallistaError::InvalidTemplateProgram.into());
        };
        let Some(view) = views.get_mut(i) else {
            return Err(BallistaError::InvalidTemplateProgram.into());
        };
        if (record.flags & ACCOUNT_DYNAMIC_WRITABLE) != 0 {
            meta.is_writable = account.is_writable();
        }
        if meta.is_writable
            && check_writable
            && !is_writable_cpi_target_allowed_origin(
                account.address().as_array(),
                origin,
                strict_ro_mask,
                accounts,
            )
        {
            return Err(BallistaError::StrictReadonlyViolation.into());
        }
        meta.address = account.address();
        *view = account;
    }
    Ok(())
}

#[inline(never)]
fn setup_loop_cache(program: &ProgramView<'_>, body: &[[u8; 4]], scratch: &mut Scratch<'_>) {
    let (cache_entry, data_invariant) = loop_cache_plan(program, body);
    match cache_entry {
        Some((cpi_idx, is_vault)) => {
            scratch.cache_cpi = Some(cpi_idx);
            scratch.cache_cpi_vault = is_vault;
        }
        None => {
            scratch.cache_cpi = None;
            scratch.cache_cpi_vault = false;
        }
    }
    scratch.data_invariant = data_invariant;
    scratch.built = false;
    scratch.built_call = None;
}

#[inline(always)]
fn finish_loop(scratch: &mut Scratch<'_>) {
    scratch.cache_cpi = None;
    scratch.cache_cpi_vault = false;
    scratch.built = false;
    scratch.data_invariant = false;
    scratch.built_call = None;
}

#[derive(Default)]
struct WrittenRegs {
    w64: u64,
    w128: u32,
    pk: u32,
    bytes: u32,
}

impl WrittenRegs {
    fn mark(&mut self, bank: u8, reg: u8) {
        match bank {
            BANK_W64 if (reg as usize) < MAX_REGS_W64 => self.w64 |= 1u64 << reg,
            BANK_W128 if (reg as usize) < MAX_REGS_W128 => self.w128 |= 1u32 << reg,
            BANK_PK if (reg as usize) < MAX_REGS_PK => self.pk |= 1u32 << reg,
            BANK_BYTES if (reg as usize) < MAX_REGS_BYTES => self.bytes |= 1u32 << reg,
            _ => {}
        }
    }

    fn is_written(&self, bank: u8, reg: u8) -> bool {
        match bank {
            BANK_W64 => (reg as usize) >= MAX_REGS_W64 || (self.w64 & (1u64 << reg)) != 0,
            BANK_W128 => (reg as usize) >= MAX_REGS_W128 || (self.w128 & (1u32 << reg)) != 0,
            BANK_PK => (reg as usize) >= MAX_REGS_PK || (self.pk & (1u32 << reg)) != 0,
            BANK_BYTES => (reg as usize) >= MAX_REGS_BYTES || (self.bytes & (1u32 << reg)) != 0,
            _ => true,
        }
    }
}

fn loop_cache_plan(program: &ProgramView<'_>, body: &[[u8; 4]]) -> (Option<(usize, bool)>, bool) {
    let mut only_cpi: Option<(usize, bool)> = None;
    let mut written = WrittenRegs::default();
    let mut pc = 0usize;

    while pc < body.len() {
        let w0 = u32::from_le_bytes(body[pc]);
        let Some(word_len) = instruction_word_len(w0) else {
            return (None, false);
        };
        let (op, f1, f2, _) = unpack_b4(w0);
        let (_, dst_r3, _, _, sub_r3) = unpack_r3(w0);

        match op {
            OP_INVOKE | OP_INVOKE_VAULT_SIGNED => {
                let idx = f1 as usize;
                let is_vault = op == OP_INVOKE_VAULT_SIGNED;
                match only_cpi {
                    None => only_cpi = Some((idx, is_vault)),
                    Some((prev, prev_vault)) if prev == idx && prev_vault == is_vault => {}
                    Some(_) => return (None, false),
                }
            }
            OP_LOAD_INPUT => {
                if let Some(desc) = program.input_descriptor(f2, true) {
                    if let Some(ty) = input_type_reg_type(desc.input_type) {
                        written.mark(ty.bank(), f1);
                    }
                }
            }
            OP_CONST => match f1 {
                CONST_BOOL | CONST_U64 | CONST_I64 => written.mark(BANK_W64, f2),
                CONST_PUBKEY => written.mark(BANK_PK, f2),
                CONST_U128 | CONST_I128 => written.mark(BANK_W128, f2),
                CONST_BYTES => written.mark(BANK_BYTES, f2),
                _ => {}
            },
            OP_MOVE | OP_SELECT => written.mark(f1, f2),
            OP_ALU_64 | OP_CMP_64 | OP_CMP_128 | OP_EQ_FIXED => written.mark(BANK_W64, dst_r3),
            OP_ALU_128 => {
                let alu_op = sub_r3 & ALU_SUB_MASK;
                let bank = match alu_op {
                    ALU128_CAST_U128_TO_U64
                    | ALU128_CAST_U128_TO_I64
                    | ALU128_CAST_I128_TO_I64
                    | ALU128_CAST_I128_TO_U64 => BANK_W64,
                    _ => BANK_W128,
                };
                written.mark(bank, dst_r3);
            }
            OP_MUL_DIV => {
                let bank = if (f1 & MUL_DIV_FLAG_IS_U128) != 0 {
                    BANK_W128
                } else {
                    BANK_W64
                };
                written.mark(bank, f2);
            }
            OP_POW10 => {
                let bank = if f1 == POW10_FLAG_U64 {
                    BANK_W64
                } else {
                    BANK_W128
                };
                written.mark(bank, f2);
            }
            OP_SIGNED_DELTA => {
                let bank = if sub_r3 == DELTA_U64_TO_I64 {
                    BANK_W64
                } else {
                    BANK_W128
                };
                written.mark(bank, dst_r3);
            }
            OP_ACCOUNT_META => {
                let bank = match f1 {
                    META_KEY | META_OWNER | META_GRANT_OWNER | META_GRANT_DELEGATE
                    | META_GRANT_CALLER => BANK_PK,
                    _ => BANK_W64,
                };
                written.mark(bank, f2);
            }
            OP_READ_ACCOUNT | OP_READ_BYTES | OP_IX_READ | OP_READ_BOUND_PARAM => {
                let kind = f1 & READ_KIND_MASK;
                let bank = match kind {
                    READ_BYTES => BANK_BYTES,
                    READ_PUBKEY => BANK_PK,
                    READ_U128 | READ_I128 => BANK_W128,
                    _ => BANK_W64,
                };
                written.mark(bank, f2);
            }
            OP_READ_GRANT_STATE => {
                let bank = match f1 {
                    READ_PUBKEY => BANK_PK,
                    READ_U128 | READ_I128 => BANK_W128,
                    _ => BANK_W64,
                };
                written.mark(bank, f2);
            }
            OP_SLICE_BYTES => written.mark(BANK_BYTES, f2),
            OP_BYTES_LEN => written.mark(BANK_W64, f1),
            OP_CAPTURE_RETURN_DATA => written.mark(BANK_BYTES, f1),
            OP_SHA256 => written.mark(BANK_PK, f1),
            OP_VERIFY_MERKLE => written.mark(BANK_W64, f2),
            OP_DERIVE_PDA | OP_CREATE_PDA => written.mark(BANK_PK, f2),
            OP_CLOCK | OP_DUTCH_BOUNTY => written.mark(BANK_W64, f2),
            OP_IX_META => {
                let bank = match f1 {
                    IX_META_PROGRAM | IX_META_ACCT_KEY => BANK_PK,
                    _ => BANK_W64,
                };
                written.mark(bank, f2);
            }
            _ => {}
        }
        pc = pc.wrapping_add(word_len);
    }

    let Some((cpi_idx, is_vault)) = only_cpi else {
        return (None, false);
    };
    let invariant = program.cpis.get(cpi_idx).is_some_and(|desc| {
        let Some(end) = desc.segment_start().checked_add(desc.segment_len as usize) else {
            return false;
        };
        let Some(segs) = program.data_segments.get(desc.segment_start()..end) else {
            return false;
        };
        segs.iter().all(|seg| {
            if seg.kind == DATA_LITERAL {
                true
            } else if let Some((ty, _)) = data_segment_reg_spec(seg.kind) {
                !written.is_written(ty.bank(), seg.register)
            } else {
                false
            }
        })
    });
    (Some((cpi_idx, is_vault)), invariant)
}

/// Destination for encoded segment bytes (`Vec<u8>`, bounded PDA seed sink, or `FixedSink`).
/// Zero `OutputSink` LLVM workaround needed.
pub trait ByteSink {
    fn push_bytes(&mut self, bytes: &[u8]) -> RunResult<()>;
}

impl ByteSink for Vec<u8> {
    #[cfg_attr(feature = "spec-api", inline(never))]
    #[cfg_attr(not(feature = "spec-api"), inline(always))]
    fn push_bytes(&mut self, bytes: &[u8]) -> RunResult<()> {
        self.extend_from_slice(bytes);
        Ok(())
    }
}

#[cfg(feature = "spec-api")]
pub struct FixedSink<'buffer> {
    buffer: &'buffer mut [u8],
    pub len: usize,
}

#[cfg(feature = "spec-api")]
impl<'buffer> FixedSink<'buffer> {
    #[inline(always)]
    pub fn new(buffer: &'buffer mut [u8]) -> Self {
        Self { buffer, len: 0 }
    }
}

#[cfg(feature = "spec-api")]
impl ByteSink for FixedSink<'_> {
    #[cfg_attr(feature = "spec-api", inline(never))]
    fn push_bytes(&mut self, bytes: &[u8]) -> RunResult<()> {
        let end = self
            .len
            .checked_add(bytes.len())
            .filter(|end| *end <= self.buffer.len())
            .ok_or(BallistaError::InvalidPdaDerivation)?;
        self.buffer[self.len..end].copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

/// Encodes one `DataSegment` (`DATA_LITERAL` or `DATA_REG_*`) into `sink`.
#[inline(always)]
pub fn encode_segment<'data, S: ByteSink>(
    program: &ProgramView<'data>,
    regs: &Regs<'_, 'data>,
    return_bufs: &[Box<[u8]>],
    segment: &DataSegment,
    sink: &mut S,
) -> RunResult<()> {
    match segment.kind {
        DATA_LITERAL => {
            let end = segment
                .offset()
                .checked_add(segment.len())
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            let bytes = program
                .blob
                .get(segment.offset()..end)
                .ok_or(BallistaError::InvalidTemplateProgram)?;
            sink.push_bytes(bytes)
        }
        DATA_REG_U8 => {
            let v = u8::try_from(regs.get_w64(segment.register)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            sink.push_bytes(&[v])
        }
        DATA_REG_U16 => {
            let v = u16::try_from(regs.get_w64(segment.register)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            sink.push_bytes(&v.to_le_bytes())
        }
        DATA_REG_U32 => {
            let v = u32::try_from(regs.get_w64(segment.register)?)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            sink.push_bytes(&v.to_le_bytes())
        }
        DATA_REG_I32 => {
            let v = i32::try_from(regs.get_w64(segment.register)? as i64)
                .map_err(|_| BallistaError::ArithmeticOverflow)?;
            sink.push_bytes(&v.to_le_bytes())
        }
        DATA_REG_U64 | DATA_REG_I64 => {
            let v = regs.get_w64(segment.register)?;
            sink.push_bytes(&v.to_le_bytes())
        }
        DATA_REG_U128 | DATA_REG_I128 => {
            let v = regs.get_w128(segment.register)?;
            sink.push_bytes(&v.to_le_bytes())
        }
        DATA_REG_PUBKEY => {
            let pk = regs.get_pk(segment.register)?;
            sink.push_bytes(&pk)
        }
        DATA_REG_BOOL => {
            let flag = regs.get_w64(segment.register)? != 0;
            sink.push_bytes(&[u8::from(flag)])
        }
        DATA_REG_BYTES => {
            let b = regs.get_bytes(segment.register)?;
            sink.push_bytes(b.as_slice(return_bufs)?)
        }
        _ => Err(BallistaError::InvalidTemplateProgram.into()),
    }
}

#[inline(always)]
pub fn resolve_account<'data>(
    program: &ProgramView<'_>,
    accounts: &'data [AccountView],
    reference: u8,
    row_base: Option<usize>,
) -> RunResult<&'data AccountView> {
    resolve_account_with_index(program, accounts, reference, row_base).map(|(a, _)| a)
}

#[inline(always)]
fn resolve_account_with_index<'data>(
    program: &ProgramView<'_>,
    accounts: &'data [AccountView],
    reference: u8,
    row_base: Option<usize>,
) -> RunResult<(&'data AccountView, usize)> {
    let index = if (reference & ITERATION_ACCOUNT_BIT) == 0 {
        let idx = reference as usize;
        if idx >= program.header.fixed_account_count() {
            return Err(BallistaError::InvalidRuntimeAccount.into());
        }
        idx
    } else {
        let base = row_base.ok_or(BallistaError::InvalidRuntimeAccount)?;
        let offset = (reference & !ITERATION_ACCOUNT_BIT) as usize;
        if offset >= program.header.batch_stride() {
            return Err(BallistaError::InvalidRuntimeAccount.into());
        }
        base.wrapping_add(offset)
    };
    let account = accounts
        .get(index)
        .ok_or(BallistaError::InvalidRuntimeAccount)?;
    Ok((account, index))
}

#[cfg(test)]
pub(crate) mod tests_support {
    use pinocchio::{
        account::{RuntimeAccount, NOT_BORROWED},
        AccountView, Address,
    };

    /// Owned test `AccountView` backing buffer matching the SVM entrypoint memory layout.
    pub struct TestAccount {
        buffer: Vec<u64>,
    }

    impl TestAccount {
        pub fn new(
            address: [u8; 32],
            owner: [u8; 32],
            is_signer: bool,
            is_writable: bool,
            lamports: u64,
            data: &[u8],
        ) -> Self {
            Self::new_full(address, owner, is_signer, is_writable, false, lamports, data)
        }

        pub fn new_full(
            address: [u8; 32],
            owner: [u8; 32],
            is_signer: bool,
            is_writable: bool,
            executable: bool,
            lamports: u64,
            data: &[u8],
        ) -> Self {
            let header = core::mem::size_of::<RuntimeAccount>();
            let mut buffer = vec![0u64; (header + data.len()).div_ceil(8)];
            let account = RuntimeAccount {
                borrow_state: NOT_BORROWED,
                is_signer: u8::from(is_signer),
                is_writable: u8::from(is_writable),
                executable: u8::from(executable),
                padding: [0; 4],
                address: Address::new_from_array(address),
                owner: Address::new_from_array(owner),
                lamports,
                data_len: data.len() as u64,
            };
            // SAFETY: `buffer` is 8-byte aligned and sized for `RuntimeAccount` + `data`.
            unsafe {
                core::ptr::write(buffer.as_mut_ptr().cast::<RuntimeAccount>(), account);
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    buffer.as_mut_ptr().cast::<u8>().add(header),
                    data.len(),
                );
            }
            Self { buffer }
        }

        pub fn view(&mut self) -> AccountView {
            // SAFETY: `new_full` wrote a valid `RuntimeAccount` header followed by its data.
            unsafe { AccountView::new_unchecked(self.buffer.as_mut_ptr().cast()) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::TestAccount;
    use super::*;
    use ballista_common::template::{ProgramBuilder, Segment};

    fn verify_and_run(
        bytes: &[u8],
        run_flags: RunFlags,
        run_data: &[u8],
        accounts: &[AccountView],
        origin: RunOrigin<'_>,
    ) -> ProgramResult {
        let program = ProgramView::parse(bytes).expect("parse");
        program
            .verify(crate::ID.as_array(), TEMPLATE_FLAG_IMMUTABLE, Some(&crate::utils::hash::sha256_slice_list))
            .expect("verify");
        run(&program, run_flags, run_data, accounts, origin)
    }

    #[test]
    fn bev2_run_event_has_exact_48_byte_layout() {
        let tpl = Address::new_from_array([0x77; 32]);
        let stored = encode_event(
            4,
            7,
            0b10110,
            RunOrigin::Stored {
                address: &tpl,
                writable: false,
            },
        );
        assert_eq!(stored.len(), 48);
        assert_eq!(&stored[0..4], b"BEV2");
        assert_eq!(stored[4], 2);
        assert_eq!(stored[5], 0);
        assert_eq!(stored[6], 4);
        assert_eq!(stored[7], 7);
        assert_eq!(&stored[8..16], &0b10110u64.to_le_bytes());
        assert_eq!(&stored[16..48], &[0x77; 32]);

        let inline = encode_event(0, 1, 1, RunOrigin::Inline);
        assert_eq!(&inline[0..4], b"BEV2");
        assert_eq!(inline[5], 1);
        assert_eq!(&inline[16..48], &[0u8; 32]);

        let grant_addr = Address::new_from_array([0x55; 32]);
        let vault_addr = Address::new_from_array([0x66; 32]);
        let g_origin = GrantOrigin {
            template: &tpl,
            template_writable: false,
            grant: &grant_addr,
            vault: &vault_addr,
        };
        let grant_ev = encode_event(2, 3, 0b101, RunOrigin::Grant(&g_origin));
        assert_eq!(grant_ev.len(), 48);
        assert_eq!(&grant_ev[0..4], b"BEV2");
        assert_eq!(grant_ev[4], 2);
        assert_eq!(grant_ev[5], RUN_EVENT_ORIGIN_GRANT);
        assert_eq!(grant_ev[6], 2);
        assert_eq!(grant_ev[7], 3);
        assert_eq!(&grant_ev[8..16], &0b101u64.to_le_bytes());
        assert_eq!(&grant_ev[16..48], &[0x55; 32]);
    }

    #[test]
    fn streaming_inputs_decode_all_ten_types_and_trailer_split() {
        let mut b = ProgramBuilder::new();
        let _a0 = b.account(0, None, None, 0);
        let i_bool = b.input(INPUT_BOOL, 0);
        let i_u8 = b.input(INPUT_U8, 0);
        let i_u16 = b.input(INPUT_U16, 0);
        let i_u32 = b.input(INPUT_U32, 0);
        let i_i32 = b.input(INPUT_I32, 0);
        let i_u64 = b.input(INPUT_U64, 0);
        let i_i64 = b.input(INPUT_I64, 0);
        let i_u128 = b.input(INPUT_U128, 0);
        let i_pk = b.input(INPUT_PUBKEY, 0);
        let i_bytes = b.input(INPUT_BYTES, 16);

        let r_bool = b.load_input(i_bool);
        b.require(r_bool);
        let r_u8 = b.load_input(i_u8);
        let r_u16 = b.load_input(i_u16);
        let r_u32 = b.load_input(i_u32);
        let r_i32 = b.load_input(i_i32);
        let r_u64 = b.load_input(i_u64);
        let r_i64 = b.load_input(i_i64);
        let r_u128 = b.load_input(i_u128);
        let r_pk = b.load_input(i_pk);
        let r_bytes = b.load_input(i_bytes);

        // Verify exact decoded values via VM ops + REQUIRE!
        let sum1 = b.alu64(ALU64_ADD_U64, r_u8, r_u16);
        let sum2 = b.alu64(ALU64_ADD_U64, sum1, r_u32);
        let sum3 = b.alu64(ALU64_ADD_U64, sum2, r_u64);
        let c_sum = b.cmp64_imm(CMP_EQ, sum3, 7 + 500 + 70_000 + 1_000_000);
        b.require(c_sum);

        // i32 (-42) sign-extended to i64 + i64 (-8) == -50
        let isum = b.alu64(ALU64_ADD_I64, r_i32, r_i64);
        let c_neg = b.cmp64_imm(CMP_EQ | CMP_FLAG_SIGNED, isum, (-50i32) as u32);
        b.require(c_neg);

        // u128 equality
        let exp128 = b.const_u128((1u128 << 100) + 99);
        let c_128 = b.cmp128(CMP_EQ, r_u128, exp128);
        b.require(c_128);

        // pubkey equality
        let exp_pk = b.const_pubkey([0xCD; 32]);
        let c_pk = b.eq_fixed(false, false, r_pk, exp_pk);
        b.require(c_pk);

        // bytes length & slice & read_bytes
        let blen = b.bytes_len(r_bytes);
        let c_len = b.cmp64_imm(CMP_EQ, blen, 6);
        b.require(c_len);
        let sub = b.slice_bytes(r_bytes, 2, 4);
        let val = b.read_bytes(READ_U32, sub, 0);
        let c_val = b.cmp64_imm(CMP_EQ, val, u32::from_le_bytes(*b"cdef"));
        b.require(c_val);

        let bytes = b.build().expect("build");

        let mut run_data = Vec::new();
        run_data.push(1u8); // bool true
        run_data.push(7u8); // u8
        run_data.extend_from_slice(&500u16.to_le_bytes());
        run_data.extend_from_slice(&70_000u32.to_le_bytes());
        run_data.extend_from_slice(&(-42i32).to_le_bytes());
        run_data.extend_from_slice(&1_000_000u64.to_le_bytes());
        run_data.extend_from_slice(&(-8i64).to_le_bytes());
        run_data.extend_from_slice(&((1u128 << 100) + 99).to_le_bytes());
        run_data.extend_from_slice(&[0xCD; 32]);
        run_data.extend_from_slice(&6u16.to_le_bytes());
        run_data.extend_from_slice(b"abcdef");

        let mut acct0 = TestAccount::new([1; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 100, &[]);
        let accounts = [acct0.view()];

        assert_eq!(
            verify_and_run(&bytes, RunFlags::NONE, &run_data, &accounts, RunOrigin::Inline),
            Ok(())
        );

        // Extra trailing byte without HAS_TRAILER fails with InvalidRunInputs(0xFFFF).
        let mut with_extra = run_data.clone();
        with_extra.push(0xAA);
        assert_eq!(
            verify_and_run(&bytes, RunFlags::NONE, &with_extra, &accounts, RunOrigin::Inline),
            Err(vm_error(BallistaError::InvalidRunInputs, INPUT_FRAMING_CONTEXT))
        );

        // With HAS_TRAILER and valid SolMinDelta post-condition passes.
        let mut with_trailer = run_data.clone();
        let trailer_bytes = encode_post_conditions(&[PostCondition::SolMinDelta {
            account_index: 0,
            min_delta: 0,
        }])
        .unwrap();
        with_trailer.extend_from_slice(&trailer_bytes);
        assert_eq!(
            verify_and_run(
                &bytes,
                RunFlags::HAS_TRAILER,
                &with_trailer,
                &accounts,
                RunOrigin::Inline
            ),
            Ok(())
        );

        // With HAS_TRAILER and empty trailer fails with InvalidPostCondition(0xFFFF).
        assert_eq!(
            verify_and_run(
                &bytes,
                RunFlags::HAS_TRAILER,
                &run_data,
                &accounts,
                RunOrigin::Inline
            ),
            Err(vm_error(
                BallistaError::InvalidPostCondition,
                POST_CONDITION_FRAMING_CONTEXT
            ))
        );
    }

    #[test]
    fn structured_if_else_and_repeat_break_if_with_carried_registers() {
        let mut b = ProgramBuilder::new();
        let inp_n = b.input(INPUT_U64, 0);
        let inp_stop = b.input(INPUT_U64, 0);
        let inp_expected = b.input(INPUT_U64, 0);

        let n = b.load_input(inp_n);
        let stop = b.load_input(inp_stop);
        let expected = b.load_input(inp_expected);
        let acc = b.const_u64(0);
        b.mark_carry_limits();

        // Loop `n` times (max 20): break when idx == stop; if idx is even add 10 else add 1.
        b.repeat(n, 20, |b| {
            let idx = b.loop_index();
            let at_stop = b.cmp64(CMP_EQ, idx, stop);
            b.break_if(at_stop);
            let rem = b.alu64_imm(ALU64_REM_U64, idx, 2);
            let is_even = b.cmp64_imm(CMP_EQ, rem, 0);
            b.if_else(
                is_even,
                |b| {
                    let acc_even = b.alu64_imm(ALU64_ADD_U64, acc, 10);
                    b.mov(BANK_W64, acc, acc_even);
                },
                |b| {
                    let acc_odd = b.alu64_imm(ALU64_ADD_U64, acc, 1);
                    b.mov(BANK_W64, acc, acc_odd);
                },
            );
        });

        let ok = b.cmp64(CMP_EQ, acc, expected);
        b.require(ok);
        let prog = b.build().expect("build");

        // n=5, stop=5 => indices 0(+10), 1(+1), 2(+10), 3(+1), 4(+10) = 32
        let mut d = Vec::new();
        d.extend_from_slice(&5u64.to_le_bytes());
        d.extend_from_slice(&5u64.to_le_bytes());
        d.extend_from_slice(&32u64.to_le_bytes());
        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &d, &[], RunOrigin::Inline), Ok(()));

        // n=10, stop=3 => indices 0(+10), 1(+1), 2(+10), break at 3 => 21
        let mut d2 = Vec::new();
        d2.extend_from_slice(&10u64.to_le_bytes());
        d2.extend_from_slice(&3u64.to_le_bytes());
        d2.extend_from_slice(&21u64.to_le_bytes());
        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &d2, &[], RunOrigin::Inline), Ok(()));

        // n=0 => 0 passes => acc stays 0
        let mut d0 = Vec::new();
        d0.extend_from_slice(&0u64.to_le_bytes());
        d0.extend_from_slice(&5u64.to_le_bytes());
        d0.extend_from_slice(&0u64.to_le_bytes());
        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &d0, &[], RunOrigin::Inline), Ok(()));

        // n=21 > max_passes(20) => LoopCountExceeded!
        let mut d_over = Vec::new();
        d_over.extend_from_slice(&21u64.to_le_bytes());
        d_over.extend_from_slice(&5u64.to_le_bytes());
        d_over.extend_from_slice(&0u64.to_le_bytes());
        let err = verify_and_run(&prog, RunFlags::NONE, &d_over, &[], RunOrigin::Inline).unwrap_err();
        let ProgramError::Custom(code) = err else { panic!("{err:?}") };
        assert_eq!(decode_error(code).0, BallistaError::LoopCountExceeded.code());
    }

    #[test]
    fn sha256_merkle_and_signed_delta_execute_exact_semantics() {
        let leaf = sha256(b"leaf-a");
        let sib1 = sha256(b"leaf-b");
        let sib2 = sha256(b"node-cd");

        // Sorted-pair root.
        let p1 = if leaf <= sib1 {
            sha256_pair(&leaf, &sib1)
        } else {
            sha256_pair(&sib1, &leaf)
        };
        let sorted_root = if p1 <= sib2 {
            sha256_pair(&p1, &sib2)
        } else {
            sha256_pair(&sib2, &p1)
        };

        // Positional root: side 0 (sib1 || leaf), side 1 (h || sib2).
        let pos1 = sha256_pair(&sib1, &leaf);
        let pos_root = sha256_pair(&pos1, &sib2);

        let mut b = ProgramBuilder::new();
        let in_proof_sorted = b.input(INPUT_BYTES, 128);
        let in_proof_pos = b.input(INPUT_BYTES, 128);
        let lit = b.blob(b"leaf-a");
        let hashed_leaf = b.sha256(&[Segment::Literal(lit)]);
        let exp_sorted = b.const_pubkey(sorted_root);
        let exp_pos = b.const_pubkey(pos_root);
        let proof_s = b.load_input(in_proof_sorted);
        let proof_p = b.load_input(in_proof_pos);

        let ok_s = b.verify_merkle(false, hashed_leaf, exp_sorted, proof_s);
        b.require(ok_s);
        let ok_p = b.verify_merkle(true, hashed_leaf, exp_pos, proof_p);
        b.require(ok_p);

        // Signed delta U64_TO_I128: 5 - 12 = -7
        let after = b.const_u64(5);
        let before = b.const_u64(12);
        let delta = b.signed_delta(DELTA_U64_TO_I128, after, before);
        let exp_delta = b.const_i128(-7);
        let ok_d = b.cmp128(CMP_EQ | CMP_FLAG_SIGNED, delta, exp_delta);
        b.require(ok_d);

        // ALU_128, MUL_DIV, POW10, SELECT
        let p10 = b.pow10(false, after); // 10^5 u128
        let p10_64 = b.pow10(true, after); // 10^5 u64
        let prod = b.alu128_imm(ALU128_MUL_U128, p10, 3);
        let div = b.alu128_imm(ALU128_DIV_U128, prod, 10);
        let ok_128 = b.cmp128_imm(CMP_EQ, div, 30_000);
        b.require(ok_128);
        let md = b.mul_div(MUL_DIV_FLAG_ROUND_UP, p10_64, before, after); // ceil(100_000 * 12 / 5) = 240_000
        let ok_md = b.cmp64_imm(CMP_EQ, md, 240_000);
        b.require(ok_md);
        let chosen = b.select(BANK_W64, ok_md, p10_64, after);
        let ok_sel = b.cmp64_imm(CMP_EQ, chosen, 100_000);
        b.require(ok_sel);

        let prog = b.build().expect("build");

        let mut proof_sorted_bytes = Vec::new();
        proof_sorted_bytes.extend_from_slice(&sib1);
        proof_sorted_bytes.extend_from_slice(&sib2);

        let mut proof_pos_bytes = Vec::new();
        proof_pos_bytes.push(0);
        proof_pos_bytes.extend_from_slice(&sib1);
        proof_pos_bytes.push(1);
        proof_pos_bytes.extend_from_slice(&sib2);

        let mut run_data = Vec::new();
        run_data.extend_from_slice(&(proof_sorted_bytes.len() as u16).to_le_bytes());
        run_data.extend_from_slice(&proof_sorted_bytes);
        run_data.extend_from_slice(&(proof_pos_bytes.len() as u16).to_le_bytes());
        run_data.extend_from_slice(&proof_pos_bytes);

        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &run_data, &[], RunOrigin::Inline), Ok(()));
    }

    #[test]
    fn two_owner_discriminator_strict_readonly_and_read_account_bytes() {
        let disc = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x11, 0x22];
        let mut b = ProgramBuilder::new();
        // Fixed slot 0: STRICT_READONLY, 2 owners (TOKEN / TOKEN_2022), 8B discriminator at offset 0.
        let a0 = b.account_full(
            ACCOUNT_STRICT_READONLY,
            None,
            Some(TOKEN_PROGRAM_ADDRESS),
            Some(TOKEN_2022_PROGRAM_ADDRESS),
            16,
            Some((0, &disc)),
        );
        // Batch row slot r0: also reads bytes cleanly (BVM2 uniform fixed+row rule).
        b.batch(4, 1);
        let r0 = b.row_account(ACCOUNT_STRICT_READONLY, None, Some(SYSTEM_PROGRAM_ADDRESS), 8);

        let slice0 = b.read_account_bytes(a0, 8, 8);
        let val0 = b.read_bytes(READ_U64, slice0, 0);
        let ok0 = b.cmp64_imm(CMP_EQ, val0, 42);
        b.require(ok0);

        let sum = b.const_u64(0);
        b.mark_carry_limits();
        b.for_each(|b| {
            b.revalidate_account(r0);
            let row_bytes = b.read_account_bytes(r0, 0, 8);
            let row_val = b.read_bytes(READ_U64, row_bytes, 0);
            let next_sum = b.alu64(ALU64_ADD_U64, sum, row_val);
            b.mov(BANK_W64, sum, next_sum);
        });

        let ok_sum = b.cmp64_imm(CMP_EQ, sum, 30);
        b.require(ok_sum);
        let prog = b.build().expect("build");

        let mut d0 = [0u8; 16];
        d0[0..8].copy_from_slice(&disc);
        d0[8..16].copy_from_slice(&42u64.to_le_bytes());

        // Account 0 is owned by TOKEN_2022 (owner_b!) AND marked writable (tx-wide union) — MUST PASS!
        let mut acc0 = TestAccount::new([1; 32], TOKEN_2022_PROGRAM_ADDRESS, false, true, 0, &d0);
        let mut row1 = TestAccount::new([2; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 0, &10u64.to_le_bytes());
        let mut row2 = TestAccount::new([3; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &20u64.to_le_bytes());
        let accounts = [acc0.view(), row1.view(), row2.view()];
        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &[], &accounts, RunOrigin::Inline), Ok(()));

        // Bad discriminator on account 0 fails with AccountConstraintFailed(0).
        let mut bad_d0 = d0;
        bad_d0[7] ^= 1;
        let mut bad_acc0 = TestAccount::new([1; 32], TOKEN_2022_PROGRAM_ADDRESS, false, false, 0, &bad_d0);
        let bad_accounts = [bad_acc0.view(), row1.view(), row2.view()];
        assert_eq!(
            verify_and_run(&prog, RunFlags::NONE, &[], &bad_accounts, RunOrigin::Inline),
            Err(vm_error(BallistaError::AccountConstraintFailed, 0))
        );
    }

    #[test]
    fn invalid_bool_byte_in_account_returns_invalid_bool_data() {
        let mut b = ProgramBuilder::new();
        let a0 = b.account(0, None, None, 1);
        let _r = b.read_account_scalar(READ_BOOL, a0, 0);
        let prog = b.build().expect("build");

        let mut acc = TestAccount::new([1; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[2u8]);
        let accounts = [acc.view()];
        let err = verify_and_run(&prog, RunFlags::NONE, &[], &accounts, RunOrigin::Inline).unwrap_err();
        let ProgramError::Custom(code) = err else { panic!("{err:?}") };
        assert_eq!(decode_error(code).0, BallistaError::InvalidBoolData.code());
    }

    #[test]
    fn pda_derivation_and_strict_readonly_cpi_target_enforcement() {
        let prog_id = [0x42; 32];
        let mut b = ProgramBuilder::new();
        let p_acct = b.account(ACCOUNT_EXECUTABLE, Some(prog_id), None, 0);
        let seed_lit = b.blob(b"vault");
        let derived = b.derive_pda(p_acct, &[Segment::Literal(seed_lit)]);
        let (expected_pda, bump) = Address::find_program_address(&[b"vault"], &Address::new_from_array(prog_id));
        let exp_reg = b.const_pubkey(expected_pda.to_bytes());
        let ok1 = b.eq_fixed(false, false, derived, exp_reg);
        b.require(ok1);
        let bump_reg = b.const_u64(bump as u64);
        let created = b.create_pda(p_acct, bump_reg, &[Segment::Literal(seed_lit)]);
        let ok2 = b.eq_fixed(false, false, created, exp_reg);
        b.require(ok2);
        let prog = b.build().expect("build");

        let mut p_view = TestAccount::new_full(prog_id, [0; 32], false, false, true, 0, &[]);
        let accounts = [p_view.view()];
        assert_eq!(verify_and_run(&prog, RunFlags::NONE, &[], &accounts, RunOrigin::Inline), Ok(()));

        // StrictReadonlyViolation: writable CPI slot aliases a STRICT_READONLY slot -> rejected
        // BEFORE crossing the CPI boundary!
        let aliased_key = [0x77; 32];
        let mut b2 = ProgramBuilder::new();
        let ro_slot = b2.account(ACCOUNT_STRICT_READONLY, None, None, 0);
        let wr_slot = b2.account(ACCOUNT_WRITABLE, None, None, 0);
        let callee = b2.account(ACCOUNT_EXECUTABLE, Some(prog_id), None, 0);
        let lit = b2.blob(&[1, 2, 3, 4]);
        let cpi_idx = b2.cpi(callee, &[(wr_slot, ACCOUNT_WRITABLE)], &[Segment::Literal(lit)]);
        let _k = b2.account_key(ro_slot);
        b2.invoke(cpi_idx, None);
        let prog2 = b2.build().expect("build");

        let mut a_ro = TestAccount::new(aliased_key, [0; 32], false, true, 0, &[]);
        let mut a_wr = TestAccount::new(aliased_key, [0; 32], false, true, 0, &[]);
        let mut a_callee = TestAccount::new_full(prog_id, [0; 32], false, false, true, 0, &[]);
        let accts2 = [a_ro.view(), a_wr.view(), a_callee.view()];
        let err = verify_and_run(&prog2, RunFlags::NONE, &[], &accts2, RunOrigin::Inline).unwrap_err();
        let ProgramError::Custom(code) = err else { panic!("{err:?}") };
        assert_eq!(decode_error(code).0, BallistaError::StrictReadonlyViolation.code());

        // Template immutability (P69): writable CPI slot aliases Stored template address!
        let tpl_addr = Address::new_from_array(aliased_key);
        let mut a_other = TestAccount::new([0x88; 32], [0; 32], false, false, 0, &[]);
        let accts3 = [a_other.view(), a_wr.view(), a_callee.view()];
        let err_tpl = verify_and_run(
            &prog2,
            RunFlags::NONE,
            &[],
            &accts3,
            RunOrigin::Stored {
                address: &tpl_addr,
                writable: true,
            },
        )
        .unwrap_err();
        let ProgramError::Custom(code_tpl) = err_tpl else { panic!("{err_tpl:?}") };
        assert_eq!(decode_error(code_tpl).0, BallistaError::StrictReadonlyViolation.code());
    }

    #[test]
    fn validate_account_and_writable_cpi_target_match_common_kernel() {
        use ballista_common::kernel::{
            check_account_constraint_ex, check_writable_vault_cpi_target_masked,
        };

        let disc = [0x11, 0x22, 0x33, 0x44];
        let pinned_addr = [0x10; 32];
        let vault_addr = [0x55; 32];
        let owner_a = TOKEN_PROGRAM_ADDRESS;
        let owner_b = TOKEN_2022_PROGRAM_ADDRESS;
        let other = [0x99; 32];

        let mut b = ProgramBuilder::new();
        // Slot 0: unconstrained
        let _s0 = b.account(0, None, None, 0);
        // Slot 1: signer + writable + address pin + 2-owner pin + min_data_len + 4B disc at off 2
        let _s1 = b.account_full(
            ACCOUNT_SIGNER | ACCOUNT_WRITABLE,
            Some(pinned_addr),
            Some(owner_a),
            Some(owner_b),
            8,
            Some((2, &disc)),
        );
        // Slot 2: executable + STRICT_READONLY
        let _s2 = b.account(ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY, None, None, 0);
        // Slot 3: ACCOUNT_VAULT_SIGNER + ACCOUNT_WRITABLE
        let _s3 = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let bytes = b.build().expect("build");
        let prog = ProgramView::parse(&bytes).expect("parse");

        let good_data = [0, 0, 0x11, 0x22, 0x33, 0x44, 0, 0];
        let bad_disc = [0, 0, 0x11, 0x22, 0x33, 0xFF, 0, 0];
        let short_data = [0, 0, 0x11, 0x22];

        let cases: &[([u8; 32], [u8; 32], bool, bool, bool, &[u8])] = &[
            (pinned_addr, owner_a, true, true, false, &good_data),
            (pinned_addr, owner_b, true, true, false, &good_data),
            (pinned_addr, owner_a, false, true, false, &good_data),
            (pinned_addr, owner_a, true, false, false, &good_data),
            (other, owner_a, true, true, false, &good_data),
            (pinned_addr, other, true, true, false, &good_data),
            (pinned_addr, owner_a, true, true, false, &short_data),
            (pinned_addr, owner_a, true, true, false, &bad_disc),
            (vault_addr, SYSTEM_PROGRAM_ADDRESS, false, true, false, &[]),
            (vault_addr, SYSTEM_PROGRAM_ADDRESS, false, false, false, &[]),
            (other, other, false, false, true, &[]),
            (other, other, false, true, true, &[]),
            (other, other, false, false, false, &[]),
        ];

        for vault_opt in [None, Some(&vault_addr), Some(&other)] {
            for (slot_idx, constraint) in prog.accounts.iter().enumerate() {
                for &(addr, owner, signer, writable, exec, data) in cases {
                    let mut acct =
                        TestAccount::new_full(addr, owner, signer, writable, exec, 0, data);
                    let view = acct.view();
                    let runtime_res = validate_account(&prog, &view, constraint, slot_idx, vault_opt);
                    let kernel_ok = check_account_constraint_ex(
                        constraint,
                        signer,
                        writable,
                        exec,
                        &addr,
                        &owner,
                        data,
                        prog.pubkeys,
                        prog.blob,
                        vault_opt,
                    );
                    if kernel_ok {
                        assert_eq!(runtime_res, Ok(()));
                    } else if (constraint.flags & ACCOUNT_VAULT_SIGNER) != 0 && vault_opt.is_none()
                    {
                        assert_eq!(runtime_res, Err(RunError::Vm(BallistaError::GrantRequired)));
                    } else if (constraint.flags & ACCOUNT_SIGNER) != 0 && !signer {
                        assert_eq!(
                            runtime_res,
                            Err(ProgramError::MissingRequiredSignature.into())
                        );
                    } else {
                        assert_eq!(
                            runtime_res,
                            Err(RunError::VmAt(
                                BallistaError::AccountConstraintFailed,
                                slot_idx as u16
                            ))
                        );
                    }
                }
            }
        }

        // Check `is_writable_cpi_target_allowed` == `kernel::check_writable_vault_cpi_target_masked`.
        let k0 = [0xAA; 32];
        let k1 = [0xBB; 32];
        let k2 = [0xCC; 32];
        let tpl = [0xDD; 32];
        let grant = [0xEE; 32];
        let mut a0 = TestAccount::new(k0, SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut a1 = TestAccount::new(k1, SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut a2 = TestAccount::new(k2, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let views = [a0.view(), a1.view(), a2.view()];
        let all_addrs = [&k0, &k1, &k2];

        for mask in 0u64..8 {
            for tpl_opt in [None, Some(&tpl)] {
                for grant_opt in [None, Some(&grant)] {
                    for probe in [&k0, &k1, &k2, &tpl, &grant, &other] {
                        let runtime_ok =
                            is_writable_cpi_target_allowed(probe, tpl_opt, grant_opt, mask, &views);
                        let kernel_ok = check_writable_vault_cpi_target_masked(
                            probe,
                            true,
                            tpl_opt,
                            grant_opt,
                            mask,
                            |idx| all_addrs.get(idx).copied(),
                        );
                        assert_eq!(
                            runtime_ok, kernel_ok,
                            "mask={mask} tpl={tpl_opt:?} grant={grant_opt:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dutch_bounty_explicit_ready_slot_and_loop_cache_plan() {
        let mut b = ProgramBuilder::new();
        let in_min = b.input(INPUT_U64, 0);
        let in_max = b.input(INPUT_U64, 0);
        let in_dur = b.input(INPUT_U64, 0);
        let in_ready = b.input(INPUT_U64, 0);
        let in_exp = b.input(INPUT_U64, 0);

        let min = b.load_input(in_min);
        let max = b.load_input(in_max);
        let dur = b.load_input(in_dur);
        let ready = b.load_input(in_ready);
        let exp = b.load_input(in_exp);
        let bounty = b.dutch_bounty(min, max, dur, Some(ready));
        let ok = b.cmp64(CMP_EQ, bounty, exp);
        b.require(ok);
        let prog = b.build().expect("build");

        let run_case = |slot: u64, min: u64, max: u64, dur: u64, ready: u64, exp: u64| {
            test_clock::set(slot, 1_700_000_000, 1);
            let mut data = Vec::with_capacity(40);
            data.extend_from_slice(&min.to_le_bytes());
            data.extend_from_slice(&max.to_le_bytes());
            data.extend_from_slice(&dur.to_le_bytes());
            data.extend_from_slice(&ready.to_le_bytes());
            data.extend_from_slice(&exp.to_le_bytes());
            verify_and_run(&prog, RunFlags::NONE, &data, &[], RunOrigin::Inline)
        };

        // slot < ready -> min
        assert_eq!(run_case(90, 100, 1_100, 100, 100, 100), Ok(()));
        // slot == ready -> min
        assert_eq!(run_case(100, 100, 1_100, 100, 100, 100), Ok(()));
        // mid-ramp: 100 + floor(1000 * 37 / 100) = 470
        assert_eq!(run_case(137, 100, 1_100, 100, 100, 470), Ok(()));
        // slot >= ready + dur -> max
        assert_eq!(run_case(250, 100, 1_100, 100, 100, 1_100), Ok(()));
        // dur == 0 -> max (even when slot < ready)
        assert_eq!(run_case(50, 100, 1_100, 0, 100, 1_100), Ok(()));
        // large 64-bit values forcing `mul64` + `divlu` (high != 0)
        let large_min = 1_000_000_000_000u64;
        let large_max = u64::MAX - 10;
        let large_dur = 1_000_000_000u64;
        let large_ready = u64::MAX - 500_000_000;
        let large_slot = large_ready + 123_456_789;
        let expected_large = large_min
            + (((large_max - large_min) as u128 * 123_456_789u128) / large_dur as u128) as u64;
        assert_eq!(
            run_case(
                large_slot,
                large_min,
                large_max,
                large_dur,
                large_ready,
                expected_large
            ),
            Ok(())
        );
        // min > max -> InvalidDutchBounty
        let err = run_case(150, 200, 100, 50, 100, 0).unwrap_err();
        let ProgramError::Custom(code) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            decode_error(code).0,
            BallistaError::InvalidDutchBounty.code()
        );

        // Verify `loop_cache_plan` refuses mixing OP_INVOKE and OP_INVOKE_VAULT_SIGNED, and tracks
        // Phase 2 opcode register writes for `data_invariant`.
        let mut lb = ProgramBuilder::new();
        let callee = lb.account(ACCOUNT_EXECUTABLE, Some(SYSTEM_PROGRAM_ADDRESS), None, 0);
        let vault = lb.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let amt = lb.const_u64(1);
        let cnt = lb.const_u64(2);
        let lit = lb.blob(&[2, 0, 0, 0]);
        let cpi_plain = lb.cpi(
            callee,
            &[(vault, ACCOUNT_WRITABLE)],
            &[Segment::Literal(lit), Segment::Register(DATA_REG_U64, amt)],
        );
        let cpi_vault = lb.cpi(
            callee,
            &[(vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE)],
            &[Segment::Literal(lit), Segment::Register(DATA_REG_U64, amt)],
        );
        lb.mark_carry_limits();
        let start1 = lb.pc();
        lb.repeat(cnt, 4, |b| {
            b.invoke_vault_signed(cpi_vault, None);
        });
        let end1 = lb.pc();
        let start2 = lb.pc();
        lb.repeat(cnt, 4, |b| {
            b.invoke(cpi_plain, None);
            b.invoke_vault_signed(cpi_vault, None);
        });
        let end2 = lb.pc();
        let bytes = lb.build().expect("build");
        let pv = ProgramView::parse(&bytes).expect("parse");
        // Pure vault-signed single-CPI loop with invariant register -> cached as vault_signed=true.
        assert_eq!(
            loop_cache_plan(&pv, &pv.code[start1 + 2..end1]),
            (Some((cpi_vault as usize, true)), true)
        );
        // Mixed OP_INVOKE + OP_INVOKE_VAULT_SIGNED -> never cached.
        assert_eq!(
            loop_cache_plan(&pv, &pv.code[start2 + 2..end2]),
            (None, false)
        );
    }

    #[test]
    fn vault_and_grant_opcodes_require_grant_context_when_executed_directly() {
        let vault_key = [0x44; 32];
        let mut b = ProgramBuilder::new();
        let callee = b.account(ACCOUNT_EXECUTABLE, Some(SYSTEM_PROGRAM_ADDRESS), None, 0);
        let vault = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let lit = b.blob(&[1, 2, 3, 4]);
        let cpi = b.cpi(
            callee,
            &[(vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE)],
            &[Segment::Literal(lit)],
        );
        b.invoke_vault_signed(cpi, None);
        let prog = b.build().expect("build");
        let pv = ProgramView::parse(&prog).expect("parse");
        pv.verify(crate::ID.as_array(), TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("verify");

        // Direct `run()` without Grant origin rejects ACCOUNT_VAULT_SIGNER with GrantRequired(0).
        let mut c_view = TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, true, 0, &[]);
        let mut v_view = TestAccount::new(vault_key, SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let accts = [c_view.view(), v_view.view()];
        assert_eq!(
            run(&pv, RunFlags::NONE, &[], &accts, RunOrigin::Inline),
            Err(vm_error(BallistaError::GrantRequired, 0))
        );

        // OP_INVOKE_VAULT_SIGNED also enforces grant_pda immutability (StrictReadonlyViolation).
        let grant_key = [0x77; 32];
        let mut b2 = ProgramBuilder::new();
        let callee2 = b2.account(ACCOUNT_EXECUTABLE, Some(SYSTEM_PROGRAM_ADDRESS), None, 0);
        let vault2 = b2.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let victim = b2.account(ACCOUNT_WRITABLE, None, None, 0);
        let lit2 = b2.blob(&[1, 2, 3, 4]);
        let cpi2 = b2.cpi(
            callee2,
            &[
                (vault2, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
                (victim, ACCOUNT_WRITABLE),
            ],
            &[Segment::Literal(lit2)],
        );
        b2.invoke_vault_signed(cpi2, None);
        let prog2 = b2.build().expect("build");
        let pv2 = ProgramView::parse(&prog2).expect("parse");
        pv2.verify(crate::ID.as_array(), TEMPLATE_FLAG_IMMUTABLE, None)
            .expect("verify");

        let tpl_addr = Address::new_from_array([0x11; 32]);
        let grant_addr = Address::new_from_array(grant_key);
        let vault_addr = Address::new_from_array(vault_key);
        let mut grant_acct = TestAccount::new(grant_key, crate::ID.to_bytes(), false, true, 1000, &[0u8; 200]);
        let mut victim_acct = TestAccount::new(grant_key, crate::ID.to_bytes(), false, true, 1000, &[0u8; 200]);
        let mut grant_ctx = GrantExecContext {
            owner: [0x22; 32],
            policy_template: [0x11; 32],
            delegate: [0x33; 32],
            caller: [0x33; 32],
            vault_addr: vault_key,
            salt_le: [0, 0],
            vault_bump: [255],
            max_runs: 1,
            runs_used_before: 0,
            expiry_ts: 0,
            ready_slot: 0,
            state_len: 0,
            state_dirty: false,
            bound_params: &[],
            state_buf: [0u8; MAX_GRANT_STATE_LEN],
        };
        let mut grant_view = grant_acct.view();
        let rt_accts = [c_view.view(), v_view.view(), victim_acct.view()];
        let g_origin = GrantOrigin {
            template: &tpl_addr,
            template_writable: false,
            grant: &grant_addr,
            vault: &vault_addr,
        };
        let err = run_grant(
            &pv2,
            RunFlags::NONE,
            &[],
            &rt_accts,
            RunOrigin::Grant(&g_origin),
            &mut grant_view,
            &mut grant_ctx,
        )
        .unwrap_err();
        let ProgramError::Custom(code) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            decode_error(code).0,
            BallistaError::StrictReadonlyViolation.code()
        );
    }
}
