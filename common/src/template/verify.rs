//! Linear-time static verifier and `CapabilityManifest` builder for `BVM2` bytecode.

use core::mem::size_of;

use crate::kernel::{
    authorize_cpi_account_flags_static_ex, check_account_constraint_flags, check_strict_vault_gate,
    derive_capability_manifest, instruction_word_len_bytes, static_base_cu,
    static_instruction_cu_bytes, verify_instruction_canonical_bytes, ManifestFacts,
};

use super::*;

/// Loop scope governing whether `LOOP_INDEX` and row accounts/inputs are legal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoopScope {
    Root,
    Rows,
    Count,
}

impl LoopScope {
    pub const fn in_loop(self) -> bool {
        !matches!(self, Self::Root)
    }

    pub const fn in_row_loop(self) -> bool {
        matches!(self, Self::Rows)
    }
}

// Compact slot encodings keep `Env` at 274 bytes so SBF stack frames stay tiny.
const W64_NONE: u8 = 0;
const W64_BOOL: u8 = 1;
const W64_U64: u8 = 2;
const W64_I64: u8 = 3;
const W128_NONE: u8 = 0;
const W128_U128: u8 = 1;
const W128_I128: u8 = 2;
const PK_NONE: u8 = 0;
const PK_INIT: u8 = 1;
const TAINT_U8: u8 = 0x80;
const TYPE_MASK_U8: u8 = 0x7F;

const BYTES_NONE: u16 = 0xFFFF;
const BYTES_TAINT_U16: u16 = 0x8000;
const BYTES_LEN_MASK_U16: u16 = 0x7FFF;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SlotInfo {
    reg_type: RegType,
    bytes_max_len: usize,
    tainted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CarriedMasks {
    w64: u64,
    w128: u32,
    pk: u32,
    bytes: u32,
}

impl CarriedMasks {
    const ZERO: Self = Self {
        w64: 0,
        w128: 0,
        pk: 0,
        bytes: 0,
    };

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

/// Flow-sensitive verification environment across all 4 register banks and guard/return-data state.
#[derive(Clone, Copy, Debug)]
struct Env {
    w64: [u8; MAX_REGS_W64],
    w128: [u8; MAX_REGS_W128],
    pk: [u8; MAX_REGS_PK],
    bytes: [u16; MAX_REGS_BYTES],
    guarded_fixed: [u64; MAX_ACCOUNT_GROUPS],
    guarded_row: [u16; MAX_ACCOUNT_GROUPS],
    has_invoked: bool,
    has_set_return_data: bool,
    grant_state_clock_tainted: bool,
}

impl Env {
    const fn empty() -> Self {
        Self {
            w64: [W64_NONE; MAX_REGS_W64],
            w128: [W128_NONE; MAX_REGS_W128],
            pk: [PK_NONE; MAX_REGS_PK],
            bytes: [BYTES_NONE; MAX_REGS_BYTES],
            guarded_fixed: [0; MAX_ACCOUNT_GROUPS],
            guarded_row: [0; MAX_ACCOUNT_GROUPS],
            has_invoked: false,
            has_set_return_data: false,
            grant_state_clock_tainted: false,
        }
    }

    fn get(&self, bank: u8, reg: u8) -> Option<SlotInfo> {
        match bank {
            BANK_W64 => {
                let raw = *self.w64.get(reg as usize)?;
                let ty = match raw & TYPE_MASK_U8 {
                    W64_BOOL => RegType::Bool,
                    W64_U64 => RegType::U64,
                    W64_I64 => RegType::I64,
                    _ => return None,
                };
                Some(SlotInfo {
                    reg_type: ty,
                    bytes_max_len: 0,
                    tainted: (raw & TAINT_U8) != 0,
                })
            }
            BANK_W128 => {
                let raw = *self.w128.get(reg as usize)?;
                let ty = match raw & TYPE_MASK_U8 {
                    W128_U128 => RegType::U128,
                    W128_I128 => RegType::I128,
                    _ => return None,
                };
                Some(SlotInfo {
                    reg_type: ty,
                    bytes_max_len: 0,
                    tainted: (raw & TAINT_U8) != 0,
                })
            }
            BANK_PK => {
                let raw = *self.pk.get(reg as usize)?;
                if (raw & TYPE_MASK_U8) != PK_INIT {
                    return None;
                }
                Some(SlotInfo {
                    reg_type: RegType::Pubkey,
                    bytes_max_len: 0,
                    tainted: (raw & TAINT_U8) != 0,
                })
            }
            BANK_BYTES => {
                let raw = *self.bytes.get(reg as usize)?;
                if raw == BYTES_NONE {
                    return None;
                }
                Some(SlotInfo {
                    reg_type: RegType::Bytes,
                    bytes_max_len: (raw & BYTES_LEN_MASK_U16) as usize,
                    tainted: (raw & BYTES_TAINT_U16) != 0,
                })
            }
            _ => None,
        }
    }

    fn set(&mut self, reg: u8, slot: SlotInfo) {
        let taint8 = if slot.tainted { TAINT_U8 } else { 0 };
        match slot.reg_type {
            RegType::Bool => self.w64[reg as usize] = W64_BOOL | taint8,
            RegType::U64 => self.w64[reg as usize] = W64_U64 | taint8,
            RegType::I64 => self.w64[reg as usize] = W64_I64 | taint8,
            RegType::U128 => self.w128[reg as usize] = W128_U128 | taint8,
            RegType::I128 => self.w128[reg as usize] = W128_I128 | taint8,
            RegType::Pubkey => self.pk[reg as usize] = PK_INIT | taint8,
            RegType::Bytes => {
                let taint16 = if slot.tainted { BYTES_TAINT_U16 } else { 0 };
                self.bytes[reg as usize] = (slot.bytes_max_len as u16) | taint16;
            }
        }
    }

    fn clear_scratch(&mut self, header: &ProgramHeader) {
        for r in header.carry_limit_w64()..header.regs_w64() {
            self.w64[r] = W64_NONE;
        }
        for r in header.carry_limit_w128()..header.regs_w128() {
            self.w128[r] = W128_NONE;
        }
        for r in header.carry_limit_pk()..header.regs_pk() {
            self.pk[r] = PK_NONE;
        }
        for r in header.carry_limit_bytes()..header.regs_bytes() {
            self.bytes[r] = BYTES_NONE;
        }
    }

    fn carried_taint_masks(&self, header: &ProgramHeader) -> CarriedMasks {
        let mut m = CarriedMasks::ZERO;
        for r in 0..header.carry_limit_w64() {
            if self.w64[r] != W64_NONE && (self.w64[r] & TAINT_U8) != 0 {
                m.w64 |= 1u64 << r;
            }
        }
        for r in 0..header.carry_limit_w128() {
            if self.w128[r] != W128_NONE && (self.w128[r] & TAINT_U8) != 0 {
                m.w128 |= 1u32 << r;
            }
        }
        for r in 0..header.carry_limit_pk() {
            if self.pk[r] != PK_NONE && (self.pk[r] & TAINT_U8) != 0 {
                m.pk |= 1u32 << r;
            }
        }
        for r in 0..header.carry_limit_bytes() {
            if self.bytes[r] != BYTES_NONE && (self.bytes[r] & BYTES_TAINT_U16) != 0 {
                m.bytes |= 1u32 << r;
            }
        }
        m
    }

    fn apply_carried_taint(&mut self, header: &ProgramHeader, masks: CarriedMasks) {
        for r in 0..header.carry_limit_w64() {
            if self.w64[r] != W64_NONE && (masks.w64 & (1u64 << r)) != 0 {
                self.w64[r] |= TAINT_U8;
            }
        }
        for r in 0..header.carry_limit_w128() {
            if self.w128[r] != W128_NONE && (masks.w128 & (1u32 << r)) != 0 {
                self.w128[r] |= TAINT_U8;
            }
        }
        for r in 0..header.carry_limit_pk() {
            if self.pk[r] != PK_NONE && (masks.pk & (1u32 << r)) != 0 {
                self.pk[r] |= TAINT_U8;
            }
        }
        for r in 0..header.carry_limit_bytes() {
            if self.bytes[r] != BYTES_NONE && (masks.bytes & (1u32 << r)) != 0 {
                self.bytes[r] |= BYTES_TAINT_U16;
            }
        }
    }

    fn mark_guarded(&mut self, group: usize, signer_ref: u8) {
        if signer_ref & ITERATION_ACCOUNT_BIT == 0 {
            let idx = signer_ref as usize;
            if idx < MAX_RUNTIME_ACCOUNTS {
                self.guarded_fixed[group] |= 1u64 << idx;
            }
        } else {
            let off = (signer_ref & !ITERATION_ACCOUNT_BIT) as usize;
            if off < MAX_BATCH_STRIDE {
                self.guarded_row[group] |= 1u16 << off;
            }
        }
    }

    fn is_pair_guarded(&self, group: usize, signer_ref: u8) -> bool {
        if signer_ref & ITERATION_ACCOUNT_BIT == 0 {
            let idx = signer_ref as usize;
            idx < MAX_RUNTIME_ACCOUNTS && (self.guarded_fixed[group] & (1u64 << idx)) != 0
        } else {
            let off = (signer_ref & !ITERATION_ACCOUNT_BIT) as usize;
            off < MAX_BATCH_STRIDE && (self.guarded_row[group] & (1u16 << off)) != 0
        }
    }

    /// Joins `self` (one branch exit) with `other` (sibling branch exit) at `OP_ENDIF`.
    fn join(&mut self, header: &ProgramHeader, other: &Self) {
        for r in 0..header.regs_w64() {
            let a = self.w64[r];
            let b = other.w64[r];
            let ta = a & TYPE_MASK_U8;
            let tb = b & TYPE_MASK_U8;
            if ta != W64_NONE && ta == tb {
                self.w64[r] = ta | ((a | b) & TAINT_U8);
            } else {
                self.w64[r] = W64_NONE;
            }
        }
        for r in 0..header.regs_w128() {
            let a = self.w128[r];
            let b = other.w128[r];
            let ta = a & TYPE_MASK_U8;
            let tb = b & TYPE_MASK_U8;
            if ta != W128_NONE && ta == tb {
                self.w128[r] = ta | ((a | b) & TAINT_U8);
            } else {
                self.w128[r] = W128_NONE;
            }
        }
        for r in 0..header.regs_pk() {
            let a = self.pk[r];
            let b = other.pk[r];
            if (a & TYPE_MASK_U8) == PK_INIT && (b & TYPE_MASK_U8) == PK_INIT {
                self.pk[r] = PK_INIT | ((a | b) & TAINT_U8);
            } else {
                self.pk[r] = PK_NONE;
            }
        }
        for r in 0..header.regs_bytes() {
            let a = self.bytes[r];
            let b = other.bytes[r];
            if a != BYTES_NONE && b != BYTES_NONE {
                let len = (a & BYTES_LEN_MASK_U16).max(b & BYTES_LEN_MASK_U16);
                let taint = (a | b) & BYTES_TAINT_U16;
                self.bytes[r] = len | taint;
            } else {
                self.bytes[r] = BYTES_NONE;
            }
        }
        for g in 0..header.account_group_count() {
            self.guarded_fixed[g] &= other.guarded_fixed[g];
            self.guarded_row[g] &= other.guarded_row[g];
        }
        self.has_invoked &= other.has_invoked;
        self.has_set_return_data |= other.has_set_return_data;
        self.grant_state_clock_tainted |= other.grant_state_clock_tainted;
    }
}

#[derive(Clone, Copy)]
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

impl IfFrame {
    const fn empty() -> Self {
        Self {
            if_pc: 0,
            target_pc: 0,
            in_else: false,
            saved_env: Env::empty(),
            outer_cpis: 0,
            outer_cu: 0,
            then_cpis: 0,
            then_cu: 0,
        }
    }
}

struct VerifyTracker {
    total_instructions: usize,
    total_loops: usize,
    row_loops: usize,
    max_cpi_data_len: usize,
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
}

impl VerifyTracker {
    const fn new(emit_event: bool) -> Self {
        Self {
            total_instructions: 0,
            total_loops: 0,
            row_loops: 0,
            max_cpi_data_len: 0,
            all_programs_pinned: true,
            all_reads_pinned: true,
            all_reads_discriminated: true,
            any_cpi_is_self: false,
            no_clock_branch: true,
            no_clock: true,
            no_unscanned_groups: true,
            uses_introspection: false,
            uses_emit: emit_event,
            uses_return_data: false,
            uses_vault_signing: false,
            uses_grant_state: false,
            uses_dutch_bounty: false,
        }
    }
}

struct LoopContext<'a> {
    pre_loop_env: &'a Env,
    written_carried: CarriedMasks,
    tainted_carried: CarriedMasks,
    wrote_grant_state: bool,
    grant_state_tainted: bool,
}

impl ProgramView<'_> {
    /// Verifies the entire `BVM2` bytecode payload in linear time and returns its deterministic
    /// [`CapabilityManifest`].
    pub fn verify(
        &self,
        self_program_id: &[u8; 32],
        template_flags: u8,
        callee_hasher: Option<&dyn Fn(&[&[u8]]) -> [u8; 32]>,
    ) -> Result<CapabilityManifest, TemplateError> {
        self.verify_with_hasher(self_program_id, template_flags, callee_hasher)
    }

    /// Monomorphized `verify` without a `callee_hasher` callback (zero `&dyn Fn` vtables,
    /// identical verification checks and `CapabilityManifest` with zeroed `callee_set_hash`).
    pub fn verify_no_callee_hash(
        &self,
        self_program_id: &[u8; 32],
        template_flags: u8,
    ) -> Result<CapabilityManifest, TemplateError> {
        let unused = |_: &[&[u8]]| [0u8; 32];
        let none_hasher = if false { Some(unused) } else { None };
        self.verify_with_hasher(self_program_id, template_flags, none_hasher)
    }

    fn verify_with_hasher<F: Fn(&[&[u8]]) -> [u8; 32]>(
        &self,
        self_program_id: &[u8; 32],
        template_flags: u8,
        callee_hasher: Option<F>,
    ) -> Result<CapabilityManifest, TemplateError> {
        if template_flags & !TEMPLATE_FLAGS_MASK != 0 {
            return Err(TemplateError::InvalidFlags(0));
        }

        let header = self.header;
        self.verify_header_limits()?;
        self.verify_accounts()?;
        self.verify_inputs()?;

        let mut env = Env::empty();
        let mut tracker = VerifyTracker::new((header.flags() & PROGRAM_FLAG_EMIT_EVENT) != 0);

        let (expanded_cpis, body_cu) = self.verify_block(
            0,
            self.code.len(),
            LoopScope::Root,
            0,
            &mut env,
            None,
            &mut tracker,
            self_program_id,
            true,
        )?;

        if tracker.total_instructions == 0 || tracker.total_instructions > MAX_VM_INSTRUCTIONS {
            return Err(TemplateError::TooManyInstructions);
        }
        if (header.batch_stride() == 0) != (tracker.row_loops == 0) {
            return Err(TemplateError::InvalidBatch);
        }
        if expanded_cpis > MAX_EXPANDED_CPIS {
            return Err(TemplateError::ExcessiveCpiExpansion);
        }

        let base_cu = static_base_cu(
            header.fixed_account_count(),
            header.batch_stride(),
            header.batch_max_iterations(),
        );
        let worst_case_vm_cu = base_cu
            .checked_add(body_cu)
            .ok_or(TemplateError::ExcessiveComputeUnits)?;
        if worst_case_vm_cu > MAX_WORST_CASE_VM_CU {
            return Err(TemplateError::ExcessiveComputeUnits);
        }

        self.verify_references()?;

        // Compute remaining CapabilityManifest fields.
        let mut max_cpi_accounts = 0usize;
        for cpi in self.cpis {
            let count = if cpi.account_group().is_some() {
                MAX_CPI_ACCOUNTS
            } else {
                cpi.account_len as usize
            };
            if count > max_cpi_accounts {
                max_cpi_accounts = count;
            }
        }

        let fixed_count = header.fixed_account_count();
        let max_iter = header.batch_max_iterations();
        let mut fixed_signers = 0usize;
        let mut fixed_writables = 0usize;
        for c in &self.accounts[..fixed_count] {
            if (c.flags & ACCOUNT_SIGNER) != 0 {
                fixed_signers += 1;
            }
            if (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) != 0 {
                fixed_writables += 1;
            }
        }
        let mut row_signers = 0usize;
        let mut row_writables = 0usize;
        for c in &self.accounts[fixed_count..] {
            if (c.flags & ACCOUNT_SIGNER) != 0 {
                row_signers += 1;
            }
            if (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) != 0 {
                row_writables += 1;
            }
        }
        let max_signer_slots = (fixed_signers + max_iter * row_signers).min(MAX_RUNTIME_ACCOUNTS);
        let max_writable_slots =
            (fixed_writables + max_iter * row_writables).min(MAX_RUNTIME_ACCOUNTS);

        let (pinned_callee_count, callee_set_hash) = crate::kernel::compute_callee_set_hash_with(
            self.cpis,
            fixed_count,
            header.batch_stride(),
            self.accounts,
            self.pubkeys,
            callee_hasher,
        );

        let no_signer_delegation = !self
            .cpi_accounts
            .iter()
            .any(|rec| (rec.flags & ACCOUNT_SIGNER) != 0);
        let no_dynamic_writable = !self
            .accounts
            .iter()
            .any(|c| (c.flags & ACCOUNT_DYNAMIC_WRITABLE) != 0)
            && !self.cpis.iter().any(|c| c.account_group().is_some());
        let strict_readonly_complete = self.accounts.iter().all(|c| {
            (c.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) != 0
                || (c.flags & ACCOUNT_STRICT_READONLY) != 0
        });
        let zero_cpi = self.cpis.is_empty();
        let no_self_reentry = zero_cpi || (tracker.all_programs_pinned && !tracker.any_cpi_is_self);
        let uses_vault_signing = tracker.uses_vault_signing
            || self
                .accounts
                .iter()
                .any(|c| (c.flags & ACCOUNT_VAULT_SIGNER) != 0);

        let manifest = derive_capability_manifest(ManifestFacts {
            all_programs_pinned: tracker.all_programs_pinned,
            all_reads_pinned: tracker.all_reads_pinned,
            all_reads_discriminated: tracker.all_reads_discriminated,
            no_self_reentry,
            no_clock_branch: tracker.no_clock_branch,
            no_clock: tracker.no_clock,
            no_unscanned_groups: tracker.no_unscanned_groups,
            no_signer_delegation,
            no_dynamic_writable,
            strict_readonly_complete,
            zero_cpi,
            immutable: (template_flags & TEMPLATE_FLAG_IMMUTABLE) != 0,
            uses_introspection: tracker.uses_introspection,
            uses_emit: tracker.uses_emit,
            uses_return_data: tracker.uses_return_data,
            has_batch: header.batch_stride() > 0,
            has_groups: header.account_group_count() > 0,
            uses_vault_signing,
            uses_grant_state: tracker.uses_grant_state,
            uses_dutch_bounty: tracker.uses_dutch_bounty,
            worst_case_vm_cu,
            max_expanded_cpis: expanded_cpis as u8,
            max_cpi_accounts: max_cpi_accounts as u8,
            max_signer_slots: max_signer_slots as u8,
            max_writable_slots: max_writable_slots as u8,
            pinned_callee_count,
            max_cpi_data_len: tracker.max_cpi_data_len as u16,
            callee_set_hash,
        });

        if let Err(missing_mask) = check_strict_vault_gate(manifest.cap_flags()) {
            return Err(TemplateError::VaultPolicyNotEligible(missing_mask));
        }

        Ok(manifest)
    }

    fn verify_header_limits(&self) -> Result<(), TemplateError> {
        let h = self.header;
        if h.regs_w64() > MAX_REGS_W64
            || h.regs_w128() > MAX_REGS_W128
            || h.regs_pk() > MAX_REGS_PK
            || h.regs_bytes() > MAX_REGS_BYTES
        {
            return Err(TemplateError::TooManyRegisters);
        }
        if h.carry_limit_w64() > h.regs_w64() {
            return Err(TemplateError::InvalidCarry(h.carry_limit_w64() as u8));
        }
        if h.carry_limit_w128() > h.regs_w128() {
            return Err(TemplateError::InvalidCarry(h.carry_limit_w128() as u8));
        }
        if h.carry_limit_pk() > h.regs_pk() {
            return Err(TemplateError::InvalidCarry(h.carry_limit_pk() as u8));
        }
        if h.carry_limit_bytes() > h.regs_bytes() {
            return Err(TemplateError::InvalidCarry(h.carry_limit_bytes() as u8));
        }
        if h.const_u64_count() > MAX_CONSTS_U64 {
            return Err(TemplateError::InvalidConst(MAX_CONSTS_U64));
        }
        if h.pubkey_count() > MAX_PUBKEYS {
            return Err(TemplateError::InvalidPubkey(MAX_PUBKEYS));
        }
        if h.cpi_count() > MAX_CPI_DESCRIPTORS {
            return Err(TemplateError::InvalidCpi(MAX_CPI_DESCRIPTORS));
        }
        if h.code_word_count() == 0 || h.code_word_count() > MAX_CODE_WORDS {
            return Err(TemplateError::TooManyInstructions);
        }
        if h.batch_stride() > MAX_BATCH_STRIDE
            || (h.batch_stride() == 0) != (h.batch_max_iterations() == 0)
        {
            return Err(TemplateError::InvalidBatch);
        }
        if h.batch_min_iterations() > h.batch_max_iterations() {
            return Err(TemplateError::InvalidMinIterations);
        }
        let runtime_accounts = h
            .fixed_account_count()
            .checked_add(
                h.batch_stride()
                    .checked_mul(h.batch_max_iterations())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        if runtime_accounts > MAX_RUNTIME_ACCOUNTS {
            return Err(TemplateError::TooManyAccounts);
        }
        if h.row_input_count() > MAX_ROW_INPUTS || h.total_input_count() > MAX_INPUTS {
            return Err(TemplateError::TooManyInputs);
        }
        if h.row_input_count() != 0 && h.batch_stride() == 0 {
            return Err(TemplateError::InvalidBatch);
        }
        let input_values = h
            .fixed_input_count()
            .checked_add(
                h.row_input_count()
                    .checked_mul(h.batch_max_iterations())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        if input_values > MAX_INPUT_VALUES {
            return Err(TemplateError::TooManyInputs);
        }
        if h.account_group_count() > MAX_ACCOUNT_GROUPS {
            return Err(TemplateError::TooManyAccountGroups);
        }
        Ok(())
    }

    fn verify_accounts(&self) -> Result<(), TemplateError> {
        let fixed_count = self.header.fixed_account_count();
        let pk_len = self.pubkeys.len();
        let blob_len = self.blob.len();
        for (idx, c) in self.accounts.iter().enumerate() {
            if !check_account_constraint_flags(c.flags, idx >= fixed_count) || c.reserved != [0; 3]
            {
                return Err(TemplateError::InvalidAccountConstraint(idx));
            }
            if c.address_index != NO_INDEX && (c.address_index as usize) >= pk_len {
                return Err(TemplateError::InvalidAccountConstraint(idx));
            }
            if c.owner_a_index != NO_INDEX && (c.owner_a_index as usize) >= pk_len {
                return Err(TemplateError::InvalidAccountConstraint(idx));
            }
            if c.owner_b_index != NO_INDEX {
                if c.owner_a_index == NO_INDEX
                    || (c.owner_b_index as usize) >= pk_len
                    || c.owner_b_index == c.owner_a_index
                {
                    return Err(TemplateError::InvalidAccountConstraint(idx));
                }
            }
            let disc_len = c.disc_len();
            if disc_len == 0 {
                if c.disc_offset() != 0 || c.disc_blob_offset() != 0 {
                    return Err(TemplateError::InvalidAccountConstraint(idx));
                }
            } else {
                if disc_len > MAX_DISC_LEN {
                    return Err(TemplateError::InvalidAccountConstraint(idx));
                }
                let blob_end = c
                    .disc_blob_offset()
                    .checked_add(disc_len)
                    .ok_or(TemplateError::InvalidAccountConstraint(idx))?;
                let data_end = c
                    .disc_offset()
                    .checked_add(disc_len)
                    .ok_or(TemplateError::InvalidAccountConstraint(idx))?;
                if blob_end > blob_len || data_end > c.min_data_len() {
                    return Err(TemplateError::InvalidAccountConstraint(idx));
                }
            }
        }
        Ok(())
    }

    fn verify_inputs(&self) -> Result<(), TemplateError> {
        for (idx, inp) in self.inputs.iter().enumerate() {
            if inp.reserved != 0 || input_type_reg_type(inp.input_type).is_none() {
                return Err(TemplateError::InvalidInput(idx));
            }
            if inp.input_type == INPUT_BYTES {
                if inp.max_len() == 0 || inp.max_len() > MAX_INPUT_BYTES {
                    return Err(TemplateError::InvalidInput(idx));
                }
            } else if inp.max_len() != 0 {
                return Err(TemplateError::InvalidInput(idx));
            }
        }
        Ok(())
    }

    /// Verifies a contiguous word range `[start_pc .. end_pc)` using an explicit `IfFrame` stack
    /// (zero unbounded recursion). Returns `(worst_case_cpis, worst_case_cu)`.
    #[allow(clippy::too_many_arguments)]
    fn verify_block(
        &self,
        start_pc: usize,
        end_pc: usize,
        scope: LoopScope,
        base_if_depth: usize,
        env: &mut Env,
        mut loop_ctx: Option<&mut LoopContext<'_>>,
        tracker: &mut VerifyTracker,
        self_program_id: &[u8; 32],
        count_instructions: bool,
    ) -> Result<(usize, u32), TemplateError> {
        let mut if_stack = [IfFrame::empty(); MAX_IF_DEPTH];
        let mut if_depth = 0usize;

        let mut pc = start_pc;
        let mut cur_cpis = 0usize;
        let mut cur_cu = 0u32;

        while pc < end_pc {
            let cur_limit = if if_depth > 0 {
                if_stack[if_depth - 1].target_pc
            } else {
                end_pc
            };

            let [op, f1, f2, f3] = *self
                .code
                .get(pc)
                .ok_or(TemplateError::InvalidInstruction(pc))?;
            let Some(word_len) = instruction_word_len_bytes(op, f1, f3) else {
                return Err(TemplateError::InvalidInstruction(pc));
            };
            let next_pc = pc
                .checked_add(word_len)
                .ok_or(TemplateError::CountOverflow)?;
            if next_pc > end_pc {
                return Err(TemplateError::InvalidInstruction(pc));
            }

            let w1 = if word_len >= 2 {
                self.word(pc + 1).ok_or(TemplateError::InvalidInstruction(pc))?
            } else {
                0
            };
            let w2 = if word_len >= 3 {
                self.word(pc + 2).ok_or(TemplateError::InvalidInstruction(pc))?
            } else {
                0
            };

            verify_instruction_canonical_bytes(op, f1, f2, f3, w1, w2, pc)?;

            // Handle branch delimiters arriving exactly at `cur_limit` (`top.target_pc`).
            if if_depth > 0 && pc == cur_limit {
                let parent_limit = if if_depth >= 2 {
                    if_stack[if_depth - 2].target_pc
                } else {
                    end_pc
                };
                let top = &mut if_stack[if_depth - 1];
                match op {
                    OP_ELSE => {
                        if top.in_else {
                            return Err(TemplateError::InvalidBranch(pc));
                        }
                        if count_instructions {
                            tracker.total_instructions += 1;
                            if tracker.total_instructions > MAX_VM_INSTRUCTIONS {
                                return Err(TemplateError::TooManyInstructions);
                            }
                        }
                        let skip = u16::from_le_bytes([f2, f3]) as usize;
                        let endif_pc = pc
                            .checked_add(skip)
                            .and_then(|v| v.checked_sub(1))
                            .ok_or(TemplateError::InvalidBranch(pc))?;
                        if endif_pc >= parent_limit {
                            return Err(TemplateError::InvalidBranch(pc));
                        }
                        let end_op = self
                            .code
                            .get(endif_pc)
                            .map(|w| w[0])
                            .ok_or(TemplateError::InvalidBranch(pc))?;
                        if end_op != OP_ENDIF {
                            return Err(TemplateError::InvalidBranch(pc));
                        }
                        let tmp = *env;
                        *env = top.saved_env;
                        top.saved_env = tmp;
                        top.then_cpis = cur_cpis;
                        top.then_cu = cur_cu;
                        top.in_else = true;
                        top.target_pc = endif_pc;
                        cur_cpis = 0;
                        cur_cu = 0;
                        pc = next_pc;
                        continue;
                    }
                    OP_ENDIF => {
                        if count_instructions {
                            tracker.total_instructions += 1;
                            if tracker.total_instructions > MAX_VM_INSTRUCTIONS {
                                return Err(TemplateError::TooManyInstructions);
                            }
                        }
                        if_depth -= 1;
                        let frame = if_stack[if_depth];
                        env.join(self.header, &frame.saved_env);
                        let branch_cpis = frame.then_cpis.max(cur_cpis);
                        let branch_cu = 30u32
                            .checked_add(frame.then_cu.max(cur_cu))
                            .ok_or(TemplateError::ExcessiveComputeUnits)?;
                        cur_cpis = frame
                            .outer_cpis
                            .checked_add(branch_cpis)
                            .ok_or(TemplateError::CountOverflow)?;
                        cur_cu = frame
                            .outer_cu
                            .checked_add(branch_cu)
                            .ok_or(TemplateError::ExcessiveComputeUnits)?;
                        pc = next_pc;
                        continue;
                    }
                    _ => return Err(TemplateError::InvalidBranch(top.if_pc)),
                }
            }

            // Inside an IF/ELSE branch, no instruction may straddle `top.target_pc`.
            if if_depth > 0 && next_pc > cur_limit {
                return Err(TemplateError::InvalidBranch(if_stack[if_depth - 1].if_pc));
            }

            if count_instructions {
                tracker.total_instructions += 1;
                if tracker.total_instructions > MAX_VM_INSTRUCTIONS {
                    return Err(TemplateError::TooManyInstructions);
                }
            }

            match op {
                OP_IF => {
                    if base_if_depth + if_depth >= MAX_IF_DEPTH {
                        return Err(TemplateError::InvalidBranch(pc));
                    }
                    let cond = self.require_reg(env, BANK_W64, f1, RegType::Bool)?;
                    if cond.tainted {
                        tracker.no_clock_branch = false;
                    }
                    let skip = u16::from_le_bytes([f2, f3]) as usize;
                    let target_pc = pc
                        .checked_add(skip)
                        .and_then(|v| v.checked_sub(1))
                        .ok_or(TemplateError::InvalidBranch(pc))?;
                    if target_pc >= cur_limit {
                        return Err(TemplateError::InvalidBranch(pc));
                    }
                    let target_op = self
                        .code
                        .get(target_pc)
                        .map(|w| w[0])
                        .ok_or(TemplateError::InvalidBranch(pc))?;
                    if target_op != OP_ELSE && target_op != OP_ENDIF {
                        return Err(TemplateError::InvalidBranch(pc));
                    }
                    if_stack[if_depth] = IfFrame {
                        if_pc: pc,
                        target_pc,
                        in_else: false,
                        saved_env: *env,
                        outer_cpis: cur_cpis,
                        outer_cu: cur_cu,
                        then_cpis: 0,
                        then_cu: 0,
                    };
                    if_depth += 1;
                    cur_cpis = 0;
                    cur_cu = 0;
                    pc = next_pc;
                    continue;
                }
                OP_ELSE | OP_ENDIF => {
                    return Err(TemplateError::InvalidBranch(pc));
                }
                OP_FOREACH | OP_REPEAT => {
                    if scope.in_loop() {
                        return Err(TemplateError::InvalidLoop(pc));
                    }
                    tracker.total_loops += 1;
                    if tracker.total_loops > MAX_LOOPS {
                        return Err(TemplateError::InvalidLoop(pc));
                    }
                    let (loop_scope, max_passes, body_words) = if op == OP_FOREACH {
                        if self.header.batch_stride() == 0 {
                            return Err(TemplateError::InvalidBatch);
                        }
                        tracker.row_loops += 1;
                        let body_words = u16::from_le_bytes([f2, f3]) as usize;
                        (LoopScope::Rows, self.header.batch_max_iterations(), body_words)
                    } else {
                        let count_slot = self.require_reg(env, BANK_W64, f1, RegType::U64)?;
                        if count_slot.tainted {
                            tracker.no_clock_branch = false;
                        }
                        let (w1_0, w1_1, _, _) = unpack_b4(w1);
                        let body_words = u16::from_le_bytes([w1_0, w1_1]) as usize;
                        (LoopScope::Count, f2 as usize, body_words)
                    };

                    let body_start = next_pc;
                    let body_end = body_start
                        .checked_add(body_words)
                        .ok_or(TemplateError::CountOverflow)?;
                    if body_end > cur_limit {
                        return Err(if op == OP_FOREACH {
                            TemplateError::InvalidBatch
                        } else {
                            TemplateError::InvalidLoop(pc)
                        });
                    }

                    let (loop_cpis, loop_cu) = self.verify_loop(
                        body_start,
                        body_end,
                        loop_scope,
                        max_passes,
                        base_if_depth + if_depth,
                        env,
                        tracker,
                        self_program_id,
                    )?;
                    cur_cpis = cur_cpis
                        .checked_add(loop_cpis)
                        .ok_or(TemplateError::CountOverflow)?;
                    cur_cu = cur_cu
                        .checked_add(loop_cu)
                        .ok_or(TemplateError::ExcessiveComputeUnits)?;
                    pc = body_end;
                    continue;
                }
                _ => {
                    let (inst_cpis, inst_cu) = self.verify_instruction(
                        op,
                        f1,
                        f2,
                        f3,
                        w1,
                        w2,
                        pc,
                        scope,
                        env,
                        loop_ctx.as_deref_mut(),
                        tracker,
                        self_program_id,
                    )?;
                    cur_cpis = cur_cpis
                        .checked_add(inst_cpis)
                        .ok_or(TemplateError::CountOverflow)?;
                    cur_cu = cur_cu
                        .checked_add(inst_cu)
                        .ok_or(TemplateError::ExcessiveComputeUnits)?;
                    pc = next_pc;
                }
            }
        }

        if if_depth > 0 {
            return Err(TemplateError::InvalidBranch(if_stack[if_depth - 1].if_pc));
        }

        Ok((cur_cpis, cur_cu))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn verify_loop(
        &self,
        body_start: usize,
        body_end: usize,
        loop_scope: LoopScope,
        max_passes: usize,
        base_if_depth: usize,
        env: &mut Env,
        tracker: &mut VerifyTracker,
        self_program_id: &[u8; 32],
    ) -> Result<(usize, u32), TemplateError> {
        let pre_loop_env = *env;
        let pre_taint = pre_loop_env.carried_taint_masks(self.header);
        let pre_grant_tainted = pre_loop_env.grant_state_clock_tainted;

        // Pass 1: full verification + instruction counting + CU/CPI calculation.
        let mut body_env = pre_loop_env;
        body_env.clear_scratch(self.header);
        let mut ctx = LoopContext {
            pre_loop_env: &pre_loop_env,
            written_carried: CarriedMasks::ZERO,
            tainted_carried: CarriedMasks::ZERO,
            wrote_grant_state: false,
            grant_state_tainted: false,
        };
        let (body_cpis, body_cu) = self.verify_block(
            body_start,
            body_end,
            loop_scope,
            base_if_depth,
            &mut body_env,
            Some(&mut ctx),
            tracker,
            self_program_id,
            true,
        )?;

        let mut total_taint = pre_taint;
        total_taint.or_assign(ctx.tainted_carried);
        let mut total_grant_tainted =
            pre_grant_tainted || body_env.grant_state_clock_tainted || ctx.grant_state_tainted;

        // Bounded O(body) taint fixpoint for carried registers & grant state across loop
        // iterations: triggers ONLY when a carried register or grant state newly became
        // clock-tainted inside this loop.
        if tracker.no_clock_branch
            && (!total_taint.is_subset_of(pre_taint)
                || (total_grant_tainted && !pre_grant_tainted))
        {
            let mut pass2_env = pre_loop_env;
            pass2_env.clear_scratch(self.header);
            pass2_env.apply_carried_taint(self.header, total_taint);
            pass2_env.grant_state_clock_tainted = total_grant_tainted;
            let mut ctx2 = LoopContext {
                pre_loop_env: &pre_loop_env,
                written_carried: CarriedMasks::ZERO,
                tainted_carried: CarriedMasks::ZERO,
                wrote_grant_state: false,
                grant_state_tainted: false,
            };
            let _ = self.verify_block(
                body_start,
                body_end,
                loop_scope,
                base_if_depth,
                &mut pass2_env,
                Some(&mut ctx2),
                tracker,
                self_program_id,
                false,
            )?;
            let mut after2 = total_taint;
            after2.or_assign(ctx2.tainted_carried);
            let after2_grant_tainted = total_grant_tainted
                || pass2_env.grant_state_clock_tainted
                || ctx2.grant_state_tainted;

            if tracker.no_clock_branch
                && (!after2.is_subset_of(total_taint)
                    || (after2_grant_tainted && !total_grant_tainted))
            {
                // Conservatively taint all carried registers written anywhere in the loop (and
                // grant state if written) and run one final sound check (strictly <= 3 passes = O(body)).
                let mut conservative = after2;
                conservative.or_assign(ctx.written_carried);
                let conservative_grant_tainted = after2_grant_tainted || ctx.wrote_grant_state;
                let mut pass3_env = pre_loop_env;
                pass3_env.clear_scratch(self.header);
                pass3_env.apply_carried_taint(self.header, conservative);
                pass3_env.grant_state_clock_tainted = conservative_grant_tainted;
                let mut ctx3 = LoopContext {
                    pre_loop_env: &pre_loop_env,
                    written_carried: CarriedMasks::ZERO,
                    tainted_carried: CarriedMasks::ZERO,
                    wrote_grant_state: false,
                    grant_state_tainted: false,
                };
                let _ = self.verify_block(
                    body_start,
                    body_end,
                    loop_scope,
                    base_if_depth,
                    &mut pass3_env,
                    Some(&mut ctx3),
                    tracker,
                    self_program_id,
                    false,
                )?;
                total_taint = conservative;
                total_grant_tainted = conservative_grant_tainted;
            } else {
                total_taint = after2;
                total_grant_tainted = after2_grant_tainted;
            }
        }

        // Loop exit: keep pre-loop carried types + merged taint, clear loop-local scratch regs.
        *env = pre_loop_env;
        env.apply_carried_taint(self.header, total_taint);
        env.grant_state_clock_tainted = total_grant_tainted;
        env.clear_scratch(self.header);

        let loop_cpis = body_cpis
            .checked_mul(max_passes)
            .ok_or(TemplateError::CountOverflow)?;
        let per_pass_cu = 30u32
            .checked_add(body_cu)
            .ok_or(TemplateError::ExcessiveComputeUnits)?;
        let loop_cu = 60u32
            .checked_add(
                per_pass_cu
                    .checked_mul(max_passes as u32)
                    .ok_or(TemplateError::ExcessiveComputeUnits)?,
            )
            .ok_or(TemplateError::ExcessiveComputeUnits)?;

        Ok((loop_cpis, loop_cu))
    }

    #[allow(clippy::too_many_arguments)]
    fn verify_instruction(
        &self,
        op: u8,
        f1: u8,
        f2: u8,
        f3: u8,
        w1: u32,
        w2: u32,
        pc: usize,
        scope: LoopScope,
        env: &mut Env,
        loop_ctx: Option<&mut LoopContext<'_>>,
        tracker: &mut VerifyTracker,
        self_program_id: &[u8; 32],
    ) -> Result<(usize, u32), TemplateError> {
        let dst_r3 = f1 & 0x3F;
        let a_r3 = ((f1 >> 6) & 0x03) | ((f2 & 0x0F) << 2);
        let b_r3 = ((f2 >> 4) & 0x0F) | ((f3 & 0x03) << 4);
        let sub_r3 = f3 >> 2;
        let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

        let mut cpis = 0usize;
        let mut extra_len = 0usize;

        match op {
            OP_LOAD_INPUT => {
                if scope == LoopScope::Count && (f2 & ITERATION_INPUT_BIT) != 0 {
                    return Err(TemplateError::InvalidLoop(pc));
                }
                let desc = self
                    .input_descriptor(f2, scope.in_row_loop())
                    .ok_or(TemplateError::InvalidInput(f2 as usize))?;
                let reg_type = input_type_reg_type(desc.input_type)
                    .ok_or(TemplateError::InvalidInput(f2 as usize))?;
                let slot = SlotInfo {
                    reg_type,
                    bytes_max_len: if desc.input_type == INPUT_BYTES {
                        desc.max_len()
                    } else {
                        0
                    },
                    tainted: false,
                };
                self.write_reg(env, f1, slot, loop_ctx)?;
            }

            OP_CONST => match f1 {
                CONST_BOOL => {
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Bool,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                CONST_U64 | CONST_I64 => {
                    if (f3 as usize) >= self.consts_u64.len() {
                        return Err(TemplateError::InvalidConst(f3 as usize));
                    }
                    let reg_type = if f1 == CONST_U64 {
                        RegType::U64
                    } else {
                        RegType::I64
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                CONST_PUBKEY => {
                    if (f3 as usize) >= self.pubkeys.len() {
                        return Err(TemplateError::InvalidPubkey(f3 as usize));
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Pubkey,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                CONST_U128 | CONST_I128 => {
                    let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    let end = off.checked_add(len).ok_or(TemplateError::InvalidBlobRange)?;
                    if len != 16 || end > self.blob.len() {
                        return Err(TemplateError::InvalidBlobRange);
                    }
                    let reg_type = if f1 == CONST_U128 {
                        RegType::U128
                    } else {
                        RegType::I128
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                CONST_BYTES => {
                    let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    let end = off.checked_add(len).ok_or(TemplateError::InvalidBlobRange)?;
                    if len > MAX_RETURN_DATA_LEN || end > self.blob.len() {
                        return Err(TemplateError::InvalidBlobRange);
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Bytes,
                            bytes_max_len: len,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                _ => return Err(TemplateError::InvalidInstruction(pc)),
            },

            OP_MOVE => {
                let src = self.require_any_in_bank(env, f1, f3)?;
                self.write_reg(env, f2, src, loop_ctx)?;
            }

            OP_ALU_64 => {
                let imm = (sub_r3 & ALU_FLAG_IMM_RHS) != 0;
                let alu_op = sub_r3 & ALU_SUB_MASK;
                let (in_a, in_b, out_ty) = match alu_op {
                    ALU64_ADD_U64..=ALU64_BIT_XOR_U64 => {
                        (RegType::U64, Some(RegType::U64), RegType::U64)
                    }
                    ALU64_ADD_I64..=ALU64_MAX_I64 => {
                        (RegType::I64, Some(RegType::I64), RegType::I64)
                    }
                    ALU64_BOOL_AND | ALU64_BOOL_OR => {
                        (RegType::Bool, Some(RegType::Bool), RegType::Bool)
                    }
                    ALU64_BOOL_NOT => (RegType::Bool, None, RegType::Bool),
                    ALU64_CAST_U64_TO_I64 => (RegType::U64, None, RegType::I64),
                    ALU64_CAST_I64_TO_U64 => (RegType::I64, None, RegType::U64),
                    ALU64_NEG_I64 => (RegType::I64, None, RegType::I64),
                    ALU64_ABS_I64 => (RegType::I64, None, RegType::U64),
                    _ => return Err(TemplateError::InvalidInstruction(pc)),
                };
                let sa = self.require_reg(env, BANK_W64, a_r3, in_a)?;
                let mut tainted = sa.tainted;
                if let Some(b_ty) = in_b {
                    if !imm {
                        let sb = self.require_reg(env, BANK_W64, b_r3, b_ty)?;
                        tainted |= sb.tainted;
                    }
                }
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: out_ty,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_ALU_128 => {
                let imm = (sub_r3 & ALU_FLAG_IMM_RHS) != 0;
                let alu_op = sub_r3 & ALU_SUB_MASK;
                let (in_a, in_b, out_ty) = match alu_op {
                    ALU128_ADD_U128..=ALU128_MAX_U128
                    | ALU128_BIT_AND_U128..=ALU128_BIT_XOR_U128 => {
                        (RegType::U128, Some(RegType::U128), RegType::U128)
                    }
                    ALU128_SHL_U128 | ALU128_SHR_U128 => {
                        (RegType::U128, Some(RegType::U64), RegType::U128)
                    }
                    ALU128_ADD_I128..=ALU128_MAX_I128 => {
                        (RegType::I128, Some(RegType::I128), RegType::I128)
                    }
                    ALU128_CAST_U64_TO_U128 => (RegType::U64, None, RegType::U128),
                    ALU128_CAST_I64_TO_U128 => (RegType::I64, None, RegType::U128),
                    ALU128_CAST_U64_TO_I128 => (RegType::U64, None, RegType::I128),
                    ALU128_CAST_I64_TO_I128 => (RegType::I64, None, RegType::I128),
                    ALU128_CAST_U128_TO_U64 => (RegType::U128, None, RegType::U64),
                    ALU128_CAST_U128_TO_I64 => (RegType::U128, None, RegType::I64),
                    ALU128_CAST_I128_TO_I64 => (RegType::I128, None, RegType::I64),
                    ALU128_CAST_I128_TO_U64 => (RegType::I128, None, RegType::U64),
                    ALU128_CAST_U128_TO_I128 => (RegType::U128, None, RegType::I128),
                    ALU128_CAST_I128_TO_U128 => (RegType::I128, None, RegType::U128),
                    ALU128_NEG_I128 => (RegType::I128, None, RegType::I128),
                    ALU128_ABS_I128 => (RegType::I128, None, RegType::U128),
                    _ => return Err(TemplateError::InvalidInstruction(pc)),
                };
                let sa = self.require_reg(env, in_a.bank(), a_r3, in_a)?;
                let mut tainted = sa.tainted;
                if let Some(b_ty) = in_b {
                    if !imm {
                        let sb = self.require_reg(env, b_ty.bank(), b_r3, b_ty)?;
                        tainted |= sb.tainted;
                    }
                }
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: out_ty,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_MUL_DIV => {
                let is_u128 = (f1 & MUL_DIV_FLAG_IS_U128) != 0;
                let (bank, ty) = if is_u128 {
                    (BANK_W128, RegType::U128)
                } else {
                    (BANK_W64, RegType::U64)
                };
                let sa = self.require_reg(env, bank, f3, ty)?;
                let sb = self.require_reg(env, bank, w1_0, ty)?;
                let sc = self.require_reg(env, bank, w1_1, ty)?;
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: ty,
                        bytes_max_len: 0,
                        tainted: sa.tainted || sb.tainted || sc.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_POW10 => {
                let exp = self.require_reg(env, BANK_W64, f3, RegType::U64)?;
                let out_ty = if f1 == POW10_FLAG_U64 {
                    RegType::U64
                } else {
                    RegType::U128
                };
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: out_ty,
                        bytes_max_len: 0,
                        tainted: exp.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_SIGNED_DELTA => {
                let (in_ty, out_ty) = match sub_r3 {
                    DELTA_U64_TO_I64 => (RegType::U64, RegType::I64),
                    DELTA_U64_TO_I128 => (RegType::U64, RegType::I128),
                    DELTA_I64_TO_I128 => (RegType::I64, RegType::I128),
                    DELTA_U128_TO_I128 => (RegType::U128, RegType::I128),
                    _ => return Err(TemplateError::InvalidInstruction(pc)),
                };
                let sa = self.require_reg(env, in_ty.bank(), a_r3, in_ty)?;
                let sb = self.require_reg(env, in_ty.bank(), b_r3, in_ty)?;
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: out_ty,
                        bytes_max_len: 0,
                        tainted: sa.tainted || sb.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_CMP_64 => {
                let signed = (sub_r3 & CMP_FLAG_SIGNED) != 0;
                let is_bool = (sub_r3 & CMP_FLAG_BOOL) != 0;
                let imm = (sub_r3 & CMP_FLAG_IMM_RHS) != 0;
                let in_ty = if is_bool {
                    RegType::Bool
                } else if signed {
                    RegType::I64
                } else {
                    RegType::U64
                };
                let sa = self.require_reg(env, BANK_W64, a_r3, in_ty)?;
                let mut tainted = sa.tainted;
                if !imm {
                    let sb = self.require_reg(env, BANK_W64, b_r3, in_ty)?;
                    tainted |= sb.tainted;
                }
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: RegType::Bool,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_CMP_128 => {
                let signed = (sub_r3 & CMP_FLAG_SIGNED) != 0;
                let imm = (sub_r3 & CMP_FLAG_IMM_RHS) != 0;
                let in_ty = if signed { RegType::I128 } else { RegType::U128 };
                let sa = self.require_reg(env, BANK_W128, a_r3, in_ty)?;
                let mut tainted = sa.tainted;
                if !imm {
                    let sb = self.require_reg(env, BANK_W128, b_r3, in_ty)?;
                    tainted |= sb.tainted;
                }
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: RegType::Bool,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_EQ_FIXED => {
                let is_bytes = (sub_r3 & EQ_FIXED_FLAG_BYTES) != 0;
                let (bank, ty) = if is_bytes {
                    (BANK_BYTES, RegType::Bytes)
                } else {
                    (BANK_PK, RegType::Pubkey)
                };
                let sa = self.require_reg(env, bank, a_r3, ty)?;
                let sb = self.require_reg(env, bank, b_r3, ty)?;
                if is_bytes {
                    extra_len = sa.bytes_max_len.max(sb.bytes_max_len);
                }
                self.write_reg(
                    env,
                    dst_r3,
                    SlotInfo {
                        reg_type: RegType::Bool,
                        bytes_max_len: 0,
                        tainted: sa.tainted || sb.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_SELECT => {
                let cond = self.require_reg(env, BANK_W64, f3, RegType::Bool)?;
                let st = self.require_any_in_bank(env, f1, w1_0)?;
                let sf = self.require_any_in_bank(env, f1, w1_1)?;
                if st.reg_type != sf.reg_type {
                    return Err(TemplateError::TypeMismatch);
                }
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: st.reg_type,
                        bytes_max_len: st.bytes_max_len.max(sf.bytes_max_len),
                        tainted: cond.tainted || st.tainted || sf.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_REQUIRE => {
                self.require_reg(env, BANK_W64, f1, RegType::Bool)?;
            }

            OP_BREAK_IF => {
                if !scope.in_loop() {
                    return Err(TemplateError::InvalidLoop(pc));
                }
                let cond = self.require_reg(env, BANK_W64, f1, RegType::Bool)?;
                if cond.tainted {
                    tracker.no_clock_branch = false;
                }
            }

            OP_ACCOUNT_META => match f1 {
                META_KEY | META_OWNER | META_LAMPORTS | META_DATA_LEN | META_IS_EMPTY
                | META_IS_WRITABLE => {
                    self.resolve_account_in_scope(f3, scope, pc)?;
                    let reg_type = match f1 {
                        META_KEY | META_OWNER => RegType::Pubkey,
                        META_LAMPORTS | META_DATA_LEN => RegType::U64,
                        META_IS_EMPTY | META_IS_WRITABLE => RegType::Bool,
                        _ => unreachable!(),
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                META_LOOP_INDEX => {
                    if !scope.in_loop() {
                        return Err(TemplateError::InvalidLoop(pc));
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::U64,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                META_GROUP_LEN => {
                    if (f3 as usize) >= self.header.account_group_count() {
                        return Err(TemplateError::InvalidAccountGroup(pc));
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::U64,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                META_GRANT_OWNER | META_GRANT_DELEGATE | META_GRANT_CALLER => {
                    tracker.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Pubkey,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                META_GRANT_READY_SLOT | META_GRANT_RUNS_USED | META_GRANT_MAX_RUNS => {
                    tracker.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::U64,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                META_GRANT_EXPIRY_TS => {
                    tracker.uses_grant_state = true;
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::I64,
                            bytes_max_len: 0,
                            tainted: false,
                        },
                        loop_ctx,
                    )?;
                }
                _ => return Err(TemplateError::InvalidInstruction(pc)),
            },

            OP_READ_ACCOUNT => {
                let constraint = self.resolve_account_in_scope(f3, scope, pc)?;
                if constraint.address_index == NO_INDEX && constraint.owner_a_index == NO_INDEX {
                    tracker.all_reads_pinned = false;
                }
                if constraint.address_index == NO_INDEX && constraint.disc_len == 0 {
                    tracker.all_reads_discriminated = false;
                }

                let kind = f1 & READ_KIND_MASK;
                let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
                let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;

                let mut tainted = false;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, RegType::U64)?.tainted;
                }

                if kind == READ_BYTES {
                    let safe_borrow = (constraint.flags & ACCOUNT_STRICT_READONLY) != 0
                        || (self.cpis.is_empty()
                            && (constraint.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE))
                                == 0);
                    if !safe_borrow {
                        return Err(TemplateError::InvalidInstruction(pc));
                    }
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, RegType::U64)?.tainted;
                        MAX_RETURN_DATA_LEN
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        if static_len == 0 || static_len > MAX_RETURN_DATA_LEN {
                            return Err(TemplateError::InvalidInstruction(pc));
                        }
                        if !dyn_off {
                            let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                            let end = off
                                .checked_add(static_len)
                                .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                            if end > constraint.min_data_len() {
                                return Err(TemplateError::ReadOutOfBounds(pc));
                            }
                        }
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Bytes,
                            bytes_max_len: max_len,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                } else {
                    let (reg_type, width) =
                        read_scalar_spec(kind).ok_or(TemplateError::InvalidInstruction(pc))?;
                    if !dyn_off {
                        let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                        let end = off
                            .checked_add(width)
                            .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                        if end > constraint.min_data_len() {
                            return Err(TemplateError::ReadOutOfBounds(pc));
                        }
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                }
            }

            OP_REVALIDATE_ACCOUNT => {
                self.resolve_account_in_scope(f1, scope, pc)?;
            }

            OP_READ_BYTES => {
                let src = self.require_reg(env, BANK_BYTES, f3, RegType::Bytes)?;
                let kind = f1 & READ_KIND_MASK;
                let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
                let (reg_type, _) =
                    read_scalar_spec(kind).ok_or(TemplateError::InvalidInstruction(pc))?;
                let mut tainted = src.tainted;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, RegType::U64)?.tainted;
                }
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_SLICE_BYTES => {
                let src = self.require_reg(env, BANK_BYTES, f3, RegType::Bytes)?;
                let dyn_off = (f1 & SLICE_FLAG_DYN_OFFSET) != 0;
                let dyn_len = (f1 & SLICE_FLAG_DYN_LEN) != 0;
                let mut tainted = src.tainted;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, RegType::U64)?.tainted;
                }
                let max_len = if dyn_len {
                    tainted |= self.require_reg(env, BANK_W64, w1_2, RegType::U64)?.tainted;
                    src.bytes_max_len
                } else {
                    let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                    if static_len > MAX_RETURN_DATA_LEN {
                        return Err(TemplateError::InvalidInstruction(pc));
                    }
                    src.bytes_max_len.min(static_len)
                };
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: RegType::Bytes,
                        bytes_max_len: max_len,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_BYTES_LEN => {
                let src = self.require_reg(env, BANK_BYTES, f2, RegType::Bytes)?;
                self.write_reg(
                    env,
                    f1,
                    SlotInfo {
                        reg_type: RegType::U64,
                        bytes_max_len: 0,
                        tainted: src.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_CAPTURE_RETURN_DATA => {
                tracker.uses_return_data = true;
                if f2 == NO_INDEX {
                    if !env.has_invoked {
                        return Err(TemplateError::InvalidReturnData(pc));
                    }
                } else {
                    if scope == LoopScope::Count && (f2 & ITERATION_ACCOUNT_BIT) != 0 {
                        return Err(TemplateError::InvalidLoop(pc));
                    }
                    let prog = self
                        .account_constraint(f2, scope.in_row_loop())
                        .ok_or(TemplateError::InvalidReturnData(pc))?;
                    if (prog.flags & ACCOUNT_EXECUTABLE) == 0 {
                        return Err(TemplateError::InvalidReturnData(pc));
                    }
                }
                self.write_reg(
                    env,
                    f1,
                    SlotInfo {
                        reg_type: RegType::Bytes,
                        bytes_max_len: MAX_RETURN_DATA_LEN,
                        tainted: false,
                    },
                    loop_ctx,
                )?;
            }

            OP_SHA256 => {
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                if seg_len == 0 || seg_len > MAX_SHA256_SEGMENTS {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
                let (max_bytes, tainted) =
                    self.verify_segment_run(seg_start, seg_len, env, MAX_RETURN_DATA_LEN, pc, false)?;
                extra_len = max_bytes;
                self.write_reg(
                    env,
                    f1,
                    SlotInfo {
                        reg_type: RegType::Pubkey,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_VERIFY_MERKLE => {
                let leaf = self.require_reg(env, BANK_PK, f3, RegType::Pubkey)?;
                let root = self.require_reg(env, BANK_PK, w1_0, RegType::Pubkey)?;
                let proof = self.require_reg(env, BANK_BYTES, w1_1, RegType::Bytes)?;
                extra_len = proof.bytes_max_len;
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: RegType::Bool,
                        bytes_max_len: 0,
                        tainted: leaf.tainted || root.tainted || proof.tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_DERIVE_PDA | OP_CREATE_PDA => {
                if scope == LoopScope::Count && (f3 & ITERATION_ACCOUNT_BIT) != 0 {
                    return Err(TemplateError::InvalidLoop(pc));
                }
                let prog = self
                    .account_constraint(f3, scope.in_row_loop())
                    .ok_or(TemplateError::InvalidInstruction(pc))?;
                if (prog.flags & ACCOUNT_EXECUTABLE) == 0 {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
                if prog.address_index == NO_INDEX {
                    tracker.all_programs_pinned = false;
                }
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let seg_len = w1_2 as usize;
                let seg_end = seg_start
                    .checked_add(seg_len)
                    .ok_or(TemplateError::CountOverflow)?;
                if seg_len == 0 || seg_len > MAX_PDA_SEEDS || seg_end > self.data_segments.len() {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
                let mut tainted = false;
                if op == OP_CREATE_PDA {
                    tainted |= self.require_reg(env, BANK_W64, w1_3, RegType::U64)?.tainted;
                }
                for offset in 0..seg_len {
                    let seg_idx = seg_start + offset;
                    let (seed_len, seg_tainted) =
                        self.verify_segment(seg_idx, &self.data_segments[seg_idx], env)?;
                    if seed_len > MAX_PDA_SEED_LEN {
                        return Err(TemplateError::InvalidDataSegment(seg_idx));
                    }
                    tainted |= seg_tainted;
                }
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: RegType::Pubkey,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_CLOCK => {
                tracker.no_clock = false;
                let reg_type = match f1 {
                    CLOCK_SLOT | CLOCK_EPOCH => RegType::U64,
                    CLOCK_UNIX_TIMESTAMP => RegType::I64,
                    _ => return Err(TemplateError::InvalidInstruction(pc)),
                };
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type,
                        bytes_max_len: 0,
                        tainted: true,
                    },
                    loop_ctx,
                )?;
            }

            OP_IX_META => {
                self.require_instructions_sysvar(f3, pc)?;
                tracker.uses_introspection = true;
                let (out_ty, tainted) = match f1 {
                    IX_META_COUNT | IX_META_CURRENT_IDX => (RegType::U64, false),
                    IX_META_PROGRAM => {
                        let s = self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                        (RegType::Pubkey, s.tainted)
                    }
                    IX_META_ACCT_COUNT | IX_META_DATA_LEN => {
                        let s = self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                        (RegType::U64, s.tainted)
                    }
                    IX_META_ACCT_KEY => {
                        let s0 = self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                        let s1 = self.require_reg(env, BANK_W64, w1_1, RegType::U64)?;
                        (RegType::Pubkey, s0.tainted || s1.tainted)
                    }
                    IX_META_ACCT_FLAGS => {
                        let s0 = self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                        let s1 = self.require_reg(env, BANK_W64, w1_1, RegType::U64)?;
                        (RegType::U64, s0.tainted || s1.tainted)
                    }
                    _ => return Err(TemplateError::InvalidInstruction(pc)),
                };
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: out_ty,
                        bytes_max_len: 0,
                        tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_IX_READ => {
                self.require_instructions_sysvar(f3, pc)?;
                tracker.uses_introspection = true;
                let s_ix = self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                let s_off = self.require_reg(env, BANK_W64, w1_1, RegType::U64)?;
                let mut tainted = s_ix.tainted || s_off.tainted;

                let kind = f1 & READ_KIND_MASK;
                let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
                if kind == READ_BYTES {
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, RegType::U64)?.tainted;
                        MAX_RETURN_DATA_LEN
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        if static_len == 0 || static_len > MAX_RETURN_DATA_LEN {
                            return Err(TemplateError::InvalidInstruction(pc));
                        }
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Bytes,
                            bytes_max_len: max_len,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                } else {
                    let (reg_type, _) =
                        read_scalar_spec(kind).ok_or(TemplateError::InvalidInstruction(pc))?;
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                }
            }

            OP_INVOKE | OP_INVOKE_VAULT_SIGNED => {
                if env.has_set_return_data {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                if f2 != NO_INDEX {
                    let cond = self.require_reg(env, BANK_W64, f2, RegType::Bool)?;
                    if cond.tainted {
                        tracker.no_clock_branch = false;
                    }
                }
                let is_vault_signed = op == OP_INVOKE_VAULT_SIGNED;
                let data_len = self.verify_cpi_invoke(
                    f1 as usize,
                    pc,
                    scope,
                    env,
                    tracker,
                    self_program_id,
                    is_vault_signed,
                )?;
                if data_len > tracker.max_cpi_data_len {
                    tracker.max_cpi_data_len = data_len;
                }
                if is_vault_signed {
                    tracker.uses_vault_signing = true;
                }
                env.has_invoked = true;
                cpis = 1;
            }

            OP_GUARD_SIGNER_GROUP => {
                let group = f2 as usize;
                if group >= self.header.account_group_count() {
                    return Err(TemplateError::InvalidAccountGroup(pc));
                }
                self.resolve_account_in_scope(f3, scope, pc)?;

                let allowed_mask = (w1 as u64) | ((w2 as u64) << 32);
                let fixed = self.header.fixed_account_count();
                let stride = self.header.batch_stride();
                let valid_bits = if scope.in_row_loop() {
                    fixed + stride
                } else {
                    fixed
                };
                let valid_mask = if valid_bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << valid_bits) - 1
                };
                let disallowed = allowed_mask & !valid_mask;
                if disallowed != 0 {
                    if scope == LoopScope::Count {
                        let row_bits = fixed + stride;
                        let with_rows_mask = if row_bits >= 64 {
                            u64::MAX
                        } else {
                            (1u64 << row_bits) - 1
                        };
                        if (disallowed & with_rows_mask) != 0 {
                            return Err(TemplateError::InvalidLoop(pc));
                        }
                    }
                    return Err(TemplateError::InvalidAccountGroup(pc));
                }

                if (f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) == 0 {
                    env.mark_guarded(group, f3);
                }
            }

            OP_EMIT => {
                tracker.uses_emit = true;
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                if seg_len == 0 || seg_len > MAX_OUTPUT_SEGMENTS {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                let seg_end = seg_start
                    .checked_add(seg_len)
                    .ok_or(TemplateError::CountOverflow)?;
                if seg_end > self.data_segments.len() {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                let (max_bytes, _) =
                    self.verify_segment_run(seg_start, seg_len, env, MAX_RETURN_DATA_LEN, pc, true)?;
                let first = &self.data_segments[seg_start];
                if first.kind != DATA_LITERAL || first.len() < MIN_EMIT_TAG_LEN {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                let tag = &self.blob[first.offset()..first.offset() + first.len()];
                if tag.starts_with(&RUN_EVENT_TAG_FAMILY) {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                extra_len = max_bytes;
            }

            OP_SET_RETURN_DATA => {
                if scope.in_loop() || env.has_set_return_data {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                tracker.uses_return_data = true;
                let seg_len = f2 as usize;
                let seg_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                if seg_len == 0 || seg_len > MAX_OUTPUT_SEGMENTS {
                    return Err(TemplateError::InvalidOutput(pc));
                }
                let (max_bytes, _) =
                    self.verify_segment_run(seg_start, seg_len, env, MAX_RETURN_DATA_LEN, pc, true)?;
                extra_len = max_bytes;
                env.has_set_return_data = true;
            }

            OP_READ_BOUND_PARAM => {
                tracker.uses_grant_state = true;
                let kind = f1 & READ_KIND_MASK;
                let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
                let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;

                let mut tainted = false;
                if dyn_off {
                    tainted |= self.require_reg(env, BANK_W64, w1_0, RegType::U64)?.tainted;
                }

                if kind == READ_BYTES {
                    let max_len = if dyn_len {
                        tainted |= self.require_reg(env, BANK_W64, w1_2, RegType::U64)?.tainted;
                        MAX_BOUND_PARAMS_BYTES
                    } else {
                        let static_len = u16::from_le_bytes([w1_2, w1_3]) as usize;
                        if static_len == 0 || static_len > MAX_BOUND_PARAMS_BYTES {
                            return Err(TemplateError::InvalidInstruction(pc));
                        }
                        if !dyn_off {
                            let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                            let end = off
                                .checked_add(static_len)
                                .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                            if end > MAX_BOUND_PARAMS_BYTES {
                                return Err(TemplateError::ReadOutOfBounds(pc));
                            }
                        }
                        static_len
                    };
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type: RegType::Bytes,
                            bytes_max_len: max_len,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                } else {
                    let (reg_type, width) =
                        read_scalar_spec(kind).ok_or(TemplateError::InvalidInstruction(pc))?;
                    if !dyn_off {
                        let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                        let end = off
                            .checked_add(width)
                            .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                        if end > MAX_BOUND_PARAMS_BYTES {
                            return Err(TemplateError::ReadOutOfBounds(pc));
                        }
                    }
                    self.write_reg(
                        env,
                        f2,
                        SlotInfo {
                            reg_type,
                            bytes_max_len: 0,
                            tainted,
                        },
                        loop_ctx,
                    )?;
                }
            }

            OP_READ_GRANT_STATE => {
                tracker.uses_grant_state = true;
                let (reg_type, width) =
                    read_scalar_spec(f1).ok_or(TemplateError::InvalidInstruction(pc))?;
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let end = off
                    .checked_add(width)
                    .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                if end > MAX_GRANT_STATE_LEN {
                    return Err(TemplateError::ReadOutOfBounds(pc));
                }
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type,
                        bytes_max_len: 0,
                        tainted: env.grant_state_clock_tainted,
                    },
                    loop_ctx,
                )?;
            }

            OP_WRITE_GRANT_STATE => {
                tracker.uses_grant_state = true;
                let (reg_type, width) =
                    read_scalar_spec(f1).ok_or(TemplateError::InvalidInstruction(pc))?;
                let off = u16::from_le_bytes([w1_0, w1_1]) as usize;
                let end = off
                    .checked_add(width)
                    .ok_or(TemplateError::ReadOutOfBounds(pc))?;
                if end > MAX_GRANT_STATE_LEN {
                    return Err(TemplateError::ReadOutOfBounds(pc));
                }
                let src = self.require_reg(env, reg_type.bank(), f2, reg_type)?;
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

            OP_DUTCH_BOUNTY => {
                tracker.no_clock = false;
                tracker.uses_dutch_bounty = true;
                let explicit_ready = (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) != 0;
                if !explicit_ready {
                    tracker.uses_grant_state = true;
                }
                self.require_reg(env, BANK_W64, f3, RegType::U64)?;
                self.require_reg(env, BANK_W64, w1_0, RegType::U64)?;
                self.require_reg(env, BANK_W64, w1_1, RegType::U64)?;
                if explicit_ready {
                    self.require_reg(env, BANK_W64, w1_2, RegType::U64)?;
                }
                self.write_reg(
                    env,
                    f2,
                    SlotInfo {
                        reg_type: RegType::U64,
                        bytes_max_len: 0,
                        tainted: true,
                    },
                    loop_ctx,
                )?;
            }

            _ => return Err(TemplateError::InvalidInstruction(pc)),
        }

        let cu = static_instruction_cu_bytes(op, f1, f3, extra_len);
        Ok((cpis, cu))
    }

    #[allow(clippy::too_many_arguments)]
    fn verify_cpi_invoke(
        &self,
        cpi_idx: usize,
        pc: usize,
        scope: LoopScope,
        env: &Env,
        tracker: &mut VerifyTracker,
        self_program_id: &[u8; 32],
        allow_vault_signer: bool,
    ) -> Result<usize, TemplateError> {
        let desc = self.cpis.get(cpi_idx).ok_or(TemplateError::InvalidCpi(cpi_idx))?;
        if desc.reserved != [0; 2] {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }
        if let Some(group) = desc.account_group() {
            if group >= self.header.account_group_count() {
                return Err(TemplateError::InvalidCpi(cpi_idx));
            }
        }
        if desc.account_len as usize > MAX_CPI_ACCOUNTS {
            return Err(TemplateError::TooManyCpiAccounts(cpi_idx));
        }
        if desc.max_data_len() > MAX_CPI_DATA_LEN {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }
        let account_start = desc.account_start();
        let account_end = account_start
            .checked_add(desc.account_len as usize)
            .ok_or(TemplateError::CountOverflow)?;
        let segment_start = desc.segment_start();
        let segment_end = segment_start
            .checked_add(desc.segment_len as usize)
            .ok_or(TemplateError::CountOverflow)?;
        if account_end > self.cpi_accounts.len() || segment_end > self.data_segments.len() {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }

        if scope == LoopScope::Count {
            if (desc.program_account & ITERATION_ACCOUNT_BIT) != 0
                || self.cpi_accounts[account_start..account_end]
                    .iter()
                    .any(|rec| (rec.account & ITERATION_ACCOUNT_BIT) != 0)
            {
                return Err(TemplateError::InvalidLoop(pc));
            }
        }

        let program = self
            .account_constraint(desc.program_account, scope.in_row_loop())
            .ok_or(TemplateError::InvalidCpi(cpi_idx))?;
        if (program.flags & ACCOUNT_EXECUTABLE) == 0 {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }
        if program.address_index == NO_INDEX {
            tracker.all_programs_pinned = false;
        } else if self.pubkeys[program.address_index as usize].bytes == *self_program_id {
            tracker.any_cpi_is_self = true;
        }

        let mut has_vault_signer = false;
        for offset in 0..desc.account_len as usize {
            let rec_idx = account_start + offset;
            let rec = &self.cpi_accounts[rec_idx];
            let constraint = self
                .account_constraint(rec.account, scope.in_row_loop())
                .ok_or(TemplateError::InvalidCpiAccount(rec_idx))?;
            if !authorize_cpi_account_flags_static_ex(
                constraint.flags,
                rec.flags,
                allow_vault_signer,
            ) {
                return Err(TemplateError::InvalidCpiAccount(rec_idx));
            }
            if (rec.flags & ACCOUNT_VAULT_SIGNER) != 0 {
                has_vault_signer = true;
            }
            if let Some(group) = desc.account_group() {
                if (rec.flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER)) != 0
                    && !env.is_pair_guarded(group, rec.account)
                {
                    tracker.no_unscanned_groups = false;
                }
            }
        }
        if allow_vault_signer && !has_vault_signer {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }

        let mut max_len = 0usize;
        for offset in 0..desc.segment_len as usize {
            let seg_idx = segment_start + offset;
            let (len, _) = self.verify_segment(seg_idx, &self.data_segments[seg_idx], env)?;
            max_len = max_len
                .checked_add(len)
                .ok_or(TemplateError::CountOverflow)?;
        }
        if max_len > MAX_CPI_DATA_LEN || desc.max_data_len() != max_len {
            return Err(TemplateError::InvalidCpi(cpi_idx));
        }
        Ok(max_len)
    }

    fn verify_segment_run(
        &self,
        seg_start: usize,
        seg_len: usize,
        env: &Env,
        max_total_bytes: usize,
        pc: usize,
        is_output: bool,
    ) -> Result<(usize, bool), TemplateError> {
        let seg_end = seg_start
            .checked_add(seg_len)
            .ok_or(TemplateError::CountOverflow)?;
        if seg_end > self.data_segments.len() {
            return Err(if is_output {
                TemplateError::InvalidOutput(pc)
            } else {
                TemplateError::InvalidDataSegment(seg_start)
            });
        }
        let mut total = 0usize;
        let mut tainted = false;
        for offset in 0..seg_len {
            let seg_idx = seg_start + offset;
            let (len, seg_tainted) =
                self.verify_segment(seg_idx, &self.data_segments[seg_idx], env)?;
            total = total
                .checked_add(len)
                .ok_or(TemplateError::CountOverflow)?;
            tainted |= seg_tainted;
        }
        if total > max_total_bytes {
            return Err(if is_output {
                TemplateError::InvalidOutput(pc)
            } else {
                TemplateError::InvalidInstruction(pc)
            });
        }
        Ok((total, tainted))
    }

    fn verify_segment(
        &self,
        seg_idx: usize,
        seg: &DataSegment,
        env: &Env,
    ) -> Result<(usize, bool), TemplateError> {
        if seg.kind == DATA_LITERAL {
            if seg.register != NO_INDEX || seg.len() == 0 {
                return Err(TemplateError::InvalidDataSegment(seg_idx));
            }
            let end = seg
                .offset()
                .checked_add(seg.len())
                .ok_or(TemplateError::InvalidBlobRange)?;
            if end > self.blob.len() {
                return Err(TemplateError::InvalidBlobRange);
            }
            return Ok((seg.len(), false));
        }

        if seg.offset() != 0 || seg.len() != 0 {
            return Err(TemplateError::InvalidDataSegment(seg_idx));
        }
        let (expected_ty, fixed_width) =
            data_segment_reg_spec(seg.kind).ok_or(TemplateError::InvalidDataSegment(seg_idx))?;
        let slot = self.require_reg(env, expected_ty.bank(), seg.register, expected_ty)?;
        let len = if seg.kind == DATA_REG_BYTES {
            slot.bytes_max_len
        } else {
            fixed_width
        };
        Ok((len, slot.tainted))
    }

    fn resolve_account_in_scope(
        &self,
        reference: u8,
        scope: LoopScope,
        pc: usize,
    ) -> Result<&AccountConstraint, TemplateError> {
        if scope == LoopScope::Count && (reference & ITERATION_ACCOUNT_BIT) != 0 {
            return Err(TemplateError::InvalidLoop(pc));
        }
        self.account_constraint(reference, scope.in_row_loop())
            .ok_or(TemplateError::InvalidAccountConstraint(reference as usize))
    }

    fn require_instructions_sysvar(&self, acct_ref: u8, pc: usize) -> Result<(), TemplateError> {
        let pinned = self
            .account_constraint(acct_ref, false)
            .filter(|c| c.address_index != NO_INDEX)
            .and_then(|c| self.pubkeys.get(c.address_index as usize))
            .is_some_and(|pk| pk.bytes == INSTRUCTIONS_SYSVAR_ID);
        if !pinned {
            return Err(TemplateError::InvalidIntrospection(pc));
        }
        Ok(())
    }

    fn require_any_in_bank(&self, env: &Env, bank: u8, reg: u8) -> Result<SlotInfo, TemplateError> {
        if (reg as usize) >= self.header.regs_for_bank(bank) {
            return Err(TemplateError::InvalidRegister(reg));
        }
        env.get(bank, reg)
            .ok_or(TemplateError::RegisterNotInitialized(reg))
    }

    fn require_reg(
        &self,
        env: &Env,
        bank: u8,
        reg: u8,
        expected: RegType,
    ) -> Result<SlotInfo, TemplateError> {
        let slot = self.require_any_in_bank(env, bank, reg)?;
        if slot.reg_type != expected {
            return Err(TemplateError::TypeMismatch);
        }
        Ok(slot)
    }

    fn write_reg(
        &self,
        env: &mut Env,
        dst: u8,
        slot: SlotInfo,
        loop_ctx: Option<&mut LoopContext<'_>>,
    ) -> Result<(), TemplateError> {
        let bank = slot.reg_type.bank();
        if (dst as usize) >= self.header.regs_for_bank(bank) {
            return Err(TemplateError::InvalidRegister(dst));
        }
        if let Some(ctx) = loop_ctx {
            let carry_limit = self.header.carry_limit_for_bank(bank);
            if (dst as usize) < carry_limit {
                let Some(pre) = ctx.pre_loop_env.get(bank, dst) else {
                    return Err(TemplateError::InvalidCarry(dst));
                };
                if pre.reg_type != slot.reg_type {
                    return Err(TemplateError::InvalidCarry(dst));
                }
                if bank == BANK_BYTES && slot.bytes_max_len > pre.bytes_max_len {
                    return Err(TemplateError::InvalidCarry(dst));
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

    /// Complete reference coverage across ALL 5 tables (`cpis`, `cpi_accounts`, `data_segments`,
    /// `consts_u64`, `pubkeys`) so no dead or unvalidated record can hide in a finalized template.
    #[inline(never)]
    fn verify_references(&self) -> Result<(), TemplateError> {
        const MAX_CPI_ACCT_WORDS: usize =
            (MAX_TEMPLATE_PAYLOAD_LEN / size_of::<CpiAccountRecord>()).div_ceil(64);
        const MAX_SEGMENT_WORDS: usize =
            (MAX_TEMPLATE_PAYLOAD_LEN / size_of::<DataSegment>()).div_ceil(64);

        if self.cpi_accounts.len() <= 64 && self.data_segments.len() <= 64 {
            self.verify_references_in::<1, 1>()
        } else {
            self.verify_references_in::<MAX_CPI_ACCT_WORDS, MAX_SEGMENT_WORDS>()
        }
    }

    fn verify_references_in<const CPI_ACCT_WORDS: usize, const SEGMENT_WORDS: usize>(
        &self,
    ) -> Result<(), TemplateError> {
        let mut cpis_used = [0u64; 1]; // MAX_CPI_DESCRIPTORS == 64
        let mut cpi_accts_used = [0u64; CPI_ACCT_WORDS];
        let mut segs_used = [0u64; SEGMENT_WORDS];
        let mut consts_used = [0u64; 2]; // MAX_CONSTS_U64 == 128
        let mut pubkeys_used = [0u64; 2]; // MAX_PUBKEYS == 128

        // Mark pubkeys referenced by AccountConstraints.
        for c in self.accounts {
            if c.address_index != NO_INDEX {
                mark(&mut pubkeys_used, c.address_index as usize);
            }
            if c.owner_a_index != NO_INDEX {
                mark(&mut pubkeys_used, c.owner_a_index as usize);
            }
            if c.owner_b_index != NO_INDEX {
                mark(&mut pubkeys_used, c.owner_b_index as usize);
            }
        }

        // Walk code words linearly (every instruction already canonical).
        let mut pc = 0usize;
        while pc < self.code.len() {
            let [op, f1, f2, f3] = self.code[pc];
            let word_len = crate::kernel::instruction_word_len_bytes(op, f1, f3).unwrap_or(1);
            let w1 = if word_len >= 2 && pc + 1 < self.code.len() {
                u32::from_le_bytes(self.code[pc + 1])
            } else {
                0
            };
            let (w1_0, w1_1, w1_2, _) = unpack_b4(w1);

            match op {
                OP_CONST => match f1 {
                    CONST_U64 | CONST_I64 => mark(&mut consts_used, f3 as usize),
                    CONST_PUBKEY => mark(&mut pubkeys_used, f3 as usize),
                    _ => {}
                },
                OP_INVOKE | OP_INVOKE_VAULT_SIGNED => {
                    let cpi_idx = f1 as usize;
                    mark(&mut cpis_used, cpi_idx);
                    if let Some(desc) = self.cpis.get(cpi_idx) {
                        let a_start = desc.account_start();
                        for i in a_start..a_start.saturating_add(desc.account_len as usize) {
                            mark(&mut cpi_accts_used, i);
                        }
                        let s_start = desc.segment_start();
                        for i in s_start..s_start.saturating_add(desc.segment_len as usize) {
                            mark(&mut segs_used, i);
                        }
                    }
                }
                OP_SHA256 | OP_EMIT | OP_SET_RETURN_DATA => {
                    let s_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let s_len = f2 as usize;
                    for i in s_start..s_start.saturating_add(s_len) {
                        mark(&mut segs_used, i);
                    }
                }
                OP_DERIVE_PDA | OP_CREATE_PDA => {
                    let s_start = u16::from_le_bytes([w1_0, w1_1]) as usize;
                    let s_len = w1_2 as usize;
                    for i in s_start..s_start.saturating_add(s_len) {
                        mark(&mut segs_used, i);
                    }
                }
                _ => {}
            }
            pc += word_len;
        }

        if let Some(i) = first_unmarked(&cpis_used, self.cpis.len()) {
            return Err(TemplateError::InvalidCpi(i));
        }
        if let Some(i) = first_unmarked(&cpi_accts_used, self.cpi_accounts.len()) {
            return Err(TemplateError::InvalidCpiAccount(i));
        }
        if let Some(i) = first_unmarked(&segs_used, self.data_segments.len()) {
            return Err(TemplateError::InvalidDataSegment(i));
        }
        if let Some(i) = first_unmarked(&consts_used, self.consts_u64.len()) {
            return Err(TemplateError::InvalidConst(i));
        }
        if let Some(i) = first_unmarked(&pubkeys_used, self.pubkeys.len()) {
            return Err(TemplateError::InvalidPubkey(i));
        }
        Ok(())
    }
}

#[inline(always)]
fn mark(bits: &mut [u64], index: usize) {
    if let Some(word) = bits.get_mut(index / 64) {
        *word |= 1u64 << (index % 64);
    }
}

fn first_unmarked(bits: &[u64], len: usize) -> Option<usize> {
    let full_words = len / 64;
    for (w_idx, &word) in bits.iter().take(full_words).enumerate() {
        if word != u64::MAX {
            return Some(w_idx * 64 + (!word).trailing_zeros() as usize);
        }
    }
    let rem = len % 64;
    if rem > 0 {
        let mask = (1u64 << rem) - 1;
        let word = bits.get(full_words).copied().unwrap_or(0);
        if (word & mask) != mask {
            return Some(full_words * 64 + ((!word) & mask).trailing_zeros() as usize);
        }
    }
    None
}
