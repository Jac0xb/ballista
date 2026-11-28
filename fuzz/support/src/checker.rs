//! Independent reference checker for `BVM2` + Lighthouse v2 + Phase 2 `PolicyVault` verification
//! guarantees.
//!
//! Written independently of `ballista_common::template::verify` and reading only the owned
//! [`Program`] model:
//!
//! - Validates all 48B `ProgramHeader` limits, 16B `AccountConstraint` v2 rules (mutually
//!   exclusive writability flags, `ACCOUNT_VAULT_SIGNER` fixed-only and mutual exclusions, two
//!   owners, 1..=8B discriminators), and 4B `InputDescriptor` v2 rules.
//! - Validates EVERY `CpiDescriptor` and EVERY `CpiAccountRecord` (including dead/unreferenced
//!   entries with `0xFF`/`0xFE` or illegal flags), plus complete reference coverage across ALL 5
//!   tables (`cpis`, `cpi_accounts`, `data_segments`, `consts_u64`, `pubkeys`).
//! - Decodes and verifies all 42 `BVM2` opcodes (`1..=42`), 4 typed register banks + `carry_limit_*`
//!   loop partitioning, structured `IF`/`ELSE`/`ENDIF`, `FOREACH`/`REPEAT`, `BREAK_IF`,
//!   `SIGNED_DELTA`, `REVALIDATE_ACCOUNT`, `READ_BYTES`/`SLICE_BYTES`/`CAPTURE_RETURN_DATA`,
//!   `SHA256`/`VERIFY_MERKLE`, `GUARD_SIGNER_GROUP`, `OP_EMIT`/`OP_SET_RETURN_DATA`, Phase 2
//!   `OP_INVOKE_VAULT_SIGNED` / `OP_READ_BOUND_PARAM` / `OP_READ_GRANT_STATE` /
//!   `OP_WRITE_GRANT_STATE` / `OP_DUTCH_BOUNTY` / `META_GRANT_*`, `grant_state_clock_tainted`
//!   laundering prevention, Strict Vault Gate, static WC-CU (`<= 400_000`), and full
//!   `CapabilityManifest` derivation.

use core::fmt;

use crate::model::{unpack_b4, unpack_r3, word_len, Account, Cpi, Program, Segment};

/// All 42 `BVM2` opcode numbers (`1..=42`).
pub mod op {
    pub const LOAD_INPUT: u8 = 1;
    pub const CONST: u8 = 2;
    pub const MOVE: u8 = 3;
    pub const ALU_64: u8 = 4;
    pub const ALU_128: u8 = 5;
    pub const MUL_DIV: u8 = 6;
    pub const POW10: u8 = 7;
    pub const SIGNED_DELTA: u8 = 8;
    pub const CMP_64: u8 = 9;
    pub const CMP_128: u8 = 10;
    pub const EQ_FIXED: u8 = 11;
    pub const SELECT: u8 = 12;
    pub const REQUIRE: u8 = 13;
    pub const IF: u8 = 14;
    pub const ELSE: u8 = 15;
    pub const ENDIF: u8 = 16;
    pub const FOREACH: u8 = 17;
    pub const REPEAT: u8 = 18;
    pub const BREAK_IF: u8 = 19;
    pub const ACCOUNT_META: u8 = 20;
    pub const READ_ACCOUNT: u8 = 21;
    pub const REVALIDATE_ACCOUNT: u8 = 22;
    pub const READ_BYTES: u8 = 23;
    pub const SLICE_BYTES: u8 = 24;
    pub const BYTES_LEN: u8 = 25;
    pub const CAPTURE_RETURN_DATA: u8 = 26;
    pub const SHA256: u8 = 27;
    pub const VERIFY_MERKLE: u8 = 28;
    pub const DERIVE_PDA: u8 = 29;
    pub const CREATE_PDA: u8 = 30;
    pub const CLOCK: u8 = 31;
    pub const IX_META: u8 = 32;
    pub const IX_READ: u8 = 33;
    pub const INVOKE: u8 = 34;
    pub const GUARD_SIGNER_GROUP: u8 = 35;
    pub const EMIT: u8 = 36;
    pub const SET_RETURN_DATA: u8 = 37;
    pub const INVOKE_VAULT_SIGNED: u8 = 38;
    pub const READ_BOUND_PARAM: u8 = 39;
    pub const READ_GRANT_STATE: u8 = 40;
    pub const WRITE_GRANT_STATE: u8 = 41;
    pub const DUTCH_BOUNTY: u8 = 42;
}

/// SVM-aligned `BVM2` limits.
pub mod limit {
    pub const PAYLOAD: usize = 10_240;
    pub const RUNTIME_ACCOUNTS: usize = 64;
    pub const BATCH_STRIDE: usize = 16;
    pub const INPUTS: usize = 32;
    pub const ROW_INPUTS: usize = 8;
    pub const INPUT_VALUES: usize = 256;
    pub const INPUT_BYTES: usize = 1_024;
    pub const ACCOUNT_GROUPS: usize = 8;
    pub const REGS_W64: usize = 64;
    pub const REGS_W128: usize = 32;
    pub const REGS_PK: usize = 32;
    pub const REGS_BYTES: usize = 32;
    pub const CONSTS_U64: usize = 128;
    pub const PUBKEYS: usize = 128;
    pub const CODE_WORDS: usize = 1_024;
    pub const VM_INSTRUCTIONS: usize = 512;
    pub const CPI_DESCRIPTORS: usize = 64;
    pub const EXPANDED_CPIS: usize = 64;
    pub const CPI_ACCOUNTS: usize = 64;
    pub const CPI_DATA: usize = 4_096;
    pub const LOOPS: usize = 8;
    pub const IF_DEPTH: usize = 4;
    pub const WORST_CASE_VM_CU: u32 = 400_000;
    pub const PDA_SEEDS: usize = 15;
    pub const PDA_SEED_LEN: usize = 32;
    pub const RETURN_DATA: usize = 1_024;
    pub const MERKLE_DEPTH: usize = 32;
    pub const DISC_LEN: usize = 8;
    pub const SHA256_SEGMENTS: usize = 32;
    pub const OUTPUT_SEGMENTS: usize = 64;
    pub const EMIT_TAG: usize = 4;
    pub const GRANT_STATE: usize = 128;
    pub const BOUND_PARAMS: usize = 1_024;
}

pub const NONE: u8 = 0xFF;
pub const ROW_BIT: u8 = 0x80;
pub const SIGNER: u8 = 1 << 0;
pub const WRITABLE: u8 = 1 << 1;
pub const EXECUTABLE: u8 = 1 << 2;
pub const DYNAMIC_WRITABLE: u8 = 1 << 3;
pub const STRICT_READONLY: u8 = 1 << 4;
pub const VAULT_SIGNER: u8 = 1 << 5;
pub const ACCOUNT_FLAGS_MASK: u8 =
    SIGNER | WRITABLE | EXECUTABLE | DYNAMIC_WRITABLE | STRICT_READONLY | VAULT_SIGNER;
pub const WRITABILITY_MASK: u8 = WRITABLE | DYNAMIC_WRITABLE | STRICT_READONLY;
pub const CPI_ACCOUNT_FLAGS_MASK: u8 = SIGNER | WRITABLE | DYNAMIC_WRITABLE | VAULT_SIGNER;
pub const FLAG_EMIT_EVENT: u8 = 1 << 0;

pub const BANK_W64: u8 = 0;
pub const BANK_W128: u8 = 1;
pub const BANK_PK: u8 = 2;
pub const BANK_BYTES: u8 = 3;

pub const TEMPLATE_FLAG_IMMUTABLE: u8 = 1 << 0;

/// `Sysvar1nstructions1111111111111111111111111`.
pub const INSTRUCTIONS_SYSVAR: [u8; 32] = [
    0x06, 0xa7, 0xd5, 0x17, 0x18, 0x7b, 0xd1, 0x66, 0x35, 0xda, 0xd4, 0x04, 0x55, 0xfd, 0xc2, 0xc0,
    0xc1, 0x24, 0xc6, 0x8f, 0x21, 0x56, 0x75, 0xa5, 0xdb, 0xba, 0xcb, 0x5f, 0x08, 0x00, 0x00, 0x00,
];
/// `11111111111111111111111111111111`.
pub const SYSTEM_PROGRAM: [u8; 32] = [0; 32];

// CapabilityManifest flag bits.
pub const CAP_ALL_PROGRAMS_PINNED: u32 = 1 << 0;
pub const CAP_ALL_READS_PINNED: u32 = 1 << 1;
pub const CAP_ALL_READS_DISCRIMINATED: u32 = 1 << 2;
pub const CAP_NO_SELF_REENTRY: u32 = 1 << 3;
pub const CAP_NO_CLOCK_BRANCH: u32 = 1 << 4;
pub const CAP_NO_CLOCK: u32 = 1 << 5;
pub const CAP_NO_UNSCANNED_GROUPS: u32 = 1 << 6;
pub const CAP_NO_SIGNER_DELEGATION: u32 = 1 << 7;
pub const CAP_NO_DYNAMIC_WRITABLE: u32 = 1 << 8;
pub const CAP_STRICT_READONLY_COMPLETE: u32 = 1 << 9;
pub const CAP_ZERO_CPI: u32 = 1 << 10;
pub const CAP_IMMUTABLE: u32 = 1 << 11;
pub const CAP_VAULT_ELIGIBLE: u32 = 1 << 12;
pub const CAP_VAULT_ELIGIBLE_REQUIREMENTS: u32 = CAP_IMMUTABLE
    | CAP_ALL_PROGRAMS_PINNED
    | CAP_ALL_READS_PINNED
    | CAP_NO_SELF_REENTRY
    | CAP_NO_CLOCK_BRANCH
    | CAP_NO_UNSCANNED_GROUPS;
pub const CAP_FORWARDS_UNSCANNED_GROUP: u32 = 1 << 16;
pub const CAP_DELEGATES_SIGNER_TO_CPI: u32 = 1 << 17;
pub const CAP_USES_INTROSPECTION: u32 = 1 << 18;
pub const CAP_USES_CLOCK: u32 = 1 << 19;
pub const CAP_USES_EMIT: u32 = 1 << 20;
pub const CAP_USES_RETURN_DATA: u32 = 1 << 21;
pub const CAP_HAS_BATCH: u32 = 1 << 22;
pub const CAP_HAS_GROUPS: u32 = 1 << 23;
pub const CAP_USES_VAULT_SIGNING: u32 = 1 << 24;
pub const CAP_USES_GRANT_STATE: u32 = 1 << 25;
pub const CAP_USES_DUTCH_BOUNTY: u32 = 1 << 26;
pub const CAP_VAULT_FEATURE_MASK: u32 =
    CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY;

/// Static register type tracked across the 4 typed register banks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ty {
    Bool,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bytes,
}

impl Ty {
    pub const fn bank(self) -> u8 {
        match self {
            Ty::Bool | Ty::U64 | Ty::I64 => BANK_W64,
            Ty::U128 | Ty::I128 => BANK_W128,
            Ty::Pubkey => BANK_PK,
            Ty::Bytes => BANK_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot {
    pub ty: Ty,
    pub max_len: usize,
    pub tainted: bool,
}

/// Flow-sensitive verification environment across all 4 typed banks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Env {
    pub w64: Vec<Option<Slot>>,
    pub w128: Vec<Option<Slot>>,
    pub pk: Vec<Option<Slot>>,
    pub bytes: Vec<Option<Slot>>,
    pub guarded_fixed: [u64; limit::ACCOUNT_GROUPS],
    pub guarded_row: [u16; limit::ACCOUNT_GROUPS],
    pub has_invoked: bool,
    pub has_set_return_data: bool,
    pub grant_state_clock_tainted: bool,
}

impl Env {
    fn new(header: &crate::model::Header) -> Self {
        Self {
            w64: vec![None; header.regs_w64 as usize],
            w128: vec![None; header.regs_w128 as usize],
            pk: vec![None; header.regs_pk as usize],
            bytes: vec![None; header.regs_bytes as usize],
            guarded_fixed: [0; limit::ACCOUNT_GROUPS],
            guarded_row: [0; limit::ACCOUNT_GROUPS],
            has_invoked: false,
            has_set_return_data: false,
            grant_state_clock_tainted: false,
        }
    }

    fn bank_slice(&self, bank: u8) -> Option<&[Option<Slot>]> {
        match bank {
            BANK_W64 => Some(&self.w64),
            BANK_W128 => Some(&self.w128),
            BANK_PK => Some(&self.pk),
            BANK_BYTES => Some(&self.bytes),
            _ => None,
        }
    }

    fn bank_slice_mut(&mut self, bank: u8) -> Option<&mut [Option<Slot>]> {
        match bank {
            BANK_W64 => Some(&mut self.w64),
            BANK_W128 => Some(&mut self.w128),
            BANK_PK => Some(&mut self.pk),
            BANK_BYTES => Some(&mut self.bytes),
            _ => None,
        }
    }

    fn get(&self, bank: u8, reg: u8) -> Option<Slot> {
        self.bank_slice(bank)?.get(reg as usize).copied().flatten()
    }

    fn set(&mut self, reg: u8, slot: Slot) {
        if let Some(bank) = self.bank_slice_mut(slot.ty.bank()) {
            if let Some(cell) = bank.get_mut(reg as usize) {
                *cell = Some(slot);
            }
        }
    }

    fn clear_scratch(&mut self, header: &crate::model::Header) {
        for cell in self.w64.iter_mut().skip(header.carry_limit_w64 as usize) {
            *cell = None;
        }
        for cell in self.w128.iter_mut().skip(header.carry_limit_w128 as usize) {
            *cell = None;
        }
        for cell in self.pk.iter_mut().skip(header.carry_limit_pk as usize) {
            *cell = None;
        }
        for cell in self.bytes.iter_mut().skip(header.carry_limit_bytes as usize) {
            *cell = None;
        }
    }

    fn carried_taint(&self, header: &crate::model::Header) -> CarriedMasks {
        let mut m = CarriedMasks::default();
        for (r, s) in self.w64.iter().take(header.carry_limit_w64 as usize).enumerate() {
            if s.is_some_and(|slot| slot.tainted) {
                m.w64 |= 1u64 << r;
            }
        }
        for (r, s) in self.w128.iter().take(header.carry_limit_w128 as usize).enumerate() {
            if s.is_some_and(|slot| slot.tainted) {
                m.w128 |= 1u32 << r;
            }
        }
        for (r, s) in self.pk.iter().take(header.carry_limit_pk as usize).enumerate() {
            if s.is_some_and(|slot| slot.tainted) {
                m.pk |= 1u32 << r;
            }
        }
        for (r, s) in self.bytes.iter().take(header.carry_limit_bytes as usize).enumerate() {
            if s.is_some_and(|slot| slot.tainted) {
                m.bytes |= 1u32 << r;
            }
        }
        m
    }

    fn apply_carried_taint(&mut self, header: &crate::model::Header, masks: CarriedMasks) {
        for (r, s) in self.w64.iter_mut().take(header.carry_limit_w64 as usize).enumerate() {
            if (masks.w64 & (1u64 << r)) != 0 {
                if let Some(slot) = s {
                    slot.tainted = true;
                }
            }
        }
        for (r, s) in self.w128.iter_mut().take(header.carry_limit_w128 as usize).enumerate() {
            if (masks.w128 & (1u32 << r)) != 0 {
                if let Some(slot) = s {
                    slot.tainted = true;
                }
            }
        }
        for (r, s) in self.pk.iter_mut().take(header.carry_limit_pk as usize).enumerate() {
            if (masks.pk & (1u32 << r)) != 0 {
                if let Some(slot) = s {
                    slot.tainted = true;
                }
            }
        }
        for (r, s) in self.bytes.iter_mut().take(header.carry_limit_bytes as usize).enumerate() {
            if (masks.bytes & (1u32 << r)) != 0 {
                if let Some(slot) = s {
                    slot.tainted = true;
                }
            }
        }
    }

    fn mark_guarded(&mut self, group: usize, signer_ref: u8) {
        if signer_ref & ROW_BIT == 0 {
            let idx = signer_ref as usize;
            if idx < limit::RUNTIME_ACCOUNTS {
                self.guarded_fixed[group] |= 1u64 << idx;
            }
        } else {
            let off = (signer_ref & !ROW_BIT) as usize;
            if off < limit::BATCH_STRIDE {
                self.guarded_row[group] |= 1u16 << off;
            }
        }
    }

    fn is_pair_guarded(&self, group: usize, signer_ref: u8) -> bool {
        if signer_ref & ROW_BIT == 0 {
            let idx = signer_ref as usize;
            idx < limit::RUNTIME_ACCOUNTS && (self.guarded_fixed[group] & (1u64 << idx)) != 0
        } else {
            let off = (signer_ref & !ROW_BIT) as usize;
            off < limit::BATCH_STRIDE && (self.guarded_row[group] & (1u16 << off)) != 0
        }
    }

    fn join(&mut self, other: &Self) {
        join_bank(&mut self.w64, &other.w64);
        join_bank(&mut self.w128, &other.w128);
        join_bank(&mut self.pk, &other.pk);
        join_bank(&mut self.bytes, &other.bytes);
        for g in 0..limit::ACCOUNT_GROUPS {
            self.guarded_fixed[g] &= other.guarded_fixed[g];
            self.guarded_row[g] &= other.guarded_row[g];
        }
        self.has_invoked &= other.has_invoked;
        self.has_set_return_data |= other.has_set_return_data;
        self.grant_state_clock_tainted |= other.grant_state_clock_tainted;
    }
}

fn join_bank(left: &mut [Option<Slot>], right: &[Option<Slot>]) {
    for (a, b) in left.iter_mut().zip(right.iter()) {
        *a = match (*a, *b) {
            (Some(sa), Some(sb)) if sa.ty == sb.ty => Some(Slot {
                ty: sa.ty,
                max_len: sa.max_len.max(sb.max_len),
                tainted: sa.tainted || sb.tainted,
            }),
            _ => None,
        };
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct CarriedMasks {
    w64: u64,
    w128: u32,
    pk: u32,
    bytes: u32,
}

impl CarriedMasks {
    fn set(&mut self, bank: u8, reg: u8) {
        match bank {
            BANK_W64 => self.w64 |= 1u64 << reg,
            BANK_W128 => self.w128 |= 1u32 << reg,
            BANK_PK => self.pk |= 1u32 << reg,
            BANK_BYTES => self.bytes |= 1u32 << reg,
            _ => {}
        }
    }

    fn or_assign(&mut self, other: Self) {
        self.w64 |= other.w64;
        self.w128 |= other.w128;
        self.pk |= other.pk;
        self.bytes |= other.bytes;
    }

    fn is_subset_of(self, other: Self) -> bool {
        (self.w64 & !other.w64) == 0
            && (self.w128 & !other.w128) == 0
            && (self.pk & !other.pk) == 0
            && (self.bytes & !other.bytes) == 0
    }
}

/// Independent `CapabilityManifest` fields derived by the reference checker.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ManifestCheck {
    pub cap_flags: u32,
    pub worst_case_vm_cu: u32,
    pub max_expanded_cpis: u8,
    pub max_cpi_accounts: u8,
    pub max_signer_slots: u8,
    pub max_writable_slots: u8,
    pub pinned_callee_count: u8,
    pub max_cpi_data_len: u16,
    pub callee_set_hash: [u8; 32],
}

/// What a data segment builds (names segment encoding violations by role).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    CpiData,
    Output,
    Seed,
    Sha256,
}

impl Role {
    fn literal_register(self) -> &'static str {
        match self {
            Role::CpiData => "cpi.segment-literal-register",
            Role::Output => "output.segment-literal-register",
            Role::Seed => "pda.segment-literal-register",
            Role::Sha256 => "sha256.segment-literal-register",
        }
    }

    fn register_fields(self) -> &'static str {
        match self {
            Role::CpiData => "cpi.segment-register-fields",
            Role::Output => "output.segment-register-fields",
            Role::Seed => "pda.segment-register-fields",
            Role::Sha256 => "sha256.segment-register-fields",
        }
    }
}

/// Where an instruction sits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Root,
    Rows,
    Count,
}

impl Scope {
    const fn in_loop(self) -> bool {
        !matches!(self, Scope::Root)
    }

    const fn in_row_loop(self) -> bool {
        matches!(self, Scope::Rows)
    }
}

/// A broken promise: dotted rule name, optional word PC, and detail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Violation {
    pub rule: &'static str,
    pub pc: Option<usize>,
    pub detail: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.pc {
            Some(pc) => write!(formatter, "[{}] at pc {}: {}", self.rule, pc, self.detail),
            None => write!(formatter, "[{}]: {}", self.rule, self.detail),
        }
    }
}

/// What the reference checker worked out about a program it accepts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Report {
    pub worst_case_cpis: usize,
    pub max_cpi_data_len: usize,
    pub worst_case_vm_cu: u32,
    pub total_instructions: usize,
    pub loops: usize,
    pub manifest: ManifestCheck,
    /// Broken encoding / unreferenced-record rules collected without masking later checks.
    pub notes: Vec<Violation>,
}

type Check<T = ()> = Result<T, Violation>;

fn fail<T>(rule: &'static str, pc: Option<usize>, detail: impl Into<String>) -> Check<T> {
    Err(Violation {
        rule,
        pc,
        detail: detail.into(),
    })
}

fn ensure(
    condition: bool,
    rule: &'static str,
    pc: Option<usize>,
    detail: impl FnOnce() -> String,
) -> Check {
    if condition {
        Ok(())
    } else {
        fail(rule, pc, detail())
    }
}

/// Scalar `ReadKind` `0..=9` -> `(Ty, byte_width)`.
pub const fn read_scalar_kind(kind: u8) -> Option<(Ty, usize)> {
    match kind {
        0 => Some((Ty::Bool, 1)),
        1 => Some((Ty::U64, 1)),
        2 => Some((Ty::U64, 2)),
        3 => Some((Ty::U64, 4)),
        4 => Some((Ty::I64, 4)),
        5 => Some((Ty::U64, 8)),
        6 => Some((Ty::I64, 8)),
        7 => Some((Ty::U128, 16)),
        8 => Some((Ty::I128, 16)),
        9 => Some((Ty::Pubkey, 32)),
        _ => None,
    }
}

/// `InputDescriptor.input_type` `1..=10` -> `Ty`.
pub const fn input_reg_type(input_type: u8) -> Option<Ty> {
    match input_type {
        1 => Some(Ty::Bool),
        2 | 3 | 4 | 6 => Some(Ty::U64),
        5 | 7 => Some(Ty::I64),
        8 => Some(Ty::U128),
        9 => Some(Ty::Pubkey),
        10 => Some(Ty::Bytes),
        _ => None,
    }
}

/// `DATA_REG_*` (`1..=11`) -> `(Ty, fixed_width)` (`0` for `DATA_REG_BYTES`).
pub const fn segment_reg_spec(kind: u8) -> Option<(Ty, usize)> {
    match kind {
        1 => Some((Ty::U64, 1)),
        2 => Some((Ty::U64, 2)),
        3 => Some((Ty::U64, 4)),
        4 => Some((Ty::I64, 4)),
        5 => Some((Ty::U64, 8)),
        6 => Some((Ty::I64, 8)),
        7 => Some((Ty::U128, 16)),
        8 => Some((Ty::I128, 16)),
        9 => Some((Ty::Pubkey, 32)),
        10 => Some((Ty::Bool, 1)),
        11 => Some((Ty::Bytes, 0)),
        _ => None,
    }
}

/// Checks `program` (whose encoded payload length is `payload_len`) using `self_program_id` and
/// `template_flags` (`0` or `TEMPLATE_FLAG_IMMUTABLE`).
pub fn check(
    program: &Program,
    payload_len: usize,
    self_program_id: &[u8; 32],
    template_flags: u8,
) -> Check<Report> {
    let mut checker = Checker::new(program, *self_program_id, template_flags);
    checker.header(payload_len)?;
    checker.records()?;
    checker.walk()?;
    checker.unreferenced()?;
    checker.finalize_manifest()?;
    Ok(checker.report)
}

/// Returns the environment on entry to root instruction at word `pc` (at `if_depth == 0`), or
/// `None` if `pc` is not reached at root `if_depth == 0`.
pub fn root_env_before(program: &Program, pc: usize) -> Option<Env> {
    let mut checker = Checker::new(program, [0; 32], 0);
    checker.probe = Some(pc);
    let _ = checker
        .header(0)
        .and_then(|_| checker.records())
        .and_then(|_| checker.walk());
    checker.probed
}

struct LoopCtx<'a> {
    pre_loop_env: &'a Env,
    written_carried: CarriedMasks,
    tainted_carried: CarriedMasks,
    wrote_grant_state: bool,
    grant_state_tainted: bool,
}

#[derive(Clone)]
struct IfFrame {
    if_pc: usize,
    target_pc: usize,
    in_else: bool,
    saved_env: Env,
    outer_cpis: usize,
    outer_cu: u32,
    then_cpis: usize,
    then_cu: u32,
}

struct Checker<'p> {
    p: &'p Program,
    fixed: usize,
    stride: usize,
    self_program_id: [u8; 32],
    template_flags: u8,
    report: Report,
    row_loops: usize,
    // Complete 5-table reference tracking.
    used_cpis: Vec<bool>,
    used_cpi_accounts: Vec<bool>,
    used_segments: Vec<bool>,
    used_consts: Vec<bool>,
    used_pubkeys: Vec<bool>,
    // Manifest facts.
    all_programs_pinned: bool,
    all_reads_pinned: bool,
    all_reads_discriminated: bool,
    any_cpi_is_self: bool,
    no_clock_branch: bool,
    no_clock: bool,
    no_unscanned_groups: bool,
    uses_introspection: bool,
    uses_emit: bool,
    uses_return_data: bool,
    uses_vault_signing: bool,
    uses_grant_state: bool,
    uses_dutch_bounty: bool,
    // Probe for negative mutations.
    probe: Option<usize>,
    probed: Option<Env>,
}

impl<'p> Checker<'p> {
    fn new(p: &'p Program, self_program_id: [u8; 32], template_flags: u8) -> Self {
        Self {
            p,
            fixed: p.header.fixed_accounts as usize,
            stride: p.header.batch_stride as usize,
            self_program_id,
            template_flags,
            report: Report::default(),
            row_loops: 0,
            used_cpis: vec![false; p.cpis.len()],
            used_cpi_accounts: vec![false; p.cpi_accounts.len()],
            used_segments: vec![false; p.segments.len()],
            used_consts: vec![false; p.consts_u64.len()],
            used_pubkeys: vec![false; p.pubkeys.len()],
            all_programs_pinned: true,
            all_reads_pinned: true,
            all_reads_discriminated: true,
            any_cpi_is_self: false,
            no_clock_branch: true,
            no_clock: true,
            no_unscanned_groups: true,
            uses_introspection: false,
            uses_emit: (p.header.flags & FLAG_EMIT_EVENT) != 0,
            uses_return_data: false,
            uses_vault_signing: false,
            uses_grant_state: false,
            uses_dutch_bounty: false,
            probe: None,
            probed: None,
        }
    }

    // ---- Header & limits ---------------------------------------------------------------------

    fn header(&self, payload_len: usize) -> Check {
        let h = &self.p.header;
        ensure(
            self.template_flags & !TEMPLATE_FLAG_IMMUTABLE == 0,
            "format.template-flags",
            None,
            || format!("{:#x}", self.template_flags),
        )?;
        ensure(payload_len <= limit::PAYLOAD, "format.payload-size", None, || {
            format!("{payload_len} bytes")
        })?;
        ensure(h.magic == crate::model::MAGIC, "format.magic", None, || {
            format!("{:?}", h.magic)
        })?;
        ensure(h.version == crate::model::VERSION, "format.version", None, || {
            h.version.to_string()
        })?;
        ensure(
            h.flags & !FLAG_EMIT_EVENT == 0,
            "format.header-flags",
            None,
            || format!("{:#x}", h.flags),
        )?;

        ensure(
            h.regs_w64 as usize <= limit::REGS_W64
                && h.regs_w128 as usize <= limit::REGS_W128
                && h.regs_pk as usize <= limit::REGS_PK
                && h.regs_bytes as usize <= limit::REGS_BYTES,
            "limits.registers",
            None,
            || {
                format!(
                    "w64={} w128={} pk={} bytes={}",
                    h.regs_w64, h.regs_w128, h.regs_pk, h.regs_bytes
                )
            },
        )?;
        ensure(
            h.carry_limit_w64 <= h.regs_w64
                && h.carry_limit_w128 <= h.regs_w128
                && h.carry_limit_pk <= h.regs_pk
                && h.carry_limit_bytes <= h.regs_bytes,
            "loops.carry-limit",
            None,
            || {
                format!(
                    "carry({},{},{},{}) > regs({},{},{},{})",
                    h.carry_limit_w64,
                    h.carry_limit_w128,
                    h.carry_limit_pk,
                    h.carry_limit_bytes,
                    h.regs_w64,
                    h.regs_w128,
                    h.regs_pk,
                    h.regs_bytes
                )
            },
        )?;
        ensure(
            h.const_u64_count as usize <= limit::CONSTS_U64,
            "limits.consts",
            None,
            || h.const_u64_count.to_string(),
        )?;
        ensure(
            h.pubkey_count as usize <= limit::PUBKEYS,
            "limits.pubkeys",
            None,
            || h.pubkey_count.to_string(),
        )?;
        ensure(
            h.cpi_count as usize <= limit::CPI_DESCRIPTORS,
            "limits.cpi-descriptors",
            None,
            || h.cpi_count.to_string(),
        )?;
        ensure(
            (1..=limit::CODE_WORDS).contains(&(h.code_word_count as usize)),
            "limits.code-words",
            None,
            || h.code_word_count.to_string(),
        )?;
        ensure(
            self.stride <= limit::BATCH_STRIDE,
            "limits.batch-stride",
            None,
            || self.stride.to_string(),
        )?;
        let max_rows = h.max_rows as usize;
        ensure(
            (self.stride == 0) == (max_rows == 0),
            "loops.batch-shape",
            None,
            || format!("stride {} with max_rows {}", self.stride, max_rows),
        )?;
        ensure(h.min_rows <= h.max_rows, "loops.min-rows", None, || {
            format!("min {} > max {}", h.min_rows, h.max_rows)
        })?;
        let runtime_accounts = self.fixed + self.stride * max_rows;
        ensure(
            runtime_accounts <= limit::RUNTIME_ACCOUNTS,
            "limits.runtime-accounts",
            None,
            || format!("{} + {} * {}", self.fixed, self.stride, max_rows),
        )?;
        let fixed_inputs = h.fixed_inputs as usize;
        let row_inputs = h.row_inputs as usize;
        ensure(
            row_inputs <= limit::ROW_INPUTS && fixed_inputs + row_inputs <= limit::INPUTS,
            "limits.inputs",
            None,
            || format!("{fixed_inputs} fixed + {row_inputs} row"),
        )?;
        ensure(
            row_inputs == 0 || self.stride > 0,
            "loops.row-inputs-need-batch",
            None,
            || format!("{row_inputs} row inputs without batch"),
        )?;
        let input_values = fixed_inputs + row_inputs * max_rows;
        ensure(
            input_values <= limit::INPUT_VALUES,
            "limits.input-values",
            None,
            || input_values.to_string(),
        )?;
        ensure(
            h.account_groups as usize <= limit::ACCOUNT_GROUPS,
            "limits.account-groups",
            None,
            || h.account_groups.to_string(),
        )
    }

    // ---- All table records, unconditionally (including dead/unreferenced records) ------------

    fn records(&mut self) -> Check {
        let p = self.p;
        let pk_len = p.pubkeys.len();
        let blob_len = p.blob.len();

        for (index, account) in p.accounts.iter().enumerate() {
            let detail = || format!("account {index}: {account:?}");
            let vault_ok = (account.flags & VAULT_SIGNER == 0)
                || (index < self.fixed && (account.flags & (SIGNER | EXECUTABLE)) == 0);
            ensure(
                account.flags & !ACCOUNT_FLAGS_MASK == 0
                    && (account.flags & WRITABILITY_MASK).count_ones() <= 1
                    && vault_ok
                    && account.reserved == [0; 3],
                "format.account",
                None,
                detail,
            )?;
            if account.address != NONE {
                ensure((account.address as usize) < pk_len, "format.account", None, detail)?;
                self.used_pubkeys[account.address as usize] = true;
            }
            if account.owner_a != NONE {
                ensure((account.owner_a as usize) < pk_len, "format.account", None, detail)?;
                self.used_pubkeys[account.owner_a as usize] = true;
            }
            if account.owner_b != NONE {
                ensure(
                    account.owner_a != NONE
                        && (account.owner_b as usize) < pk_len
                        && account.owner_b != account.owner_a,
                    "format.account",
                    None,
                    detail,
                )?;
                self.used_pubkeys[account.owner_b as usize] = true;
            }
            let disc_len = account.disc_len as usize;
            if disc_len == 0 {
                ensure(
                    account.disc_offset == 0 && account.disc_blob_offset == 0,
                    "format.account",
                    None,
                    detail,
                )?;
            } else {
                ensure(
                    disc_len <= limit::DISC_LEN
                        && account.disc_blob_offset as usize + disc_len <= blob_len
                        && account.disc_offset as usize + disc_len <= account.min_len as usize,
                    "format.account",
                    None,
                    detail,
                )?;
            }
        }

        for (index, input) in p.inputs.iter().enumerate() {
            let valid_len = if input.input_type == 10 {
                (1..=limit::INPUT_BYTES).contains(&(input.max_len as usize))
            } else {
                input.max_len == 0
            };
            ensure(
                input.reserved == 0
                    && input_reg_type(input.input_type).is_some()
                    && valid_len,
                "format.input",
                None,
                || format!("input {index}: {input:?}"),
            )?;
        }

        for (index, cpi) in p.cpis.iter().enumerate() {
            self.cpi_shape(index, cpi)?;
        }

        // Validate EVERY CpiAccountRecord unconditionally (fixes the BVM1 blind spot where dead
        // or unreferenced entries with 0xFF/0xFE or illegal flags were never checked).
        for (index, rec) in p.cpi_accounts.iter().enumerate() {
            let detail = || format!("cpi_account {index}: {rec:?}");
            ensure(
                rec.flags & !CPI_ACCOUNT_FLAGS_MASK == 0
                    && !(rec.flags & WRITABLE != 0 && rec.flags & DYNAMIC_WRITABLE != 0)
                    && !(rec.flags & SIGNER != 0 && rec.flags & VAULT_SIGNER != 0),
                "cpi-account.flags",
                None,
                detail,
            )?;
            let constraint = if rec.account & ROW_BIT == 0 {
                let idx = rec.account as usize;
                if idx < self.fixed {
                    p.accounts.get(idx)
                } else {
                    None
                }
            } else {
                let off = (rec.account & !ROW_BIT) as usize;
                if off < self.stride {
                    p.accounts.get(self.fixed + off)
                } else {
                    None
                }
            };
            let Some(constraint) = constraint else {
                return fail("cpi-account.undeclared", None, detail());
            };
            ensure(
                rec.flags & !constraint.flags == 0,
                "cpi-account.privilege",
                None,
                || {
                    format!(
                        "cpi_account {index} passes slot {:#x} with {:#x}, declared {:#x}",
                        rec.account, rec.flags, constraint.flags
                    )
                },
            )?;
        }

        Ok(())
    }

    fn cpi_shape(&self, index: usize, cpi: &Cpi) -> Check {
        let p = self.p;
        let detail = || format!("descriptor {index}: {cpi:?}");
        ensure(cpi.reserved == [0; 2], "format.cpi-reserved", None, detail)?;
        ensure(
            cpi.group == NONE || cpi.group < p.header.account_groups,
            "cpi.group-out-of-range",
            None,
            detail,
        )?;
        ensure(
            cpi.account_len as usize <= limit::CPI_ACCOUNTS,
            "limits.cpi-accounts",
            None,
            detail,
        )?;
        ensure(
            cpi.max_data_len as usize <= limit::CPI_DATA,
            "limits.cpi-data",
            None,
            detail,
        )?;
        ensure(
            cpi.account_start as usize + cpi.account_len as usize <= p.cpi_accounts.len(),
            "cpi.account-range",
            None,
            detail,
        )?;
        ensure(
            cpi.segment_start as usize + cpi.segment_len as usize <= p.segments.len(),
            "cpi.segment-range",
            None,
            detail,
        )
    }

    // ---- Bytecode walk -----------------------------------------------------------------------

    fn walk(&mut self) -> Check {
        let mut env = Env::new(&self.p.header);
        let (expanded_cpis, body_cu) =
            self.walk_block(0, self.p.code.len(), Scope::Root, 0, &mut env, None, true)?;

        ensure(
            (1..=limit::VM_INSTRUCTIONS).contains(&self.report.total_instructions),
            "limits.instructions",
            None,
            || self.report.total_instructions.to_string(),
        )?;
        ensure(
            (self.stride == 0) == (self.row_loops == 0),
            "loops.batch-needs-foreach",
            None,
            || format!("stride {} with {} FOREACH loops", self.stride, self.row_loops),
        )?;
        ensure(
            expanded_cpis <= limit::EXPANDED_CPIS,
            "limits.cpis",
            None,
            || format!("{expanded_cpis} CPIs in the worst case"),
        )?;

        let worst_accounts = self.fixed + self.stride * self.p.header.max_rows as usize;
        let base_cu = 600u32.saturating_add(40u32.saturating_mul(worst_accounts as u32));
        let total_cu = base_cu
            .checked_add(body_cu)
            .ok_or_else(|| Violation {
                rule: "limits.wc-cu",
                pc: None,
                detail: "CU overflow".into(),
            })?;
        ensure(
            total_cu <= limit::WORST_CASE_VM_CU,
            "limits.wc-cu",
            None,
            || format!("{total_cu} > {}", limit::WORST_CASE_VM_CU),
        )?;

        self.report.worst_case_cpis = expanded_cpis;
        self.report.worst_case_vm_cu = total_cu;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_block(
        &mut self,
        start_pc: usize,
        end_pc: usize,
        scope: Scope,
        base_if_depth: usize,
        env: &mut Env,
        mut loop_ctx: Option<&mut LoopCtx<'_>>,
        count_instructions: bool,
    ) -> Check<(usize, u32)> {
        let code = &self.p.code;
        let mut if_stack: Vec<IfFrame> = Vec::with_capacity(limit::IF_DEPTH);
        let mut pc = start_pc;
        let mut cur_cpis = 0usize;
        let mut cur_cu = 0u32;

        while pc < end_pc {
            if scope == Scope::Root && if_stack.is_empty() && self.probe == Some(pc) {
                self.probed = Some(env.clone());
            }
            let cur_limit = if_stack.last().map_or(end_pc, |f| f.target_pc);
            let w0 = code[pc];
            let Some(wlen) = word_len(w0) else {
                return fail("format.unknown-opcode", Some(pc), format!("w0={w0:#x}"));
            };
            let next_pc = pc + wlen;
            ensure(next_pc <= end_pc, "format.truncated-instruction", Some(pc), || {
                format!("ends at {next_pc} of {end_pc}")
            })?;
            let w1 = if wlen >= 2 { code[pc + 1] } else { 0 };
            let w2 = if wlen >= 3 { code[pc + 2] } else { 0 };

            check_canonical_word(w0, w1, w2, pc)?;
            let (opcode, f1, f2, f3) = unpack_b4(w0);

            if !if_stack.is_empty() && pc == cur_limit {
                let parent_limit = if if_stack.len() >= 2 {
                    if_stack[if_stack.len() - 2].target_pc
                } else {
                    end_pc
                };
                let top = if_stack.last_mut().expect("non-empty");
                match opcode {
                    op::ELSE => {
                        ensure(!top.in_else, "branch.duplicate-else", Some(pc), String::new)?;
                        if count_instructions {
                            self.report.total_instructions += 1;
                            ensure(
                                self.report.total_instructions <= limit::VM_INSTRUCTIONS,
                                "limits.instructions",
                                Some(pc),
                                || self.report.total_instructions.to_string(),
                            )?;
                        }
                        let skip = u16::from_le_bytes([f2, f3]) as usize;
                        let endif_pc = pc + skip - 1;
                        ensure(
                            endif_pc < parent_limit && (code[endif_pc] & 0xFF) as u8 == op::ENDIF,
                            "branch.bad-else-target",
                            Some(pc),
                            || format!("target {endif_pc} limit {parent_limit}"),
                        )?;
                        core::mem::swap(env, &mut top.saved_env);
                        top.then_cpis = cur_cpis;
                        top.then_cu = cur_cu;
                        top.in_else = true;
                        top.target_pc = endif_pc;
                        cur_cpis = 0;
                        cur_cu = 0;
                        pc = next_pc;
                        continue;
                    }
                    op::ENDIF => {
                        if count_instructions {
                            self.report.total_instructions += 1;
                            ensure(
                                self.report.total_instructions <= limit::VM_INSTRUCTIONS,
                                "limits.instructions",
                                Some(pc),
                                || self.report.total_instructions.to_string(),
                            )?;
                        }
                        let frame = if_stack.pop().expect("non-empty");
                        env.join(&frame.saved_env);
                        let branch_cpis = frame.then_cpis.max(cur_cpis);
                        let branch_cu = 30u32
                            .checked_add(frame.then_cu.max(cur_cu))
                            .ok_or_else(|| Violation {
                                rule: "limits.wc-cu",
                                pc: Some(pc),
                                detail: "CU overflow".into(),
                            })?;
                        cur_cpis = frame.outer_cpis + branch_cpis;
                        cur_cu = frame.outer_cu.checked_add(branch_cu).ok_or_else(|| Violation {
                            rule: "limits.wc-cu",
                            pc: Some(pc),
                            detail: "CU overflow".into(),
                        })?;
                        pc = next_pc;
                        continue;
                    }
                    _ => {
                        return fail(
                            "branch.bad-target",
                            Some(top.if_pc),
                            format!("expected ELSE/ENDIF at {pc}, got opcode {opcode}"),
                        );
                    }
                }
            }

            if !if_stack.is_empty() && next_pc > cur_limit {
                return fail(
                    "branch.straddle",
                    Some(if_stack.last().unwrap().if_pc),
                    format!("instruction at {pc}..{next_pc} crosses {cur_limit}"),
                );
            }

            if count_instructions {
                self.report.total_instructions += 1;
                ensure(
                    self.report.total_instructions <= limit::VM_INSTRUCTIONS,
                    "limits.instructions",
                    Some(pc),
                    || self.report.total_instructions.to_string(),
                )?;
            }

            match opcode {
                op::IF => {
                    ensure(
                        base_if_depth + if_stack.len() < limit::IF_DEPTH,
                        "branch.depth",
                        Some(pc),
                        String::new,
                    )?;
                    let cond = self.require_reg(env, BANK_W64, f1, Ty::Bool, pc)?;
                    if cond.tainted {
                        self.no_clock_branch = false;
                    }
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    let target_pc = pc + skip - 1;
                    ensure(target_pc < cur_limit, "branch.target-oob", Some(pc), || {
                        format!("{target_pc} >= {cur_limit}")
                    })?;
                    let target_op = (code[target_pc] & 0xFF) as u8;
                    ensure(
                        target_op == op::ELSE || target_op == op::ENDIF,
                        "branch.bad-if-target",
                        Some(pc),
                        || format!("target {target_pc} opcode {target_op}"),
                    )?;
                    if_stack.push(IfFrame {
                        if_pc: pc,
                        target_pc,
                        in_else: false,
                        saved_env: env.clone(),
                        outer_cpis: cur_cpis,
                        outer_cu: cur_cu,
                        then_cpis: 0,
                        then_cu: 0,
                    });
                    cur_cpis = 0;
                    cur_cu = 0;
                    pc = next_pc;
                }
                op::ELSE | op::ENDIF => {
                    return fail("branch.stray", Some(pc), format!("opcode {opcode}"));
                }
                op::FOREACH | op::REPEAT => {
                    ensure(!scope.in_loop(), "loops.nested", Some(pc), String::new)?;
                    self.report.loops += 1;
                    ensure(
                        self.report.loops <= limit::LOOPS,
                        "loops.count",
                        Some(pc),
                        || self.report.loops.to_string(),
                    )?;
                    let (loop_scope, max_passes, body_words) = if opcode == op::FOREACH {
                        ensure(self.stride > 0, "loops.foreach-needs-batch", Some(pc), String::new)?;
                        self.row_loops += 1;
                        (
                            Scope::Rows,
                            self.p.header.max_rows as usize,
                            u16::from_le_bytes([f2, f3]) as usize,
                        )
                    } else {
                        let cnt = self.require_reg(env, BANK_W64, f1, Ty::U64, pc)?;
                        if cnt.tainted {
                            self.no_clock_branch = false;
                        }
                        let (w1_0, w1_1, _, _) = unpack_b4(w1);
                        (
                            Scope::Count,
                            f2 as usize,
                            u16::from_le_bytes([w1_0, w1_1]) as usize,
                        )
                    };
                    let body_start = next_pc;
                    let body_end = body_start + body_words;
                    ensure(body_end <= cur_limit, "loops.body-out-of-range", Some(pc), || {
                        format!("{body_end} > {cur_limit}")
                    })?;

                    let (loop_cpis, loop_cu) = self.walk_loop(
                        body_start,
                        body_end,
                        loop_scope,
                        max_passes,
                        base_if_depth + if_stack.len(),
                        env,
                    )?;
                    cur_cpis += loop_cpis;
                    cur_cu = cur_cu.checked_add(loop_cu).ok_or_else(|| Violation {
                        rule: "limits.wc-cu",
                        pc: Some(pc),
                        detail: "CU overflow".into(),
                    })?;
                    pc = body_end;
                }
                _ => {
                    let (inst_cpis, inst_cu) = self.step(
                        w0,
                        w1,
                        w2,
                        pc,
                        scope,
                        env,
                        loop_ctx.as_deref_mut(),
                    )?;
                    cur_cpis += inst_cpis;
                    cur_cu = cur_cu.checked_add(inst_cu).ok_or_else(|| Violation {
                        rule: "limits.wc-cu",
                        pc: Some(pc),
                        detail: "CU overflow".into(),
                    })?;
                    pc = next_pc;
                }
            }
        }

        if let Some(frame) = if_stack.last() {
            return fail("branch.unclosed", Some(frame.if_pc), "missing ENDIF");
        }
        Ok((cur_cpis, cur_cu))
    }

    fn walk_loop(
        &mut self,
        body_start: usize,
        body_end: usize,
        loop_scope: Scope,
        max_passes: usize,
        base_if_depth: usize,
        env: &mut Env,
    ) -> Check<(usize, u32)> {
        let pre_loop_env = env.clone();
        let pre_taint = pre_loop_env.carried_taint(&self.p.header);
        let pre_grant_tainted = pre_loop_env.grant_state_clock_tainted;

        let mut body_env = pre_loop_env.clone();
        body_env.clear_scratch(&self.p.header);
        let mut ctx = LoopCtx {
            pre_loop_env: &pre_loop_env,
            written_carried: CarriedMasks::default(),
            tainted_carried: CarriedMasks::default(),
            wrote_grant_state: false,
            grant_state_tainted: false,
        };
        let (body_cpis, body_cu) = self.walk_block(
            body_start,
            body_end,
            loop_scope,
            base_if_depth,
            &mut body_env,
            Some(&mut ctx),
            true,
        )?;

        let mut total_taint = pre_taint;
        total_taint.or_assign(ctx.tainted_carried);
        let mut total_grant_tainted =
            pre_grant_tainted || body_env.grant_state_clock_tainted || ctx.grant_state_tainted;

        if self.no_clock_branch
            && (!total_taint.is_subset_of(pre_taint)
                || (total_grant_tainted && !pre_grant_tainted))
        {
            let mut pass2_env = pre_loop_env.clone();
            pass2_env.clear_scratch(&self.p.header);
            pass2_env.apply_carried_taint(&self.p.header, total_taint);
            pass2_env.grant_state_clock_tainted = total_grant_tainted;
            let mut ctx2 = LoopCtx {
                pre_loop_env: &pre_loop_env,
                written_carried: CarriedMasks::default(),
                tainted_carried: CarriedMasks::default(),
                wrote_grant_state: false,
                grant_state_tainted: false,
            };
            let _ = self.walk_block(
                body_start,
                body_end,
                loop_scope,
                base_if_depth,
                &mut pass2_env,
                Some(&mut ctx2),
                false,
            )?;
            let mut after2 = total_taint;
            after2.or_assign(ctx2.tainted_carried);
            let after2_grant_tainted = total_grant_tainted
                || pass2_env.grant_state_clock_tainted
                || ctx2.grant_state_tainted;

            if self.no_clock_branch
                && (!after2.is_subset_of(total_taint)
                    || (after2_grant_tainted && !total_grant_tainted))
            {
                let mut conservative = after2;
                conservative.or_assign(ctx.written_carried);
                let conservative_grant_tainted = after2_grant_tainted || ctx.wrote_grant_state;
                let mut pass3_env = pre_loop_env.clone();
                pass3_env.clear_scratch(&self.p.header);
                pass3_env.apply_carried_taint(&self.p.header, conservative);
                pass3_env.grant_state_clock_tainted = conservative_grant_tainted;
                let mut ctx3 = LoopCtx {
                    pre_loop_env: &pre_loop_env,
                    written_carried: CarriedMasks::default(),
                    tainted_carried: CarriedMasks::default(),
                    wrote_grant_state: false,
                    grant_state_tainted: false,
                };
                let _ = self.walk_block(
                    body_start,
                    body_end,
                    loop_scope,
                    base_if_depth,
                    &mut pass3_env,
                    Some(&mut ctx3),
                    false,
                )?;
                total_taint = conservative;
                total_grant_tainted = conservative_grant_tainted;
            } else {
                total_taint = after2;
                total_grant_tainted = after2_grant_tainted;
            }
        }

        *env = pre_loop_env;
        env.apply_carried_taint(&self.p.header, total_taint);
        env.grant_state_clock_tainted = total_grant_tainted;
        env.clear_scratch(&self.p.header);

        let loop_cpis = body_cpis * max_passes;
        let per_pass_cu = 30u32.checked_add(body_cu).ok_or_else(|| Violation {
            rule: "limits.wc-cu",
            pc: Some(body_start),
            detail: "CU overflow".into(),
        })?;
        let loop_cu = 60u32
            .checked_add(
                per_pass_cu
                    .checked_mul(max_passes as u32)
                    .ok_or_else(|| Violation {
                        rule: "limits.wc-cu",
                        pc: Some(body_start),
                        detail: "CU overflow".into(),
                    })?,
            )
            .ok_or_else(|| Violation {
                rule: "limits.wc-cu",
                pc: Some(body_start),
                detail: "CU overflow".into(),
            })?;
        Ok((loop_cpis, loop_cu))
    }

    // ---- One instruction ---------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        w0: u32,
        w1: u32,
        w2: u32,
        pc: usize,
        scope: Scope,
        env: &mut Env,
        loop_ctx: Option<&mut LoopCtx<'_>>,
    ) -> Check<(usize, u32)> {
        let p = self.p;
        let at = Some(pc);
        let (opcode, f1, f2, f3) = unpack_b4(w0);
        let (_, dst_r3, a_r3, b_r3, sub_r3) = unpack_r3(w0);
        let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

        let mut cpis = 0usize;
        let mut extra_len = 0usize;

        match opcode {
            op::LOAD_INPUT => {
                let fixed_inputs = p.header.fixed_inputs as usize;
                let idx = if f2 & ROW_BIT == 0 {
                    ensure(
                        (f2 as usize) < fixed_inputs,
                        "inputs.fixed-out-of-range",
                        at,
                        || format!("input {} of {fixed_inputs}", f2),
                    )?;
                    f2 as usize
                } else {
                    ensure(
                        scope.in_row_loop(),
                        "inputs.row-outside-foreach",
                        at,
                        || format!("{scope:?}"),
                    )?;
                    let off = (f2 & !ROW_BIT) as usize;
                    ensure(
                        off < p.header.row_inputs as usize,
                        "inputs.row-out-of-range",
                        at,
                        || format!("row input {off} of {}", p.header.row_inputs),
                    )?;
                    fixed_inputs + off
                };
                let inp = p.inputs[idx];
                let ty = input_reg_type(inp.input_type).expect("records() checked input_type");
                self.write_reg(
                    env,
                    f1,
                    Slot {
                        ty,
                        max_len: if inp.input_type == 10 {
                            inp.max_len as usize
                        } else {
                            0
                        },
                        tainted: false,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::CONST => match f1 {
                0 => {
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Bool,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                1 | 2 => {
                    ensure(
                        (f3 as usize) < p.consts_u64.len(),
                        "bounds.const",
                        at,
                        || format!("const {} of {}", f3, p.consts_u64.len()),
                    )?;
                    self.used_consts[f3 as usize] = true;
                    let ty = if f1 == 1 { Ty::U64 } else { Ty::I64 };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                3 => {
                    ensure(
                        (f3 as usize) < p.pubkeys.len(),
                        "bounds.pubkey",
                        at,
                        || format!("pubkey {} of {}", f3, p.pubkeys.len()),
                    )?;
                    self.used_pubkeys[f3 as usize] = true;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Pubkey,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                4 | 5 => {
                    let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    ensure(
                        len == 16 && off + len <= p.blob.len(),
                        "bounds.blob",
                        at,
                        || format!("{off}+{len} of {}", p.blob.len()),
                    )?;
                    let ty = if f1 == 4 { Ty::U128 } else { Ty::I128 };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                6 => {
                    let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    ensure(
                        len <= limit::RETURN_DATA && off + len <= p.blob.len(),
                        "bounds.blob",
                        at,
                        || format!("{off}+{len} of {}", p.blob.len()),
                    )?;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Bytes,
                            max_len: len,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                _ => return fail("format.const-kind", at, f1.to_string()),
            },

            op::MOVE => {
                let src = self.require_any(env, f1, f3, pc)?;
                self.write_reg(env, f2, src, loop_ctx, pc)?;
            }

            op::ALU_64 => {
                let imm = (sub_r3 & 0x20) != 0;
                let alu = sub_r3 & 0x1F;
                let (in_a, in_b, out_ty) = match alu {
                    0..=11 => (Ty::U64, Some(Ty::U64), Ty::U64),
                    12..=18 => (Ty::I64, Some(Ty::I64), Ty::I64),
                    19..=20 => (Ty::Bool, Some(Ty::Bool), Ty::Bool),
                    21 => (Ty::Bool, None, Ty::Bool),
                    22 => (Ty::U64, None, Ty::I64),
                    23 => (Ty::I64, None, Ty::U64),
                    24 => (Ty::I64, None, Ty::I64),
                    25 => (Ty::I64, None, Ty::U64),
                    _ => return fail("format.alu64-op", at, alu.to_string()),
                };
                let sa = self.require_reg(env, BANK_W64, a_r3, in_a, pc)?;
                let mut tainted = sa.tainted;
                if let Some(b_ty) = in_b {
                    if !imm {
                        tainted |= self.require_reg(env, BANK_W64, b_r3, b_ty, pc)?.tainted;
                    }
                }
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: out_ty,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::ALU_128 => {
                let imm = (sub_r3 & 0x20) != 0;
                let alu = sub_r3 & 0x1F;
                let (in_a, in_b, out_ty) = match alu {
                    0..=6 | 9..=11 => (Ty::U128, Some(Ty::U128), Ty::U128),
                    7..=8 => (Ty::U128, Some(Ty::U64), Ty::U128),
                    12..=18 => (Ty::I128, Some(Ty::I128), Ty::I128),
                    19 => (Ty::U64, None, Ty::U128),
                    20 => (Ty::I64, None, Ty::U128),
                    21 => (Ty::U64, None, Ty::I128),
                    22 => (Ty::I64, None, Ty::I128),
                    23 => (Ty::U128, None, Ty::U64),
                    24 => (Ty::U128, None, Ty::I64),
                    25 => (Ty::I128, None, Ty::I64),
                    26 => (Ty::I128, None, Ty::U64),
                    27 => (Ty::U128, None, Ty::I128),
                    28 => (Ty::I128, None, Ty::U128),
                    29 => (Ty::I128, None, Ty::I128),
                    30 => (Ty::I128, None, Ty::U128),
                    _ => return fail("format.alu128-op", at, alu.to_string()),
                };
                let sa = self.require_reg(env, in_a.bank(), a_r3, in_a, pc)?;
                let mut tainted = sa.tainted;
                if let Some(b_ty) = in_b {
                    if !imm {
                        tainted |= self.require_reg(env, b_ty.bank(), b_r3, b_ty, pc)?.tainted;
                    }
                }
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: out_ty,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::MUL_DIV => {
                let is_u128 = (f1 & 2) != 0;
                let (bank, ty) = if is_u128 {
                    (BANK_W128, Ty::U128)
                } else {
                    (BANK_W64, Ty::U64)
                };
                let sa = self.require_reg(env, bank, f3, ty, pc)?;
                let sb = self.require_reg(env, bank, w1_0, ty, pc)?;
                let sc = self.require_reg(env, bank, w1_1, ty, pc)?;
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted: sa.tainted || sb.tainted || sc.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::POW10 => {
                let exp = self.require_reg(env, BANK_W64, f3, Ty::U64, pc)?;
                let ty = if f1 == 1 { Ty::U64 } else { Ty::U128 };
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted: exp.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::SIGNED_DELTA => {
                let (in_ty, out_ty) = match sub_r3 {
                    0 => (Ty::U64, Ty::I64),
                    1 => (Ty::U64, Ty::I128),
                    2 => (Ty::I64, Ty::I128),
                    3 => (Ty::U128, Ty::I128),
                    _ => return fail("format.signed-delta-mode", at, sub_r3.to_string()),
                };
                let sa = self.require_reg(env, in_ty.bank(), a_r3, in_ty, pc)?;
                let sb = self.require_reg(env, in_ty.bank(), b_r3, in_ty, pc)?;
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: out_ty,
                        max_len: 0,
                        tainted: sa.tainted || sb.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::CMP_64 => {
                let signed = (sub_r3 & 0x08) != 0;
                let is_bool = (sub_r3 & 0x10) != 0;
                let imm = (sub_r3 & 0x20) != 0;
                let ty = if is_bool {
                    Ty::Bool
                } else if signed {
                    Ty::I64
                } else {
                    Ty::U64
                };
                let sa = self.require_reg(env, BANK_W64, a_r3, ty, pc)?;
                let mut tainted = sa.tainted;
                if !imm {
                    tainted |= self.require_reg(env, BANK_W64, b_r3, ty, pc)?.tainted;
                }
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: Ty::Bool,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::CMP_128 => {
                let signed = (sub_r3 & 0x08) != 0;
                let imm = (sub_r3 & 0x20) != 0;
                let ty = if signed { Ty::I128 } else { Ty::U128 };
                let sa = self.require_reg(env, BANK_W128, a_r3, ty, pc)?;
                let mut tainted = sa.tainted;
                if !imm {
                    tainted |= self.require_reg(env, BANK_W128, b_r3, ty, pc)?.tainted;
                }
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: Ty::Bool,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::EQ_FIXED => {
                let is_bytes = (sub_r3 & 1) != 0;
                let (bank, ty) = if is_bytes {
                    (BANK_BYTES, Ty::Bytes)
                } else {
                    (BANK_PK, Ty::Pubkey)
                };
                let sa = self.require_reg(env, bank, a_r3, ty, pc)?;
                let sb = self.require_reg(env, bank, b_r3, ty, pc)?;
                if is_bytes {
                    extra_len = sa.max_len.max(sb.max_len);
                }
                self.write_reg(
                    env,
                    dst_r3,
                    Slot {
                        ty: Ty::Bool,
                        max_len: 0,
                        tainted: sa.tainted || sb.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::SELECT => {
                let cond = self.require_reg(env, BANK_W64, f3, Ty::Bool, pc)?;
                let st = self.require_any(env, f1, w1_0, pc)?;
                let sf = self.require_any(env, f1, w1_1, pc)?;
                ensure(st.ty == sf.ty, "types.mismatch", at, || {
                    format!("select {:?} vs {:?}", st.ty, sf.ty)
                })?;
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty: st.ty,
                        max_len: st.max_len.max(sf.max_len),
                        tainted: cond.tainted || st.tainted || sf.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::REQUIRE => {
                self.require_reg(env, BANK_W64, f1, Ty::Bool, pc)?;
            }

            op::BREAK_IF => {
                ensure(scope.in_loop(), "loops.break-outside-loop", at, String::new)?;
                let cond = self.require_reg(env, BANK_W64, f1, Ty::Bool, pc)?;
                if cond.tainted {
                    self.no_clock_branch = false;
                }
            }

            op::ACCOUNT_META => match f1 {
                0..=5 => {
                    self.account(f3, scope, pc)?;
                    let ty = match f1 {
                        0 | 1 => Ty::Pubkey,
                        2 | 3 => Ty::U64,
                        _ => Ty::Bool,
                    };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                6 => {
                    ensure(scope.in_loop(), "loops.index-outside-loop", at, String::new)?;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::U64,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                7 => {
                    ensure(
                        f3 < p.header.account_groups,
                        "groups.undeclared",
                        at,
                        || format!("group {} of {}", f3, p.header.account_groups),
                    )?;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::U64,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                8..=10 => {
                    self.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Pubkey,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                11 | 13 | 14 => {
                    self.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::U64,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                12 => {
                    self.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::I64,
                            max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
                _ => return fail("format.account-meta-sub", at, f1.to_string()),
            },

            op::READ_ACCOUNT => {
                let constraint = self.account(f3, scope, pc)?;
                if constraint.address == NONE && constraint.owner_a == NONE {
                    self.all_reads_pinned = false;
                }
                if constraint.address == NONE && constraint.disc_len == 0 {
                    self.all_reads_discriminated = false;
                }
                let kind = f1 & 0x0F;
                let dyn_off = (f1 & 0x80) != 0;
                let dyn_len = (f1 & 0x40) != 0;
                let mut tainted = false;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted;
                }
                if kind == 10 {
                    let safe_borrow = (constraint.flags & STRICT_READONLY) != 0
                        || (p.cpis.is_empty()
                            && (constraint.flags & (WRITABLE | DYNAMIC_WRITABLE)) == 0);
                    ensure(
                        safe_borrow,
                        "bytes.writable-account",
                        at,
                        || format!("account {:#x} flags {:#x}", f3, constraint.flags),
                    )?;
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, Ty::U64, pc)?.tainted;
                        limit::RETURN_DATA
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        ensure(
                            (1..=limit::RETURN_DATA).contains(&static_len),
                            "limits.byte-read",
                            at,
                            || static_len.to_string(),
                        )?;
                        if !dyn_off {
                            let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                            ensure(
                                off + static_len <= constraint.min_len as usize,
                                "bounds.fixed-read",
                                at,
                                || format!("{off}+{static_len} > {}", constraint.min_len),
                            )?;
                        }
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Bytes,
                            max_len,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                } else {
                    let Some((ty, width)) = read_scalar_kind(kind) else {
                        return fail("format.read-kind", at, kind.to_string());
                    };
                    if !dyn_off {
                        let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                        ensure(
                            off + width <= constraint.min_len as usize,
                            "bounds.fixed-read",
                            at,
                            || format!("{off}+{width} > {}", constraint.min_len),
                        )?;
                    }
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
            }

            op::REVALIDATE_ACCOUNT => {
                self.account(f1, scope, pc)?;
            }

            op::READ_BYTES => {
                let src = self.require_reg(env, BANK_BYTES, f3, Ty::Bytes, pc)?;
                let kind = f1 & 0x0F;
                let dyn_off = (f1 & 0x80) != 0;
                let Some((ty, _)) = read_scalar_kind(kind) else {
                    return fail("format.read-kind", at, kind.to_string());
                };
                let mut tainted = src.tainted;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted;
                }
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::SLICE_BYTES => {
                let src = self.require_reg(env, BANK_BYTES, f3, Ty::Bytes, pc)?;
                let dyn_off = (f1 & 1) != 0;
                let dyn_len = (f1 & 2) != 0;
                let mut tainted = src.tainted;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted;
                }
                let max_len = if dyn_len {
                    tainted |= self.require_reg(env, BANK_W64, w1_2, Ty::U64, pc)?.tainted;
                    src.max_len
                } else {
                    let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    ensure(
                        static_len <= limit::RETURN_DATA,
                        "limits.slice-bytes",
                        at,
                        || static_len.to_string(),
                    )?;
                    src.max_len.min(static_len)
                };
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty: Ty::Bytes,
                        max_len,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::BYTES_LEN => {
                let src = self.require_reg(env, BANK_BYTES, f2, Ty::Bytes, pc)?;
                self.write_reg(
                    env,
                    f1,
                    Slot {
                        ty: Ty::U64,
                        max_len: 0,
                        tainted: src.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::CAPTURE_RETURN_DATA => {
                self.uses_return_data = true;
                if f2 == NONE {
                    ensure(
                        env.has_invoked,
                        "return-data.no-prior-invoke",
                        at,
                        String::new,
                    )?;
                } else {
                    let prog = self.account(f2, scope, pc)?;
                    ensure(
                        prog.flags & EXECUTABLE != 0,
                        "return-data.program-not-executable",
                        at,
                        || format!("account {:#x}", f2),
                    )?;
                }
                self.write_reg(
                    env,
                    f1,
                    Slot {
                        ty: Ty::Bytes,
                        max_len: limit::RETURN_DATA,
                        tainted: false,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::SHA256 => {
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                ensure(
                    (1..=limit::SHA256_SEGMENTS).contains(&seg_len),
                    "limits.sha256-segments",
                    at,
                    || seg_len.to_string(),
                )?;
                let (max_bytes, tainted) = self.segment_run(
                    seg_start,
                    seg_len,
                    env,
                    limit::RETURN_DATA,
                    pc,
                    Role::Sha256,
                )?;
                extra_len = max_bytes;
                self.write_reg(
                    env,
                    f1,
                    Slot {
                        ty: Ty::Pubkey,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::VERIFY_MERKLE => {
                let leaf = self.require_reg(env, BANK_PK, f3, Ty::Pubkey, pc)?;
                let root = self.require_reg(env, BANK_PK, w1_0, Ty::Pubkey, pc)?;
                let proof = self.require_reg(env, BANK_BYTES, w1_1, Ty::Bytes, pc)?;
                extra_len = proof.max_len;
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty: Ty::Bool,
                        max_len: 0,
                        tainted: leaf.tainted || root.tainted || proof.tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::DERIVE_PDA | op::CREATE_PDA => {
                let prog = self.account(f3, scope, pc)?;
                ensure(
                    prog.flags & EXECUTABLE != 0,
                    "accounts.pda-program-not-executable",
                    at,
                    || format!("account {:#x}", f3),
                )?;
                if prog.address == NONE {
                    self.all_programs_pinned = false;
                }
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let seg_len = w1_2 as usize;
                ensure(
                    (1..=limit::PDA_SEEDS).contains(&seg_len)
                        && seg_start + seg_len <= p.segments.len(),
                    "limits.pda-seeds",
                    at,
                    || format!("{seg_start}+{seg_len}"),
                )?;
                let mut tainted = false;
                if opcode == op::CREATE_PDA {
                    tainted |= self.require_reg(env, BANK_W64, w1_3, Ty::U64, pc)?.tainted;
                }
                for offset in 0..seg_len {
                    let idx = seg_start + offset;
                    self.used_segments[idx] = true;
                    let (seed_len, seg_tainted) = self.segment(idx, env, pc, Role::Seed)?;
                    ensure(
                        seed_len <= limit::PDA_SEED_LEN,
                        "limits.pda-seed-len",
                        at,
                        || format!("seed {offset} max {seed_len}"),
                    )?;
                    tainted |= seg_tainted;
                }
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty: Ty::Pubkey,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::CLOCK => {
                self.no_clock = false;
                let ty = if f1 == 1 { Ty::I64 } else { Ty::U64 };
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted: true,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::IX_META => {
                self.require_sysvar(f3, pc)?;
                self.uses_introspection = true;
                let (ty, tainted) = match f1 {
                    0 | 1 => (Ty::U64, false),
                    2 => (
                        Ty::Pubkey,
                        self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted,
                    ),
                    3 | 6 => (
                        Ty::U64,
                        self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted,
                    ),
                    4 => {
                        let a = self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?;
                        let b = self.require_reg(env, BANK_W64, w1_1, Ty::U64, pc)?;
                        (Ty::Pubkey, a.tainted || b.tainted)
                    }
                    5 => {
                        let a = self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?;
                        let b = self.require_reg(env, BANK_W64, w1_1, Ty::U64, pc)?;
                        (Ty::U64, a.tainted || b.tainted)
                    }
                    _ => return fail("format.ix-meta-sub", at, f1.to_string()),
                };
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::IX_READ => {
                self.require_sysvar(f3, pc)?;
                self.uses_introspection = true;
                let s_ix = self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?;
                let s_off = self.require_reg(env, BANK_W64, w1_1, Ty::U64, pc)?;
                let mut tainted = s_ix.tainted || s_off.tainted;
                let kind = f1 & 0x0F;
                let dyn_len = (f1 & 0x40) != 0;
                if kind == 10 {
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, Ty::U64, pc)?.tainted;
                        limit::RETURN_DATA
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        ensure(
                            (1..=limit::RETURN_DATA).contains(&static_len),
                            "limits.byte-read",
                            at,
                            || static_len.to_string(),
                        )?;
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Bytes,
                            max_len,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                } else {
                    let Some((ty, _)) = read_scalar_kind(kind) else {
                        return fail("format.read-kind", at, kind.to_string());
                    };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
            }

            op::INVOKE | op::INVOKE_VAULT_SIGNED => {
                ensure(
                    !env.has_set_return_data,
                    "output.return-data-before-call",
                    at,
                    String::new,
                )?;
                if f2 != NONE {
                    let cond = self.require_reg(env, BANK_W64, f2, Ty::Bool, pc)?;
                    if cond.tainted {
                        self.no_clock_branch = false;
                    }
                }
                let is_vault_signed = opcode == op::INVOKE_VAULT_SIGNED;
                self.invoke(f1 as usize, scope, env, pc, is_vault_signed)?;
                if is_vault_signed {
                    self.uses_vault_signing = true;
                }
                env.has_invoked = true;
                cpis = 1;
            }

            op::GUARD_SIGNER_GROUP => {
                let group = f2 as usize;
                ensure(
                    group < p.header.account_groups as usize,
                    "groups.undeclared",
                    at,
                    || format!("group {group} of {}", p.header.account_groups),
                )?;
                self.account(f3, scope, pc)?;
                let allowed_mask = (w1 as u64) | ((w2 as u64) << 32);
                let valid_bits = if scope.in_row_loop() {
                    self.fixed + self.stride
                } else {
                    self.fixed
                };
                let valid_mask = if valid_bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << valid_bits) - 1
                };
                ensure(
                    allowed_mask & !valid_mask == 0,
                    "groups.disallowed-mask",
                    at,
                    || format!("mask {allowed_mask:#x} outside valid bits 0..{valid_bits}"),
                )?;
                if (f1 & 2) == 0 {
                    env.mark_guarded(group, f3);
                }
            }

            op::EMIT => {
                self.uses_emit = true;
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                ensure(
                    (1..=limit::OUTPUT_SEGMENTS).contains(&seg_len),
                    "output.empty",
                    at,
                    || seg_len.to_string(),
                )?;
                let (max_bytes, _) = self.segment_run(
                    seg_start,
                    seg_len,
                    env,
                    limit::RETURN_DATA,
                    pc,
                    Role::Output,
                )?;
                let first = p.segments[seg_start];
                let tag = (first.kind == 0)
                    .then(|| &p.blob[first.offset as usize..first.offset as usize + first.len as usize]);
                ensure(
                    tag.is_some_and(|b| b.len() >= limit::EMIT_TAG && !b.starts_with(b"BEV")),
                    "output.emit-tag",
                    at,
                    || format!("first segment {first:?}"),
                )?;
                extra_len = max_bytes;
            }

            op::SET_RETURN_DATA => {
                ensure(
                    !scope.in_loop(),
                    "output.return-data-in-loop",
                    at,
                    || format!("{scope:?}"),
                )?;
                ensure(
                    !env.has_set_return_data,
                    "output.return-data-once",
                    at,
                    String::new,
                )?;
                self.uses_return_data = true;
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                ensure(
                    (1..=limit::OUTPUT_SEGMENTS).contains(&seg_len),
                    "output.empty",
                    at,
                    || seg_len.to_string(),
                )?;
                let (max_bytes, _) = self.segment_run(
                    seg_start,
                    seg_len,
                    env,
                    limit::RETURN_DATA,
                    pc,
                    Role::Output,
                )?;
                extra_len = max_bytes;
                env.has_set_return_data = true;
            }

            op::READ_BOUND_PARAM => {
                self.uses_grant_state = true;
                let kind = f1 & 0x0F;
                let dyn_off = (f1 & 0x80) != 0;
                let dyn_len = (f1 & 0x40) != 0;
                let mut tainted = false;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?.tainted;
                }
                if kind == 10 {
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, Ty::U64, pc)?.tainted;
                        limit::BOUND_PARAMS
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        ensure(
                            (1..=limit::BOUND_PARAMS).contains(&static_len),
                            "limits.bound-param-read",
                            at,
                            || static_len.to_string(),
                        )?;
                        if !dyn_off {
                            let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                            ensure(
                                off.checked_add(static_len)
                                    .is_some_and(|e| e <= limit::BOUND_PARAMS),
                                "bounds.bound-param",
                                at,
                                || format!("{off}+{static_len} > {}", limit::BOUND_PARAMS),
                            )?;
                        }
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty: Ty::Bytes,
                            max_len,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                } else {
                    let Some((ty, width)) = read_scalar_kind(kind) else {
                        return fail("format.read-kind", at, kind.to_string());
                    };
                    if !dyn_off {
                        let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                        ensure(
                            off.checked_add(width)
                                .is_some_and(|e| e <= limit::BOUND_PARAMS),
                            "bounds.bound-param",
                            at,
                            || format!("{off}+{width} > {}", limit::BOUND_PARAMS),
                        )?;
                    }
                    self.write_reg(
                        env,
                        f2,
                        Slot {
                            ty,
                            max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                        pc,
                    )?;
                }
            }

            op::READ_GRANT_STATE => {
                self.uses_grant_state = true;
                let Some((ty, width)) = read_scalar_kind(f1) else {
                    return fail("format.read-kind", at, f1.to_string());
                };
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                ensure(
                    off.checked_add(width)
                        .is_some_and(|e| e <= limit::GRANT_STATE),
                    "bounds.grant-state",
                    at,
                    || format!("{off}+{width} > {}", limit::GRANT_STATE),
                )?;
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty,
                        max_len: 0,
                        tainted: env.grant_state_clock_tainted,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            op::WRITE_GRANT_STATE => {
                self.uses_grant_state = true;
                let Some((ty, width)) = read_scalar_kind(f1) else {
                    return fail("format.read-kind", at, f1.to_string());
                };
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                ensure(
                    off.checked_add(width)
                        .is_some_and(|e| e <= limit::GRANT_STATE),
                    "bounds.grant-state",
                    at,
                    || format!("{off}+{width} > {}", limit::GRANT_STATE),
                )?;
                let src = self.require_reg(env, ty.bank(), f2, ty, pc)?;
                if let Some(ctx) = loop_ctx {
                    ctx.wrote_grant_state = true;
                    if src.tainted {
                        ctx.grant_state_tainted = true;
                    }
                }
                if src.tainted {
                    env.grant_state_clock_tainted = true;
                }
            }

            op::DUTCH_BOUNTY => {
                self.no_clock = false;
                self.uses_dutch_bounty = true;
                let explicit_ready = (f1 & 1) != 0;
                if !explicit_ready {
                    self.uses_grant_state = true;
                }
                self.require_reg(env, BANK_W64, f3, Ty::U64, pc)?;
                self.require_reg(env, BANK_W64, w1_0, Ty::U64, pc)?;
                self.require_reg(env, BANK_W64, w1_1, Ty::U64, pc)?;
                if explicit_ready {
                    self.require_reg(env, BANK_W64, w1_2, Ty::U64, pc)?;
                }
                self.write_reg(
                    env,
                    f2,
                    Slot {
                        ty: Ty::U64,
                        max_len: 0,
                        tainted: true,
                    },
                    loop_ctx,
                    pc,
                )?;
            }

            _ => return fail("format.unknown-opcode", at, opcode.to_string()),
        }

        let cu = instruction_cu(w0, extra_len);
        Ok((cpis, cu))
    }

    fn invoke(
        &mut self,
        index: usize,
        scope: Scope,
        env: &Env,
        pc: usize,
        allow_vault_signer: bool,
    ) -> Check {
        let p = self.p;
        let at = Some(pc);
        let Some(&cpi) = p.cpis.get(index) else {
            return fail(
                "cpi.out-of-range",
                at,
                format!("descriptor {index} of {}", p.cpis.len()),
            );
        };
        self.used_cpis[index] = true;
        let prog = self.account(cpi.program, scope, pc)?;
        ensure(
            prog.flags & EXECUTABLE != 0,
            "cpi.program-not-executable",
            at,
            || format!("program account {:#x}", cpi.program),
        )?;
        if prog.address == NONE {
            self.all_programs_pinned = false;
        } else if p.pubkeys[prog.address as usize] == self.self_program_id {
            self.any_cpi_is_self = true;
        }

        let a_start = cpi.account_start as usize;
        let a_end = a_start + cpi.account_len as usize;
        let mut has_vault_signer = false;
        for rec_idx in a_start..a_end {
            self.used_cpi_accounts[rec_idx] = true;
            let rec = p.cpi_accounts[rec_idx];
            ensure(
                rec.flags & !CPI_ACCOUNT_FLAGS_MASK == 0
                    && !(rec.flags & WRITABLE != 0 && rec.flags & DYNAMIC_WRITABLE != 0)
                    && !(rec.flags & SIGNER != 0 && rec.flags & VAULT_SIGNER != 0),
                "cpi.account-flags",
                at,
                || format!("{rec:?}"),
            )?;
            ensure(
                allow_vault_signer || (rec.flags & VAULT_SIGNER) == 0,
                "cpi.vault-signer-on-invoke",
                at,
                || format!("{rec:?}"),
            )?;
            let declared = self.account(rec.account, scope, pc)?;
            ensure(
                rec.flags & !declared.flags == 0,
                "cpi.privilege-ceiling",
                at,
                || {
                    format!(
                        "account {:#x} passed {:#x}, declared {:#x}",
                        rec.account, rec.flags, declared.flags
                    )
                },
            )?;
            if (rec.flags & VAULT_SIGNER) != 0 {
                has_vault_signer = true;
            }
            if cpi.group != NONE && (rec.flags & (SIGNER | VAULT_SIGNER)) != 0 {
                if !env.is_pair_guarded(cpi.group as usize, rec.account) {
                    self.no_unscanned_groups = false;
                }
            }
        }
        ensure(
            !allow_vault_signer || has_vault_signer,
            "cpi.vault-invoke-needs-vault-signer",
            at,
            || format!("descriptor {index} lacks a VAULT_SIGNER record"),
        )?;

        let s_start = cpi.segment_start as usize;
        let s_len = cpi.segment_len as usize;
        let mut worst = 0usize;
        for offset in 0..s_len {
            let idx = s_start + offset;
            self.used_segments[idx] = true;
            let (len, _) = self.segment(idx, env, pc, Role::CpiData)?;
            worst += len;
        }
        ensure(
            worst <= limit::CPI_DATA,
            "limits.cpi-data",
            at,
            || format!("{worst} bytes"),
        )?;
        ensure(
            worst == cpi.max_data_len as usize,
            "cpi.data-len-mismatch",
            at,
            || format!("computed {worst} vs declared {}", cpi.max_data_len),
        )?;
        self.report.max_cpi_data_len = self.report.max_cpi_data_len.max(worst);
        Ok(())
    }

    fn segment_run(
        &mut self,
        start: usize,
        len: usize,
        env: &Env,
        max_total: usize,
        pc: usize,
        role: Role,
    ) -> Check<(usize, bool)> {
        ensure(
            start + len <= self.p.segments.len(),
            "bounds.segment-range",
            Some(pc),
            || format!("segments {start}+{len} of {}", self.p.segments.len()),
        )?;
        let mut total = 0usize;
        let mut tainted = false;
        for idx in start..start + len {
            self.used_segments[idx] = true;
            let (w, t) = self.segment(idx, env, pc, role)?;
            total += w;
            tainted |= t;
        }
        ensure(total <= max_total, "limits.segment-bytes", Some(pc), || {
            format!("{total} > {max_total}")
        })?;
        Ok((total, tainted))
    }

    fn segment(&mut self, index: usize, env: &Env, pc: usize, role: Role) -> Check<(usize, bool)> {
        let seg: Segment = self.p.segments[index];
        let detail = || format!("segment {index}: {seg:?}");
        if seg.kind == 0 {
            self.note(seg.register == NONE, role.literal_register(), Some(pc), detail);
            ensure(seg.len >= 1, "format.segment-literal-empty", Some(pc), detail)?;
            ensure(
                seg.offset as usize + seg.len as usize <= self.p.blob.len(),
                "bounds.segment-literal",
                Some(pc),
                detail,
            )?;
            return Ok((seg.len as usize, false));
        }
        self.note(seg.offset == 0 && seg.len == 0, role.register_fields(), Some(pc), detail);
        let Some((expected_ty, fixed_width)) = segment_reg_spec(seg.kind) else {
            return fail("format.segment-kind", Some(pc), detail());
        };
        let slot = self.require_reg(env, expected_ty.bank(), seg.register, expected_ty, pc)?;
        let width = if seg.kind == 11 {
            slot.max_len
        } else {
            fixed_width
        };
        Ok((width, slot.tainted))
    }

    fn account(&self, reference: u8, scope: Scope, pc: usize) -> Check<&'p Account> {
        let p = self.p;
        if reference & ROW_BIT == 0 {
            ensure(
                (reference as usize) < self.fixed,
                "accounts.fixed-out-of-range",
                Some(pc),
                || format!("account {reference} of {}", self.fixed),
            )?;
            return Ok(&p.accounts[reference as usize]);
        }
        ensure(
            scope.in_row_loop(),
            "accounts.row-outside-foreach",
            Some(pc),
            || format!("row account {:#x} in {scope:?}", reference),
        )?;
        let off = (reference & !ROW_BIT) as usize;
        ensure(
            off < self.stride,
            "accounts.row-out-of-range",
            Some(pc),
            || format!("row account {off} of {}", self.stride),
        )?;
        Ok(&p.accounts[self.fixed + off])
    }

    fn require_sysvar(&self, reference: u8, pc: usize) -> Check {
        let ok = reference & ROW_BIT == 0
            && (reference as usize) < self.fixed
            && self.p.accounts[reference as usize].address != NONE
            && self
                .p
                .pubkeys
                .get(self.p.accounts[reference as usize].address as usize)
                == Some(&INSTRUCTIONS_SYSVAR);
        ensure(ok, "introspection.sysvar", Some(pc), || {
            format!("account {reference:#x} is not fixed pinned Instructions sysvar")
        })
    }

    fn require_any(&self, env: &Env, bank: u8, reg: u8, pc: usize) -> Check<Slot> {
        let max = self.p.header.regs_for_bank(bank);
        ensure(
            (reg as usize) < max,
            "types.register-out-of-range",
            Some(pc),
            || format!("bank {bank} r{reg} of {max}"),
        )?;
        env.get(bank, reg).ok_or_else(|| Violation {
            rule: "types.read-before-write",
            pc: Some(pc),
            detail: format!("bank {bank} r{reg}"),
        })
    }

    fn require_reg(&self, env: &Env, bank: u8, reg: u8, expected: Ty, pc: usize) -> Check<Slot> {
        let slot = self.require_any(env, bank, reg, pc)?;
        ensure(slot.ty == expected, "types.mismatch", Some(pc), || {
            format!("bank {bank} r{reg} holds {:?}, expected {expected:?}", slot.ty)
        })?;
        Ok(slot)
    }

    fn write_reg(
        &self,
        env: &mut Env,
        dst: u8,
        slot: Slot,
        loop_ctx: Option<&mut LoopCtx<'_>>,
        pc: usize,
    ) -> Check {
        let bank = slot.ty.bank();
        let max = self.p.header.regs_for_bank(bank);
        ensure(
            (dst as usize) < max,
            "types.register-out-of-range",
            Some(pc),
            || format!("dst bank {bank} r{dst} of {max}"),
        )?;
        if let Some(ctx) = loop_ctx {
            let carry_limit = self.p.header.carry_limit_for_bank(bank);
            if (dst as usize) < carry_limit {
                let Some(pre) = ctx.pre_loop_env.get(bank, dst) else {
                    return fail(
                        "loops.carry-unset",
                        Some(pc),
                        format!("bank {bank} r{dst} < carry_limit {carry_limit}"),
                    );
                };
                ensure(pre.ty == slot.ty, "loops.carry-type", Some(pc), || {
                    format!("bank {bank} r{dst}: pre {:?} vs write {:?}", pre.ty, slot.ty)
                })?;
                if bank == BANK_BYTES {
                    ensure(
                        slot.max_len <= pre.max_len,
                        "loops.carry-bytes-len",
                        Some(pc),
                        || format!("bytes r{dst}: {} > {}", slot.max_len, pre.max_len),
                    )?;
                }
                ctx.written_carried.set(bank, dst);
                if slot.tainted {
                    ctx.tainted_carried.set(bank, dst);
                }
            }
        }
        env.set(dst, slot);
        Ok(())
    }

    /// Complete 5-table reference coverage matching `verify.rs::verify_references`:
    /// `cpis`, `cpi_accounts`, `data_segments`, `consts_u64`, `pubkeys`.
    fn unreferenced(&mut self) -> Check {
        let p = self.p;
        for (i, cpi) in p.cpis.iter().enumerate() {
            self.note(self.used_cpis[i], "unreferenced.cpi", None, || {
                format!("descriptor {i}: {cpi:?}")
            });
        }
        for (i, rec) in p.cpi_accounts.iter().enumerate() {
            self.note(
                self.used_cpi_accounts[i],
                "unreferenced.cpi-account",
                None,
                || format!("cpi_account {i}: {rec:?}"),
            );
        }
        for (i, seg) in p.segments.iter().enumerate() {
            self.note(self.used_segments[i], "unreferenced.segment", None, || {
                format!("segment {i}: {seg:?}")
            });
        }
        for (i, c) in p.consts_u64.iter().enumerate() {
            self.note(self.used_consts[i], "unreferenced.const", None, || {
                format!("const {i}: {c:#x}")
            });
        }
        for (i, pk) in p.pubkeys.iter().enumerate() {
            self.note(self.used_pubkeys[i], "unreferenced.pubkey", None, || {
                format!("pubkey {i}: {:02x?}", &pk[..4])
            });
        }
        Ok(())
    }

    fn finalize_manifest(&mut self) -> Check {
        let p = self.p;
        let h = &p.header;

        let mut max_cpi_accounts = 0usize;
        for cpi in &p.cpis {
            let count = if cpi.group != NONE {
                limit::CPI_ACCOUNTS
            } else {
                cpi.account_len as usize
            };
            max_cpi_accounts = max_cpi_accounts.max(count);
        }

        let fixed_signers = p.accounts[..self.fixed]
            .iter()
            .filter(|a| a.flags & SIGNER != 0)
            .count();
        let fixed_writables = p.accounts[..self.fixed]
            .iter()
            .filter(|a| a.flags & (WRITABLE | DYNAMIC_WRITABLE) != 0)
            .count();
        let row_signers = p.accounts[self.fixed..]
            .iter()
            .filter(|a| a.flags & SIGNER != 0)
            .count();
        let row_writables = p.accounts[self.fixed..]
            .iter()
            .filter(|a| a.flags & (WRITABLE | DYNAMIC_WRITABLE) != 0)
            .count();
        let max_iter = h.max_rows as usize;
        let max_signer_slots = (fixed_signers + max_iter * row_signers).min(limit::RUNTIME_ACCOUNTS);
        let max_writable_slots =
            (fixed_writables + max_iter * row_writables).min(limit::RUNTIME_ACCOUNTS);

        let (pinned_callee_count, callee_set_hash) = if p.cpis.is_empty() {
            (0u8, [0x00; 32])
        } else {
            let mut keys: Vec<[u8; 32]> = Vec::new();
            let mut all_pinned = true;
            for cpi in &p.cpis {
                let constraint = if cpi.program & ROW_BIT == 0 {
                    p.accounts.get(cpi.program as usize)
                } else {
                    p.accounts.get(self.fixed + (cpi.program & !ROW_BIT) as usize)
                };
                match constraint.and_then(|c| {
                    (c.address != NONE).then(|| p.pubkeys.get(c.address as usize)).flatten()
                }) {
                    Some(&pk) => keys.push(pk),
                    None => {
                        all_pinned = false;
                        break;
                    }
                }
            }
            if !all_pinned {
                (0u8, [0xFF; 32])
            } else {
                keys.sort_unstable();
                keys.dedup();
                (keys.len() as u8, [0x00; 32])
            }
        };

        let no_signer_delegation = !p.cpi_accounts.iter().any(|r| r.flags & SIGNER != 0);
        let no_dynamic_writable = !p.accounts.iter().any(|a| a.flags & DYNAMIC_WRITABLE != 0)
            && !p.cpis.iter().any(|c| c.group != NONE);
        let strict_readonly_complete = p.accounts.iter().all(|a| {
            a.flags & (WRITABLE | DYNAMIC_WRITABLE) != 0 || a.flags & STRICT_READONLY != 0
        });
        let zero_cpi = p.cpis.is_empty();
        let no_self_reentry = zero_cpi || (self.all_programs_pinned && !self.any_cpi_is_self);
        let uses_vault_signing =
            self.uses_vault_signing || p.accounts.iter().any(|a| a.flags & VAULT_SIGNER != 0);

        let mut flags = 0u32;
        if self.all_programs_pinned {
            flags |= CAP_ALL_PROGRAMS_PINNED;
        }
        if self.all_reads_pinned {
            flags |= CAP_ALL_READS_PINNED;
        }
        if self.all_reads_discriminated {
            flags |= CAP_ALL_READS_DISCRIMINATED;
        }
        if no_self_reentry {
            flags |= CAP_NO_SELF_REENTRY;
        }
        if self.no_clock_branch {
            flags |= CAP_NO_CLOCK_BRANCH;
        }
        if self.no_clock {
            flags |= CAP_NO_CLOCK;
        }
        if self.no_unscanned_groups {
            flags |= CAP_NO_UNSCANNED_GROUPS;
        }
        if no_signer_delegation {
            flags |= CAP_NO_SIGNER_DELEGATION;
        }
        if no_dynamic_writable {
            flags |= CAP_NO_DYNAMIC_WRITABLE;
        }
        if strict_readonly_complete {
            flags |= CAP_STRICT_READONLY_COMPLETE;
        }
        if zero_cpi {
            flags |= CAP_ZERO_CPI;
        }
        if self.template_flags & TEMPLATE_FLAG_IMMUTABLE != 0 {
            flags |= CAP_IMMUTABLE;
        }
        if (flags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) == CAP_VAULT_ELIGIBLE_REQUIREMENTS {
            flags |= CAP_VAULT_ELIGIBLE;
        }
        if !self.no_unscanned_groups {
            flags |= CAP_FORWARDS_UNSCANNED_GROUP;
        }
        if !no_signer_delegation {
            flags |= CAP_DELEGATES_SIGNER_TO_CPI;
        }
        if self.uses_introspection {
            flags |= CAP_USES_INTROSPECTION;
        }
        if !self.no_clock {
            flags |= CAP_USES_CLOCK;
        }
        if self.uses_emit {
            flags |= CAP_USES_EMIT;
        }
        if self.uses_return_data {
            flags |= CAP_USES_RETURN_DATA;
        }
        if self.stride > 0 {
            flags |= CAP_HAS_BATCH;
        }
        if h.account_groups > 0 {
            flags |= CAP_HAS_GROUPS;
        }
        if uses_vault_signing {
            flags |= CAP_USES_VAULT_SIGNING;
        }
        if self.uses_grant_state {
            flags |= CAP_USES_GRANT_STATE;
        }
        if self.uses_dutch_bounty {
            flags |= CAP_USES_DUTCH_BOUNTY;
        }

        if (flags & CAP_VAULT_FEATURE_MASK) != 0 {
            let missing = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !flags;
            ensure(
                missing == 0,
                "vault.policy-not-eligible",
                None,
                || format!("missing safety caps {missing:#06x}"),
            )?;
        }

        self.report.manifest = ManifestCheck {
            cap_flags: flags,
            worst_case_vm_cu: self.report.worst_case_vm_cu,
            max_expanded_cpis: self.report.worst_case_cpis as u8,
            max_cpi_accounts: max_cpi_accounts as u8,
            max_signer_slots: max_signer_slots as u8,
            max_writable_slots: max_writable_slots as u8,
            pinned_callee_count,
            max_cpi_data_len: self.report.max_cpi_data_len as u16,
            callee_set_hash,
        };
        Ok(())
    }

    fn note(
        &mut self,
        holds: bool,
        rule: &'static str,
        pc: Option<usize>,
        detail: impl FnOnce() -> String,
    ) {
        if !holds && !self.report.notes.iter().any(|note| note.rule == rule) {
            self.report.notes.push(Violation {
                rule,
                pc,
                detail: detail(),
            });
        }
    }
}

/// Independent canonical encoding check for every `BVM2` instruction word sequence.
fn check_canonical_word(w0: u32, w1: u32, _w2: u32, pc: usize) -> Check {
    let at = Some(pc);
    let (opcode, f1, f2, f3) = unpack_b4(w0);
    let (_, _, _, b_r3, sub_r3) = unpack_r3(w0);
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);
    let bad = |msg: &str| fail("format.canonical-instruction", at, msg);
    let bad_flags = |msg: &str| fail("format.instruction-flags", at, msg);

    match opcode {
        op::LOAD_INPUT => {
            if f3 != 0 {
                return bad("LOAD_INPUT f3 != 0");
            }
        }
        op::CONST => match f1 {
            0 => {
                if f3 > 1 {
                    return bad("CONST_BOOL arg > 1");
                }
            }
            1..=3 => {}
            4..=6 => {
                if f3 != 0 {
                    return bad("CONST wide f3 != 0");
                }
            }
            _ => return bad("unknown CONST kind"),
        },
        op::MOVE => {
            if f1 > BANK_BYTES {
                return bad("MOVE bank > 3");
            }
        }
        op::ALU_64 => {
            let imm = (sub_r3 & 0x20) != 0;
            let alu = sub_r3 & 0x1F;
            if alu > 25 {
                return bad("ALU_64 sub > 25");
            }
            let unary = alu >= 21;
            let bool_bin = alu == 19 || alu == 20;
            if (unary || bool_bin) && imm {
                return bad("ALU_64 forbidden IMM_RHS");
            }
            if (unary || imm) && b_r3 != 0 {
                return bad("ALU_64 unused b != 0");
            }
        }
        op::ALU_128 => {
            let imm = (sub_r3 & 0x20) != 0;
            let alu = sub_r3 & 0x1F;
            if alu > 30 {
                return bad("ALU_128 sub > 30");
            }
            let unary = alu >= 19;
            if unary && imm {
                return bad("ALU_128 unary IMM_RHS");
            }
            if (unary || imm) && b_r3 != 0 {
                return bad("ALU_128 unused b != 0");
            }
        }
        op::MUL_DIV => {
            if f1 & !0x03 != 0 {
                return bad_flags("MUL_DIV flags");
            }
            if w1_2 != 0 || w1_3 != 0 {
                return bad("MUL_DIV unused w1 bytes");
            }
        }
        op::POW10 => {
            if f1 > 1 {
                return bad_flags("POW10 flags");
            }
        }
        op::SIGNED_DELTA => {
            if sub_r3 > 3 {
                return bad("SIGNED_DELTA mode > 3");
            }
        }
        op::CMP_64 => {
            let cc = sub_r3 & 0x07;
            let signed = (sub_r3 & 0x08) != 0;
            let is_bool = (sub_r3 & 0x10) != 0;
            let imm = (sub_r3 & 0x20) != 0;
            if cc > 5 || (is_bool && (cc > 1 || signed || imm)) || (imm && b_r3 != 0) {
                return bad("CMP_64 encoding");
            }
        }
        op::CMP_128 => {
            let cc = sub_r3 & 0x07;
            let is_bool = (sub_r3 & 0x10) != 0;
            let imm = (sub_r3 & 0x20) != 0;
            if cc > 5 || is_bool || (imm && b_r3 != 0) {
                return bad("CMP_128 encoding");
            }
        }
        op::EQ_FIXED => {
            if sub_r3 > 3 {
                return bad("EQ_FIXED sub > 3");
            }
        }
        op::SELECT => {
            if f1 > BANK_BYTES || w1_2 != 0 || w1_3 != 0 {
                return bad("SELECT encoding");
            }
        }
        op::REQUIRE | op::BREAK_IF | op::REVALIDATE_ACCOUNT => {
            if f2 != 0 || f3 != 0 {
                return bad("unused f2/f3");
            }
        }
        op::IF => {
            if u16::from_le_bytes([f2, f3]) < 3 {
                return fail("branch.min-skip", at, "IF skip < 3");
            }
        }
        op::ELSE => {
            if f1 != 0 {
                return bad("ELSE f1 != 0");
            }
            if u16::from_le_bytes([f2, f3]) < 3 {
                return fail("branch.min-skip", at, "ELSE skip < 3");
            }
        }
        op::ENDIF => {
            if f1 != 0 || f2 != 0 || f3 != 0 {
                return bad("ENDIF non-zero");
            }
        }
        op::FOREACH => {
            if f1 != 0 {
                return bad("FOREACH f1 != 0");
            }
            if u16::from_le_bytes([f2, f3]) == 0 {
                return fail("loops.empty-body", at, "FOREACH body_words == 0");
            }
        }
        op::REPEAT => {
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return bad("REPEAT unused bytes");
            }
            if f2 == 0 || u16::from_le_bytes([w1_0, w1_1]) == 0 {
                return fail("loops.repeat-bounds", at, "REPEAT max_passes or body_words == 0");
            }
        }
        op::ACCOUNT_META => {
            if f1 > 14 || ((f1 == 6 || f1 >= 8) && f3 != 0) {
                return bad("ACCOUNT_META encoding");
            }
        }
        op::READ_ACCOUNT => {
            if f1 & 0x30 != 0 {
                return bad_flags("READ_ACCOUNT reserved flag bits");
            }
            let kind = f1 & 0x0F;
            if kind > 10 {
                return bad("READ_ACCOUNT kind > 10");
            }
            let dyn_off = (f1 & 0x80) != 0;
            let dyn_len = (f1 & 0x40) != 0;
            if kind != 10 && dyn_len {
                return bad_flags("READ_ACCOUNT DYN_LEN on scalar");
            }
            if dyn_off && w1_1 != 0 {
                return bad("READ_ACCOUNT dyn_off w1_1 != 0");
            }
            if kind != 10 {
                if w1_2 != 0 || w1_3 != 0 {
                    return bad("READ_ACCOUNT scalar w1_2/w1_3 != 0");
                }
            } else if dyn_len && w1_3 != 0 {
                return bad("READ_ACCOUNT dyn_len w1_3 != 0");
            }
        }
        op::READ_BYTES => {
            if f1 & 0x70 != 0 {
                return bad_flags("READ_BYTES flags");
            }
            if (f1 & 0x0F) >= 10 {
                return bad("READ_BYTES kind >= 10");
            }
            if ((f1 & 0x80) != 0 && w1_1 != 0) || w1_2 != 0 || w1_3 != 0 {
                return bad("READ_BYTES unused w1 bytes");
            }
        }
        op::SLICE_BYTES => {
            if f1 & !0x03 != 0 {
                return bad_flags("SLICE_BYTES flags");
            }
            if ((f1 & 1) != 0 && w1_1 != 0) || ((f1 & 2) != 0 && w1_3 != 0) {
                return bad("SLICE_BYTES unused w1 bytes");
            }
        }
        op::BYTES_LEN | op::CAPTURE_RETURN_DATA | op::INVOKE | op::INVOKE_VAULT_SIGNED => {
            if f3 != 0 {
                return bad("unused f3");
            }
        }
        op::SHA256 => {
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return bad("SHA256 unused bytes");
            }
        }
        op::VERIFY_MERKLE => {
            if f1 & !0x01 != 0 {
                return bad_flags("VERIFY_MERKLE flags");
            }
            if w1_2 != 0 || w1_3 != 0 {
                return bad("VERIFY_MERKLE unused bytes");
            }
        }
        op::DERIVE_PDA => {
            if f1 != 0 || w1_3 != 0 {
                return bad("DERIVE_PDA unused bytes");
            }
        }
        op::CREATE_PDA => {
            if f1 != 0 {
                return bad("CREATE_PDA f1 != 0");
            }
        }
        op::CLOCK => {
            if f1 > 2 || f3 != 0 {
                return bad("CLOCK encoding");
            }
        }
        op::IX_META => {
            if w1_2 != 0 || w1_3 != 0 {
                return bad("IX_META unused bytes");
            }
            match f1 {
                0 | 1 if w1_0 != 0 || w1_1 != 0 => return bad("IX_META count/cur non-zero"),
                2 | 3 | 6 if w1_1 != 0 => return bad("IX_META pos non-zero"),
                0..=6 => {}
                _ => return bad("IX_META sub > 6"),
            }
        }
        op::IX_READ => {
            if f1 & 0xB0 != 0 {
                return bad_flags("IX_READ flags");
            }
            let kind = f1 & 0x0F;
            if kind > 10 {
                return bad("IX_READ kind > 10");
            }
            let dyn_len = (f1 & 0x40) != 0;
            if kind != 10 {
                if dyn_len {
                    return bad_flags("IX_READ dyn_len on scalar");
                }
                if w1_2 != 0 || w1_3 != 0 {
                    return bad("IX_READ scalar w1_2/w1_3 != 0");
                }
            } else if dyn_len && w1_3 != 0 {
                return bad("IX_READ dyn_len w1_3 != 0");
            }
        }
        op::GUARD_SIGNER_GROUP => {
            if f1 & !0x03 != 0 {
                return bad_flags("GUARD_SIGNER_GROUP flags");
            }
        }
        op::EMIT | op::SET_RETURN_DATA => {
            if f1 != 0 || f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return bad("output unused bytes");
            }
        }
        op::READ_BOUND_PARAM => {
            if f1 & 0x30 != 0 {
                return bad_flags("READ_BOUND_PARAM reserved flag bits");
            }
            if f3 != 0 {
                return bad("READ_BOUND_PARAM f3 != 0");
            }
            let kind = f1 & 0x0F;
            if kind > 10 {
                return bad("READ_BOUND_PARAM kind > 10");
            }
            let dyn_off = (f1 & 0x80) != 0;
            let dyn_len = (f1 & 0x40) != 0;
            if kind != 10 && dyn_len {
                return bad_flags("READ_BOUND_PARAM DYN_LEN on scalar");
            }
            if dyn_off && w1_1 != 0 {
                return bad("READ_BOUND_PARAM dyn_off w1_1 != 0");
            }
            if kind != 10 {
                if w1_2 != 0 || w1_3 != 0 {
                    return bad("READ_BOUND_PARAM scalar w1_2/w1_3 != 0");
                }
            } else if dyn_len && w1_3 != 0 {
                return bad("READ_BOUND_PARAM dyn_len w1_3 != 0");
            }
        }
        op::READ_GRANT_STATE | op::WRITE_GRANT_STATE => {
            if f1 >= 10 {
                return bad("GRANT_STATE kind >= 10");
            }
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return bad("GRANT_STATE unused bytes");
            }
        }
        op::DUTCH_BOUNTY => {
            if f1 & !0x01 != 0 {
                return bad_flags("DUTCH_BOUNTY flags");
            }
            if w1_3 != 0 {
                return bad("DUTCH_BOUNTY w1_3 != 0");
            }
            if (f1 & 0x01) == 0 && w1_2 != 0 {
                return bad("DUTCH_BOUNTY implicit ready w1_2 != 0");
            }
        }
        _ => return fail("format.unknown-opcode", at, opcode.to_string()),
    }
    Ok(())
}

/// Independent static per-instruction WC-CU cost from §6.6 of the `BVM2` spec and Phase 2 §4.4.
fn instruction_cu(w0: u32, extra_len: usize) -> u32 {
    let (opcode, f1, _, _) = unpack_b4(w0);
    let (_, _, _, _, sub_r3) = unpack_r3(w0);
    match opcode {
        op::LOAD_INPUT
        | op::CONST
        | op::MOVE
        | op::ENDIF
        | op::BYTES_LEN
        | op::REQUIRE
        | op::IF
        | op::ELSE
        | op::BREAK_IF
        | op::SELECT => 30,
        op::ALU_64 | op::CMP_64 | op::SIGNED_DELTA => 40,
        op::EQ_FIXED => {
            if sub_r3 & 1 != 0 {
                40u32.saturating_add((extra_len / 4) as u32)
            } else {
                40
            }
        }
        op::POW10 => {
            if f1 == 1 {
                40
            } else {
                120
            }
        }
        op::ALU_128 | op::CMP_128 => 120,
        op::MUL_DIV => {
            if f1 & 2 != 0 {
                800
            } else {
                180
            }
        }
        op::ACCOUNT_META | op::CLOCK | op::REVALIDATE_ACCOUNT => 80,
        op::READ_ACCOUNT => {
            if (f1 & 0x0F) == 10 {
                120
            } else {
                90
            }
        }
        op::READ_BYTES | op::SLICE_BYTES | op::READ_BOUND_PARAM | op::READ_GRANT_STATE => 60,
        op::WRITE_GRANT_STATE => 70,
        op::CAPTURE_RETURN_DATA => 250,
        op::DUTCH_BOUNTY => 260,
        op::IX_META | op::IX_READ => 150,
        op::SHA256 => 200u32.saturating_add(extra_len as u32),
        op::VERIFY_MERKLE => {
            let levels = if f1 & 1 != 0 {
                (extra_len / 33).min(31)
            } else {
                (extra_len / 32).min(32)
            };
            150u32.saturating_add(280u32.saturating_mul(levels as u32))
        }
        op::CREATE_PDA => 600,
        op::DERIVE_PDA => 5_000,
        op::INVOKE => 1_500,
        op::INVOKE_VAULT_SIGNED => 1_800,
        op::GUARD_SIGNER_GROUP => 5_270,
        op::EMIT | op::SET_RETURN_DATA => 300u32.saturating_add(extra_len as u32),
        _ => 0,
    }
}
