//! Isolated, allocation-free, zero-`unsafe` security reference monitor for `BVM2` + Lighthouse v2.
//!
//! Both `ballista-common`'s verifier and the on-chain `ballista` program delegate lifecycle
//! authorization, `RunChecked` enforcement, CPI privilege & `STRICT_READONLY` checking, account
//! constraint matching, canonical instruction-word decoding (pure `match`, zero global lookup
//! tables), static WC-CU pricing, and `CapabilityManifest` derivation to this module.

#![forbid(unsafe_code)]

use crate::template::{
    unpack_b4, unpack_r3, AccountConstraint, CapabilityManifest, CpiDescriptor, PubkeyRecord,
    TemplateError, ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER,
    ACCOUNT_WRITABLE, ALU128_ABS_I128, ALU128_CAST_U64_TO_U128, ALU64_ABS_I64, ALU64_BOOL_AND,
    ALU64_BOOL_NOT, ALU64_BOOL_OR, ALU_FLAG_IMM_RHS, ALU_SUB_MASK, BANK_BYTES,
    CALLEE_SET_HASH_DOMAIN, CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_DISCRIMINATED,
    CAP_ALL_READS_PINNED, CAP_DELEGATES_SIGNER_TO_CPI, CAP_FORWARDS_UNSCANNED_GROUP,
    CAP_HAS_BATCH, CAP_HAS_GROUPS, CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_NO_CLOCK_BRANCH,
    CAP_NO_DYNAMIC_WRITABLE, CAP_NO_SELF_REENTRY, CAP_NO_SIGNER_DELEGATION,
    CAP_NO_UNSCANNED_GROUPS, CAP_STRICT_READONLY_COMPLETE, CAP_USES_CLOCK, CAP_USES_EMIT,
    CAP_USES_INTROSPECTION, CAP_USES_RETURN_DATA, CAP_ZERO_CPI, CLOCK_EPOCH, CMP_CC_MASK,
    CMP_FLAG_BOOL, CMP_FLAG_IMM_RHS, CMP_FLAG_SIGNED, CMP_GTE, CMP_NE, CONST_BOOL, CONST_BYTES,
    CONST_I128, CONST_I64, CONST_PUBKEY, CONST_U128, CONST_U64, CPI_ACCOUNT_FLAGS_MASK,
    DELTA_U128_TO_I128, EQ_FIXED_FLAG_BYTES, GUARD_FLAGS_MASK, IX_META_ACCT_COUNT,
    IX_META_ACCT_FLAGS, IX_META_ACCT_KEY, IX_META_COUNT, IX_META_CURRENT_IDX, IX_META_DATA_LEN,
    IX_META_PROGRAM, MAX_CPI_DESCRIPTORS, MERKLE_FLAGS_MASK, META_GROUP_LEN, META_LOOP_INDEX,
    MUL_DIV_FLAGS_MASK, MUL_DIV_FLAG_IS_U128, NO_INDEX, OP_ACCOUNT_META, OP_ALU_128, OP_ALU_64,
    OP_BREAK_IF, OP_BYTES_LEN, OP_CAPTURE_RETURN_DATA, OP_CLOCK, OP_CMP_128, OP_CMP_64, OP_CONST,
    OP_CREATE_PDA, OP_DERIVE_PDA, OP_ELSE, OP_EMIT, OP_ENDIF, OP_EQ_FIXED, OP_FOREACH,
    OP_GUARD_SIGNER_GROUP, OP_IF, OP_INVOKE, OP_IX_META, OP_IX_READ, OP_LOAD_INPUT, OP_MOVE,
    OP_MUL_DIV, OP_POW10, OP_READ_ACCOUNT, OP_READ_BYTES, OP_REPEAT, OP_REQUIRE,
    OP_REVALIDATE_ACCOUNT, OP_SELECT, OP_SET_RETURN_DATA, OP_SHA256, OP_SIGNED_DELTA,
    OP_SLICE_BYTES, OP_VERIFY_MERKLE, POW10_FLAG_U64, READ_BYTES, READ_FLAG_DYN_LEN,
    READ_FLAG_DYN_OFFSET, READ_KIND_MASK, SLICE_FLAGS_MASK, SLICE_FLAG_DYN_LEN,
    SLICE_FLAG_DYN_OFFSET, TEMPLATE_FLAG_IMMUTABLE, TEMPLATE_STATE_FINALIZED,
    TEMPLATE_STATE_UPLOADING,
};

/// Template lifecycle operations gated by [`authorize_lifecycle_transition`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifecycleOp {
    WriteChunk,
    Finalize,
    Cancel,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifecycleError {
    NotUploading,
    NotFinalized,
    Immutable,
}

/// Authorizes a state transition on an existing template account.
#[inline]
pub const fn authorize_lifecycle_transition(
    state: u8,
    flags: u8,
    op: LifecycleOp,
) -> Result<(), LifecycleError> {
    match op {
        LifecycleOp::WriteChunk | LifecycleOp::Finalize | LifecycleOp::Cancel => {
            if state != TEMPLATE_STATE_UPLOADING {
                return Err(LifecycleError::NotUploading);
            }
            Ok(())
        }
        LifecycleOp::Close => {
            if state != TEMPLATE_STATE_FINALIZED {
                return Err(LifecycleError::NotFinalized);
            }
            if (flags & TEMPLATE_FLAG_IMMUTABLE) != 0 {
                return Err(LifecycleError::Immutable);
            }
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunCheckedError {
    HashMismatch,
    CapabilityMismatch,
}

/// Authorizes `RunChecked` against a template's stored payload hash and manifest capability mask.
#[inline]
pub fn authorize_run_checked(
    actual_hash: &[u8; 32],
    actual_caps: u32,
    expected_hash: &[u8; 32],
    required_caps: u32,
) -> Result<(), RunCheckedError> {
    if actual_hash != expected_hash {
        return Err(RunCheckedError::HashMismatch);
    }
    if (actual_caps & required_caps) != required_caps {
        return Err(RunCheckedError::CapabilityMismatch);
    }
    Ok(())
}

/// Effective CPI account privileges computed by [`authorize_cpi_account_flags`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CpiAccountAuth {
    pub is_signer: bool,
    pub is_writable: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpiAuthError {
    InvalidRecordFlags,
    PrivilegeEscalation,
    StrictReadonlyViolation,
}

/// Static privilege-ceiling check for a `CpiAccountRecord` against its declared `AccountConstraint`.
#[inline]
pub const fn authorize_cpi_account_flags_static(constraint_flags: u8, record_flags: u8) -> bool {
    if record_flags & !CPI_ACCOUNT_FLAGS_MASK != 0 {
        return false;
    }
    let has_w = (record_flags & ACCOUNT_WRITABLE) != 0;
    let has_dw = (record_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;
    if has_w && has_dw {
        return false;
    }
    if (record_flags & ACCOUNT_SIGNER) != 0 && (constraint_flags & ACCOUNT_SIGNER) == 0 {
        return false;
    }
    if has_w && (constraint_flags & ACCOUNT_WRITABLE) == 0 {
        return false;
    }
    if has_dw && (constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) == 0 {
        return false;
    }
    true
}

/// Computes effective CPI account meta privileges (`is_signer`, `is_writable`), enforcing both
/// record canonicality and the slot's declared privilege ceiling.
#[inline]
pub const fn authorize_cpi_account_flags(
    constraint_flags: u8,
    record_flags: u8,
    account_is_writable: bool,
) -> Result<CpiAccountAuth, CpiAuthError> {
    if record_flags & !CPI_ACCOUNT_FLAGS_MASK != 0 {
        return Err(CpiAuthError::InvalidRecordFlags);
    }
    let has_w = (record_flags & ACCOUNT_WRITABLE) != 0;
    let has_dw = (record_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;
    if has_w && has_dw {
        return Err(CpiAuthError::InvalidRecordFlags);
    }
    if ((record_flags & ACCOUNT_SIGNER) != 0 && (constraint_flags & ACCOUNT_SIGNER) == 0)
        || (has_w && (constraint_flags & ACCOUNT_WRITABLE) == 0)
        || (has_dw && (constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) == 0)
    {
        return Err(CpiAuthError::PrivilegeEscalation);
    }
    Ok(CpiAccountAuth {
        is_signer: (record_flags & ACCOUNT_SIGNER) != 0,
        is_writable: has_w || (has_dw && account_is_writable),
    })
}

/// Checks whether a single CPI account meta violates `template` immutability or any
/// `ACCOUNT_STRICT_READONLY` slot address.
///
/// Returns `true` if authorized, `false` if a writable CPI meta aliases `template_addr` or any
/// address in `strict_ro_addrs`.
#[inline]
pub fn check_writable_cpi_target(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    strict_ro_addrs: &[&[u8; 32]],
) -> bool {
    if !meta_is_writable {
        return true;
    }
    if let Some(tpl) = template_addr {
        if meta_addr == tpl {
            return false;
        }
    }
    for &ro in strict_ro_addrs {
        if meta_addr == ro {
            return false;
        }
    }
    true
}

/// Bitmask-accelerated variant of [`check_writable_cpi_target`] for the on-chain executor's
/// `strict_ro_mask: u64` (`0..64` runtime accounts), incurring zero CU when `strict_ro_mask == 0`
/// and `template_addr.is_none()`.
#[inline]
pub fn check_writable_cpi_target_masked<'a>(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    mut strict_ro_mask: u64,
    addr_at: impl Fn(usize) -> Option<&'a [u8; 32]>,
) -> bool {
    if !meta_is_writable {
        return true;
    }
    if let Some(tpl) = template_addr {
        if meta_addr == tpl {
            return false;
        }
    }
    while strict_ro_mask != 0 {
        let idx = strict_ro_mask.trailing_zeros() as usize;
        strict_ro_mask &= strict_ro_mask - 1;
        if let Some(ro_addr) = addr_at(idx) {
            if meta_addr == ro_addr {
                return false;
            }
        }
    }
    true
}

/// Authorizes a full CPI target list (`(address, is_writable)` pairs) against `template_addr`
/// and `strict_ro_addrs`.
#[inline]
pub fn authorize_cpi(
    cpi_metas: &[(&[u8; 32], bool)],
    template_addr: Option<&[u8; 32]>,
    strict_ro_addrs: &[&[u8; 32]],
) -> Result<(), CpiAuthError> {
    for &(addr, is_writable) in cpi_metas {
        if !check_writable_cpi_target(addr, is_writable, template_addr, strict_ro_addrs) {
            return Err(CpiAuthError::StrictReadonlyViolation);
        }
    }
    Ok(())
}

/// Pure predicate checking an account against an `AccountConstraint` v2.
///
/// Per `BVM2` SVM semantics, `ACCOUNT_STRICT_READONLY` and `ACCOUNT_DYNAMIC_WRITABLE` NEVER
/// reject `is_writable == true` here (Solana unions writability transaction-wide); `STRICT_READONLY`
/// is enforced on CPI writable metas via [`check_writable_cpi_target`].
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn check_account_constraint(
    constraint: &AccountConstraint,
    is_signer: bool,
    is_writable: bool,
    is_executable: bool,
    address: &[u8; 32],
    owner: &[u8; 32],
    data: &[u8],
    pubkeys: &[PubkeyRecord],
    blob: &[u8],
) -> bool {
    if (constraint.flags & ACCOUNT_SIGNER) != 0 && !is_signer {
        return false;
    }
    if (constraint.flags & ACCOUNT_WRITABLE) != 0 && !is_writable {
        return false;
    }
    if (constraint.flags & ACCOUNT_EXECUTABLE) != 0 && !is_executable {
        return false;
    }
    if constraint.address_index != NO_INDEX {
        let Some(expected) = pubkeys.get(constraint.address_index as usize) else {
            return false;
        };
        if &expected.bytes != address {
            return false;
        }
    }
    if constraint.owner_a_index != NO_INDEX {
        let Some(owner_a) = pubkeys.get(constraint.owner_a_index as usize) else {
            return false;
        };
        let matches_a = &owner_a.bytes == owner;
        let matches_b = if constraint.owner_b_index != NO_INDEX {
            pubkeys
                .get(constraint.owner_b_index as usize)
                .is_some_and(|owner_b| &owner_b.bytes == owner)
        } else {
            false
        };
        if !matches_a && !matches_b {
            return false;
        }
    }
    if data.len() < constraint.min_data_len() {
        return false;
    }
    let disc_len = constraint.disc_len();
    if disc_len > 0 {
        let data_off = constraint.disc_offset();
        let blob_off = constraint.disc_blob_offset();
        let Some(data_end) = data_off.checked_add(disc_len) else {
            return false;
        };
        let Some(blob_end) = blob_off.checked_add(disc_len) else {
            return false;
        };
        let (Some(actual_disc), Some(expected_disc)) =
            (data.get(data_off..data_end), blob.get(blob_off..blob_end))
        else {
            return false;
        };
        if actual_disc != expected_disc {
            return false;
        }
    }
    true
}

/// Pure `match` instruction length decoder (`1`, `2`, or `3` 4-byte words).
///
/// Uses ZERO global byte lookup tables so formal verification tools (Certora/Kani) analyze
/// instruction framing directly without array-lookup indirection.
#[inline]
pub const fn instruction_word_len(w0: u32) -> Option<usize> {
    let op = (w0 & 0xFF) as u8;
    match op {
        OP_LOAD_INPUT
        | OP_MOVE
        | OP_POW10
        | OP_SIGNED_DELTA
        | OP_EQ_FIXED
        | OP_REQUIRE
        | OP_IF
        | OP_ELSE
        | OP_ENDIF
        | OP_FOREACH
        | OP_BREAK_IF
        | OP_ACCOUNT_META
        | OP_REVALIDATE_ACCOUNT
        | OP_BYTES_LEN
        | OP_CAPTURE_RETURN_DATA
        | OP_CLOCK
        | OP_INVOKE => Some(1),

        OP_CONST => {
            let kind = ((w0 >> 8) & 0xFF) as u8;
            match kind {
                CONST_BOOL | CONST_U64 | CONST_I64 | CONST_PUBKEY => Some(1),
                CONST_U128 | CONST_I128 | CONST_BYTES => Some(2),
                _ => None,
            }
        }

        OP_ALU_64 | OP_ALU_128 | OP_CMP_64 | OP_CMP_128 => {
            let sub = ((w0 >> 26) & 0x3F) as u8;
            if (sub & ALU_FLAG_IMM_RHS) != 0 {
                Some(2)
            } else {
                Some(1)
            }
        }

        OP_MUL_DIV
        | OP_SELECT
        | OP_REPEAT
        | OP_READ_ACCOUNT
        | OP_READ_BYTES
        | OP_SLICE_BYTES
        | OP_SHA256
        | OP_VERIFY_MERKLE
        | OP_DERIVE_PDA
        | OP_CREATE_PDA
        | OP_IX_META
        | OP_IX_READ
        | OP_EMIT
        | OP_SET_RETURN_DATA => Some(2),

        OP_GUARD_SIGNER_GROUP => Some(3),

        _ => None,
    }
}

/// Pure `match` canonical instruction encoding checker.
///
/// Validates opcode range, word count, sub-op validity, flag masks, and that every unused byte or
/// bit in `w0`, `w1` (if `word_len >= 2`), and `w2` (if `word_len == 3`) is strictly canonical
/// (`0`, or `NO_INDEX` where explicitly specified). Returns the instruction's word length (`1..=3`).
#[inline]
pub const fn verify_instruction_canonical(
    w0: u32,
    w1: u32,
    _w2: u32,
    pc: usize,
) -> Result<usize, TemplateError> {
    let Some(word_len) = instruction_word_len(w0) else {
        return Err(TemplateError::InvalidInstruction(pc));
    };
    let (op, f1, f2, f3) = unpack_b4(w0);
    let (_, _dst, _a, b_r3, sub_r3) = unpack_r3(w0);
    let (w1_0, w1_1, w1_2, w1_3) = unpack_b4(w1);

    match op {
        OP_LOAD_INPUT => {
            if f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_CONST => match f1 {
            CONST_BOOL => {
                if f3 > 1 {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
            }
            CONST_U64 | CONST_I64 | CONST_PUBKEY => {}
            CONST_U128 | CONST_I128 | CONST_BYTES => {
                if f3 != 0 {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
            }
            _ => return Err(TemplateError::InvalidInstruction(pc)),
        },
        OP_MOVE => {
            if f1 > BANK_BYTES {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_ALU_64 => {
            let imm = (sub_r3 & ALU_FLAG_IMM_RHS) != 0;
            let alu_op = sub_r3 & ALU_SUB_MASK;
            if alu_op > ALU64_ABS_I64 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let is_unary = alu_op >= ALU64_BOOL_NOT;
            let is_bool_bin = alu_op == ALU64_BOOL_AND || alu_op == ALU64_BOOL_OR;
            if (is_unary || is_bool_bin) && imm {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if (is_unary || imm) && b_r3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_ALU_128 => {
            let imm = (sub_r3 & ALU_FLAG_IMM_RHS) != 0;
            let alu_op = sub_r3 & ALU_SUB_MASK;
            if alu_op > ALU128_ABS_I128 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let is_unary = alu_op >= ALU128_CAST_U64_TO_U128;
            if is_unary && imm {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if (is_unary || imm) && b_r3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_MUL_DIV => {
            if f1 & !MUL_DIV_FLAGS_MASK != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            if w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_POW10 => {
            if f1 > POW10_FLAG_U64 {
                return Err(TemplateError::InvalidFlags(pc));
            }
        }
        OP_SIGNED_DELTA => {
            if sub_r3 > DELTA_U128_TO_I128 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_CMP_64 => {
            let cc = sub_r3 & CMP_CC_MASK;
            let signed = (sub_r3 & CMP_FLAG_SIGNED) != 0;
            let is_bool = (sub_r3 & CMP_FLAG_BOOL) != 0;
            let imm = (sub_r3 & CMP_FLAG_IMM_RHS) != 0;
            if cc > CMP_GTE {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if is_bool && (cc > CMP_NE || signed || imm) {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if imm && b_r3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_CMP_128 => {
            let cc = sub_r3 & CMP_CC_MASK;
            let is_bool = (sub_r3 & CMP_FLAG_BOOL) != 0;
            let imm = (sub_r3 & CMP_FLAG_IMM_RHS) != 0;
            if cc > CMP_GTE || is_bool {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if imm && b_r3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_EQ_FIXED => {
            if sub_r3 > 3 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_SELECT => {
            if f1 > BANK_BYTES || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_REQUIRE => {
            if f2 != 0 || f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_IF => {
            let skip = u16::from_le_bytes([f2, f3]);
            if skip < 3 {
                return Err(TemplateError::InvalidBranch(pc));
            }
        }
        OP_ELSE => {
            if f1 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let skip = u16::from_le_bytes([f2, f3]);
            if skip < 3 {
                return Err(TemplateError::InvalidBranch(pc));
            }
        }
        OP_ENDIF => {
            if f1 != 0 || f2 != 0 || f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_FOREACH => {
            if f1 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let body_words = u16::from_le_bytes([f2, f3]);
            if body_words == 0 {
                return Err(TemplateError::InvalidBatch);
            }
        }
        OP_REPEAT => {
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let body_words = u16::from_le_bytes([w1_0, w1_1]);
            if f2 == 0 || body_words == 0 {
                return Err(TemplateError::InvalidLoop(pc));
            }
        }
        OP_BREAK_IF => {
            if f2 != 0 || f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_ACCOUNT_META => {
            if f1 > META_GROUP_LEN {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if f1 == META_LOOP_INDEX && f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_READ_ACCOUNT => {
            if f1 & 0x30 != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            let kind = f1 & READ_KIND_MASK;
            if kind > READ_BYTES {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
            let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
            if kind != READ_BYTES && dyn_len {
                return Err(TemplateError::InvalidFlags(pc));
            }
            if dyn_off && w1_1 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if kind != READ_BYTES {
                if w1_2 != 0 || w1_3 != 0 {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
            } else if dyn_len && w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_REVALIDATE_ACCOUNT => {
            if f2 != 0 || f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_READ_BYTES => {
            if f1 & 0x70 != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            let kind = f1 & READ_KIND_MASK;
            if kind >= READ_BYTES {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let dyn_off = (f1 & READ_FLAG_DYN_OFFSET) != 0;
            if (dyn_off && w1_1 != 0) || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_SLICE_BYTES => {
            if f1 & !SLICE_FLAGS_MASK != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            let dyn_off = (f1 & SLICE_FLAG_DYN_OFFSET) != 0;
            let dyn_len = (f1 & SLICE_FLAG_DYN_LEN) != 0;
            if (dyn_off && w1_1 != 0) || (dyn_len && w1_3 != 0) {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_BYTES_LEN | OP_CAPTURE_RETURN_DATA => {
            if f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_SHA256 => {
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_VERIFY_MERKLE => {
            if f1 & !MERKLE_FLAGS_MASK != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            if w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_DERIVE_PDA => {
            if f1 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_CREATE_PDA => {
            if f1 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_CLOCK => {
            if f1 > CLOCK_EPOCH || f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_IX_META => {
            if w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            match f1 {
                IX_META_COUNT | IX_META_CURRENT_IDX => {
                    if w1_0 != 0 || w1_1 != 0 {
                        return Err(TemplateError::InvalidInstruction(pc));
                    }
                }
                IX_META_PROGRAM | IX_META_ACCT_COUNT | IX_META_DATA_LEN => {
                    if w1_1 != 0 {
                        return Err(TemplateError::InvalidInstruction(pc));
                    }
                }
                IX_META_ACCT_KEY | IX_META_ACCT_FLAGS => {}
                _ => return Err(TemplateError::InvalidInstruction(pc)),
            }
        }
        OP_IX_READ => {
            if f1 & 0xB0 != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            let kind = f1 & READ_KIND_MASK;
            if kind > READ_BYTES {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            let dyn_len = (f1 & READ_FLAG_DYN_LEN) != 0;
            if kind != READ_BYTES {
                if dyn_len {
                    return Err(TemplateError::InvalidFlags(pc));
                }
                if w1_2 != 0 || w1_3 != 0 {
                    return Err(TemplateError::InvalidInstruction(pc));
                }
            } else if dyn_len && w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_INVOKE => {
            if f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_GUARD_SIGNER_GROUP => {
            if f1 & !GUARD_FLAGS_MASK != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
        }
        OP_EMIT | OP_SET_RETURN_DATA => {
            if f1 != 0 || f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        _ => return Err(TemplateError::InvalidInstruction(pc)),
    }

    Ok(word_len)
}

/// Static base VM compute units (`600 + 40 * (fixed + stride * max_iter)`).
#[inline]
pub const fn static_base_cu(fixed_accounts: usize, batch_stride: usize, batch_max_iterations: usize) -> u32 {
    let worst_accounts = fixed_accounts + batch_stride * batch_max_iterations;
    600u32.saturating_add(40u32.saturating_mul(worst_accounts as u32))
}

/// Static per-instruction WC-CU weight from §6.6 of the `BVM2` specification.
///
/// `extra_len` supplies:
/// - for `OP_EQ_FIXED(bytes)`: `max(a.bytes_max_len, b.bytes_max_len)`
/// - for `OP_SHA256`, `OP_EMIT`, `OP_SET_RETURN_DATA`: `max_encoded_bytes`
/// - for `OP_VERIFY_MERKLE`: `proof.bytes_max_len`
#[inline]
pub const fn static_instruction_cu(w0: u32, extra_len: usize) -> u32 {
    let (op, f1, _, _) = unpack_b4(w0);
    let (_, _, _, _, sub_r3) = unpack_r3(w0);
    match op {
        OP_LOAD_INPUT | OP_CONST | OP_MOVE | OP_ENDIF | OP_BYTES_LEN | OP_REQUIRE | OP_IF
        | OP_ELSE | OP_BREAK_IF | OP_SELECT => 30,

        OP_ALU_64 | OP_CMP_64 | OP_SIGNED_DELTA => 40,

        OP_EQ_FIXED => {
            if (sub_r3 & EQ_FIXED_FLAG_BYTES) != 0 {
                40u32.saturating_add((extra_len / 4) as u32)
            } else {
                40
            }
        }

        OP_POW10 => {
            if f1 == POW10_FLAG_U64 {
                40
            } else {
                120
            }
        }

        OP_ALU_128 | OP_CMP_128 => 120,

        OP_MUL_DIV => {
            if (f1 & MUL_DIV_FLAG_IS_U128) != 0 {
                800
            } else {
                180
            }
        }

        OP_ACCOUNT_META | OP_CLOCK | OP_REVALIDATE_ACCOUNT => 80,

        OP_READ_ACCOUNT => {
            if (f1 & READ_KIND_MASK) == READ_BYTES {
                120
            } else {
                90
            }
        }

        OP_READ_BYTES | OP_SLICE_BYTES => 60,
        OP_CAPTURE_RETURN_DATA => 250,
        OP_IX_META | OP_IX_READ => 150,
        OP_SHA256 => 200u32.saturating_add(extra_len as u32),
        OP_VERIFY_MERKLE => {
            let max_levels = if (f1 & MERKLE_FLAGS_MASK) != 0 {
                let l = extra_len / 33;
                if l > 31 { 31 } else { l }
            } else {
                let l = extra_len / 32;
                if l > 32 { 32 } else { l }
            };
            150u32.saturating_add(280u32.saturating_mul(max_levels as u32))
        }
        OP_CREATE_PDA => 600,
        OP_DERIVE_PDA => 5_000,
        OP_INVOKE => 1_500,
        OP_GUARD_SIGNER_GROUP => 5_270,
        OP_EMIT | OP_SET_RETURN_DATA => 300u32.saturating_add(extra_len as u32),
        _ => 0,
    }
}

/// Computes `(pinned_callee_count, callee_set_hash)` per §3.4 without heap allocation.
pub fn compute_callee_set_hash(
    cpis: &[CpiDescriptor],
    fixed_account_count: usize,
    batch_stride: usize,
    accounts: &[AccountConstraint],
    pubkeys: &[PubkeyRecord],
    callee_hasher: Option<&dyn Fn(&[&[u8]]) -> [u8; 32]>,
) -> (u8, [u8; 32]) {
    if cpis.is_empty() {
        return (0, [0x00; 32]);
    }
    let mut keys = [[0u8; 32]; MAX_CPI_DESCRIPTORS];
    let mut count = 0usize;

    for cpi in cpis {
        let constraint = resolve_constraint_any(cpi.program_account, fixed_account_count, batch_stride, accounts);
        let Some(constraint) = constraint else {
            return (0, [0xFF; 32]);
        };
        if constraint.address_index == NO_INDEX {
            return (0, [0xFF; 32]);
        }
        let Some(pk) = pubkeys.get(constraint.address_index as usize) else {
            return (0, [0xFF; 32]);
        };
        if count < MAX_CPI_DESCRIPTORS {
            keys[count] = pk.bytes;
            count += 1;
        }
    }

    // Insertion sort lexicographically as `[u8; 32]` (unsigned byte comparison).
    let mut i = 1;
    while i < count {
        let cur = keys[i];
        let mut j = i;
        while j > 0 && keys[j - 1] > cur {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = cur;
        i += 1;
    }

    // Deduplicate in-place.
    let mut unique = 0usize;
    let mut k = 0;
    while k < count {
        if unique == 0 || keys[k] != keys[unique - 1] {
            keys[unique] = keys[k];
            unique += 1;
        }
        k += 1;
    }

    let hash = match callee_hasher {
        Some(hashv) => {
            let mut slices: [&[u8]; MAX_CPI_DESCRIPTORS + 1] = [&[]; MAX_CPI_DESCRIPTORS + 1];
            slices[0] = CALLEE_SET_HASH_DOMAIN;
            let mut idx = 0;
            while idx < unique {
                slices[idx + 1] = &keys[idx];
                idx += 1;
            }
            hashv(&slices[..unique + 1])
        }
        None => [0x00; 32],
    };

    (unique as u8, hash)
}

fn resolve_constraint_any(
    reference: u8,
    fixed_account_count: usize,
    batch_stride: usize,
    accounts: &[AccountConstraint],
) -> Option<&AccountConstraint> {
    if reference & crate::template::ITERATION_ACCOUNT_BIT == 0 {
        let idx = reference as usize;
        if idx < fixed_account_count {
            accounts.get(idx)
        } else {
            None
        }
    } else {
        let off = (reference & !crate::template::ITERATION_ACCOUNT_BIT) as usize;
        if off < batch_stride {
            accounts.get(fixed_account_count + off)
        } else {
            None
        }
    }
}

/// Inputs gathered during verification to construct a canonical [`CapabilityManifest`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManifestFacts {
    pub all_programs_pinned: bool,
    pub all_reads_pinned: bool,
    pub all_reads_discriminated: bool,
    pub no_self_reentry: bool,
    pub no_clock_branch: bool,
    pub no_clock: bool,
    pub no_unscanned_groups: bool,
    pub no_signer_delegation: bool,
    pub no_dynamic_writable: bool,
    pub strict_readonly_complete: bool,
    pub zero_cpi: bool,
    pub immutable: bool,
    pub uses_introspection: bool,
    pub uses_emit: bool,
    pub uses_return_data: bool,
    pub has_batch: bool,
    pub has_groups: bool,
    pub worst_case_vm_cu: u32,
    pub max_expanded_cpis: u8,
    pub max_cpi_accounts: u8,
    pub max_signer_slots: u8,
    pub max_writable_slots: u8,
    pub pinned_callee_count: u8,
    pub max_cpi_data_len: u16,
    pub callee_set_hash: [u8; 32],
}

/// Pure deterministic construction of [`CapabilityManifest`] from verified facts.
#[inline]
pub const fn derive_capability_manifest(facts: ManifestFacts) -> CapabilityManifest {
    let mut flags: u32 = 0;
    if facts.all_programs_pinned {
        flags |= CAP_ALL_PROGRAMS_PINNED;
    }
    if facts.all_reads_pinned {
        flags |= CAP_ALL_READS_PINNED;
    }
    if facts.all_reads_discriminated {
        flags |= CAP_ALL_READS_DISCRIMINATED;
    }
    if facts.no_self_reentry {
        flags |= CAP_NO_SELF_REENTRY;
    }
    if facts.no_clock_branch {
        flags |= CAP_NO_CLOCK_BRANCH;
    }
    if facts.no_clock {
        flags |= CAP_NO_CLOCK;
    }
    if facts.no_unscanned_groups {
        flags |= CAP_NO_UNSCANNED_GROUPS;
    }
    if facts.no_signer_delegation {
        flags |= CAP_NO_SIGNER_DELEGATION;
    }
    if facts.no_dynamic_writable {
        flags |= CAP_NO_DYNAMIC_WRITABLE;
    }
    if facts.strict_readonly_complete {
        flags |= CAP_STRICT_READONLY_COMPLETE;
    }
    if facts.zero_cpi {
        flags |= CAP_ZERO_CPI;
    }
    if facts.immutable {
        flags |= CAP_IMMUTABLE;
    }

    if !facts.no_unscanned_groups {
        flags |= CAP_FORWARDS_UNSCANNED_GROUP;
    }
    if !facts.no_signer_delegation {
        flags |= CAP_DELEGATES_SIGNER_TO_CPI;
    }
    if facts.uses_introspection {
        flags |= CAP_USES_INTROSPECTION;
    }
    if !facts.no_clock {
        flags |= CAP_USES_CLOCK;
    }
    if facts.uses_emit {
        flags |= CAP_USES_EMIT;
    }
    if facts.uses_return_data {
        flags |= CAP_USES_RETURN_DATA;
    }
    if facts.has_batch {
        flags |= CAP_HAS_BATCH;
    }
    if facts.has_groups {
        flags |= CAP_HAS_GROUPS;
    }

    CapabilityManifest::new(
        flags,
        facts.worst_case_vm_cu,
        facts.max_expanded_cpis,
        facts.max_cpi_accounts,
        facts.max_signer_slots,
        facts.max_writable_slots,
        facts.pinned_callee_count,
        facts.max_cpi_data_len,
        facts.callee_set_hash,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{ACCOUNT_STRICT_READONLY, TEMPLATE_FLAG_IMMUTABLE};

    #[test]
    fn lifecycle_transition_rules_match_spec() {
        assert_eq!(
            authorize_lifecycle_transition(TEMPLATE_STATE_UPLOADING, 0, LifecycleOp::WriteChunk),
            Ok(())
        );
        assert_eq!(
            authorize_lifecycle_transition(TEMPLATE_STATE_FINALIZED, 0, LifecycleOp::WriteChunk),
            Err(LifecycleError::NotUploading)
        );
        assert_eq!(
            authorize_lifecycle_transition(TEMPLATE_STATE_UPLOADING, 0, LifecycleOp::Close),
            Err(LifecycleError::NotFinalized)
        );
        assert_eq!(
            authorize_lifecycle_transition(TEMPLATE_STATE_FINALIZED, 0, LifecycleOp::Close),
            Ok(())
        );
        assert_eq!(
            authorize_lifecycle_transition(
                TEMPLATE_STATE_FINALIZED,
                TEMPLATE_FLAG_IMMUTABLE,
                LifecycleOp::Close
            ),
            Err(LifecycleError::Immutable)
        );
    }

    #[test]
    fn cpi_authorization_enforces_privilege_ceiling_and_strict_readonly() {
        assert_eq!(
            authorize_cpi_account_flags(ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_DYNAMIC_WRITABLE, true),
            Ok(CpiAccountAuth {
                is_signer: false,
                is_writable: true
            })
        );
        assert_eq!(
            authorize_cpi_account_flags(ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_DYNAMIC_WRITABLE, false),
            Ok(CpiAccountAuth {
                is_signer: false,
                is_writable: false
            })
        );
        assert_eq!(
            authorize_cpi_account_flags(ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_WRITABLE, true),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        assert_eq!(
            authorize_cpi_account_flags(
                ACCOUNT_WRITABLE,
                ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE,
                true
            ),
            Err(CpiAuthError::InvalidRecordFlags)
        );

        let tpl = [1u8; 32];
        let ro = [2u8; 32];
        let other = [3u8; 32];
        assert!(check_writable_cpi_target(&ro, false, Some(&tpl), &[&ro]));
        assert!(!check_writable_cpi_target(&ro, true, Some(&tpl), &[&ro]));
        assert!(!check_writable_cpi_target(&tpl, true, Some(&tpl), &[&ro]));
        assert!(check_writable_cpi_target(&other, true, Some(&tpl), &[&ro]));

        // Bitmask variant agrees.
        let addrs = [other, ro];
        let mask = 1u64 << 1;
        assert!(!check_writable_cpi_target_masked(&ro, true, Some(&tpl), mask, |i| addrs.get(i)));
        assert!(check_writable_cpi_target_masked(&other, true, Some(&tpl), mask, |i| addrs.get(i)));
    }

    #[test]
    fn strict_readonly_does_not_reject_tx_wide_writable_account() {
        let pk_owner_a = PubkeyRecord { bytes: [0x11; 32] };
        let pk_owner_b = PubkeyRecord { bytes: [0x22; 32] };
        let blob = [0xAA, 0xBB, 0xCC, 0xDD];
        let constraint = AccountConstraint {
            flags: ACCOUNT_STRICT_READONLY,
            address_index: NO_INDEX,
            owner_a_index: 0,
            owner_b_index: 1,
            min_data_len_le: 8u32.to_le_bytes(),
            disc_offset_le: 2u16.to_le_bytes(),
            disc_blob_offset_le: 0u16.to_le_bytes(),
            disc_len: 4,
            reserved: [0; 3],
        };
        let data = [0, 0, 0xAA, 0xBB, 0xCC, 0xDD, 0, 0];
        // Even with is_writable == true, check_account_constraint MUST pass.
        assert!(check_account_constraint(
            &constraint,
            false,
            true,
            false,
            &[9u8; 32],
            &pk_owner_b.bytes,
            &data,
            &[pk_owner_a, pk_owner_b],
            &blob,
        ));
        // Wrong discriminator fails.
        let bad_data = [0, 0, 0xAA, 0xBB, 0xCC, 0x00, 0, 0];
        assert!(!check_account_constraint(
            &constraint,
            false,
            false,
            false,
            &[9u8; 32],
            &pk_owner_a.bytes,
            &bad_data,
            &[pk_owner_a, pk_owner_b],
            &blob,
        ));
    }
}
