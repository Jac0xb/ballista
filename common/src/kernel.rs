//! Isolated, allocation-free, zero-`unsafe` security reference monitor for `BVM2` + Lighthouse v2.
//!
//! Both `ballista-common`'s verifier and the on-chain `ballista` program delegate lifecycle
//! authorization, `RunChecked` enforcement, CPI privilege & `STRICT_READONLY` checking, account
//! constraint matching, canonical instruction-word decoding (pure `match`, zero global lookup
//! tables), static WC-CU pricing, and `CapabilityManifest` derivation to this module.

#![forbid(unsafe_code)]

use crate::instruction::{FEE_UPDATE_FLAGS_MASK, FEE_UPDATE_FLAG_FREEZE_AUTHORITY};
use crate::template::{
    unpack_b4, unpack_r3, AccountConstraint, CapabilityManifest, CpiDescriptor, FeeConfigAccount,
    PubkeyRecord, TemplateError, ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_EXECUTABLE, ACCOUNT_FLAGS_MASK,
    ACCOUNT_SIGNER, ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABILITY_MASK, ACCOUNT_WRITABLE,
    ALU128_ABS_I128, ALU128_CAST_U64_TO_U128, ALU64_ABS_I64, ALU64_BOOL_AND, ALU64_BOOL_NOT,
    ALU64_BOOL_OR, ALU_FLAG_IMM_RHS, ALU_SUB_MASK, BANK_BYTES,
    BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, CALLEE_SET_HASH_DOMAIN, CAP_ALL_PROGRAMS_PINNED,
    CAP_ALL_READS_DISCRIMINATED, CAP_ALL_READS_PINNED, CAP_DELEGATES_SIGNER_TO_CPI,
    CAP_FORWARDS_UNSCANNED_GROUP, CAP_HAS_BATCH, CAP_HAS_GROUPS, CAP_IMMUTABLE, CAP_NO_CLOCK,
    CAP_NO_CLOCK_BRANCH, CAP_NO_DYNAMIC_WRITABLE, CAP_NO_SELF_REENTRY, CAP_NO_SIGNER_DELEGATION,
    CAP_NO_UNSCANNED_GROUPS, CAP_STRICT_READONLY_COMPLETE, CAP_USES_CLOCK, CAP_USES_DUTCH_BOUNTY,
    CAP_USES_EMIT, CAP_USES_GRANT_STATE, CAP_USES_INTROSPECTION, CAP_USES_RETURN_DATA,
    CAP_USES_VAULT_SIGNING, CAP_VAULT_ELIGIBLE, CAP_VAULT_ELIGIBLE_REQUIREMENTS,
    CAP_VAULT_FEATURE_MASK, CAP_ZERO_CPI, CLOCK_EPOCH, CMP_CC_MASK, CMP_FLAG_BOOL,
    CMP_FLAG_IMM_RHS, CMP_FLAG_SIGNED, CMP_GTE, CMP_NE, CONST_BOOL, CONST_BYTES, CONST_I128,
    CONST_I64, CONST_PUBKEY, CONST_U128, CONST_U64, CPI_ACCOUNT_FLAGS_MASK, DELTA_U128_TO_I128,
    DUTCH_FLAGS_MASK, DUTCH_FLAG_EXPLICIT_READY_SLOT, EQ_FIXED_FLAG_BYTES, GRANT_CREATE_FLAGS_MASK,
    GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED,
    GUARD_FLAGS_MASK, IX_META_ACCT_COUNT, IX_META_ACCT_FLAGS, IX_META_ACCT_KEY, IX_META_COUNT,
    IX_META_CURRENT_IDX, IX_META_DATA_LEN, IX_META_PROGRAM, MAX_CPI_DESCRIPTORS,
    MAX_GRANT_FEE_LAMPORTS, MAX_GRANT_STATE_LEN, MAX_TEMPLATE_FEE_LAMPORTS, MERKLE_FLAGS_MASK,
    META_GRANT_MAX_RUNS, META_GRANT_OWNER, META_LOOP_INDEX, MUL_DIV_FLAGS_MASK,
    MUL_DIV_FLAG_IS_U128, NO_INDEX, OP_ACCOUNT_META, OP_ALU_128, OP_ALU_64, OP_BREAK_IF,
    OP_BYTES_LEN, OP_CAPTURE_RETURN_DATA, OP_CLOCK, OP_CMP_128, OP_CMP_64, OP_CONST, OP_CREATE_PDA,
    OP_DERIVE_PDA, OP_DUTCH_BOUNTY, OP_ELSE, OP_EMIT, OP_ENDIF, OP_EQ_FIXED, OP_FOREACH,
    OP_GUARD_SIGNER_GROUP, OP_IF, OP_INVOKE, OP_INVOKE_VAULT_SIGNED, OP_IX_META, OP_IX_READ,
    OP_LOAD_INPUT, OP_MOVE, OP_MUL_DIV, OP_POW10, OP_READ_ACCOUNT, OP_READ_BOUND_PARAM,
    OP_READ_BYTES, OP_READ_GRANT_STATE, OP_REPEAT, OP_REQUIRE, OP_REVALIDATE_ACCOUNT, OP_SELECT,
    OP_SET_RETURN_DATA, OP_SHA256, OP_SIGNED_DELTA, OP_SLICE_BYTES, OP_VERIFY_MERKLE,
    OP_WRITE_GRANT_STATE, POW10_FLAG_U64, PROGRAM_DATA_HEADER_LEN, READ_BYTES, READ_FLAG_DYN_LEN,
    READ_FLAG_DYN_OFFSET, READ_KIND_MASK, SLICE_FLAGS_MASK, SLICE_FLAG_DYN_LEN,
    SLICE_FLAG_DYN_OFFSET, SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
    TEMPLATE_STATE_FINALIZED, TEMPLATE_STATE_UPLOADING, UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
};

#[inline]
const fn pubkey_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut i = 0;
    while i < 32 {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline]
const fn is_zero_pubkey(k: &[u8; 32]) -> bool {
    let mut i = 0;
    while i < 32 {
        if k[i] != 0 {
            return false;
        }
        i += 1;
    }
    true
}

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
    AccountNotWritable,
    MissingRequiredSignature,
}

/// Static privilege-ceiling check for a `CpiAccountRecord` against its declared
/// `AccountConstraint`, with explicit control over whether `ACCOUNT_VAULT_SIGNER` is permitted
/// (`true` for `OP_INVOKE_VAULT_SIGNED`, `false` for `OP_INVOKE`).
#[inline]
pub const fn authorize_cpi_account_flags_static_ex(
    constraint_flags: u8,
    record_flags: u8,
    allow_vault_signer: bool,
) -> bool {
    if record_flags & !CPI_ACCOUNT_FLAGS_MASK != 0 {
        return false;
    }
    let has_w = (record_flags & ACCOUNT_WRITABLE) != 0;
    let has_dw = (record_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;
    if has_w && has_dw {
        return false;
    }
    let has_s = (record_flags & ACCOUNT_SIGNER) != 0;
    let has_vs = (record_flags & ACCOUNT_VAULT_SIGNER) != 0;
    if has_s && has_vs {
        return false;
    }
    if has_vs && !allow_vault_signer {
        return false;
    }
    if has_s && (constraint_flags & ACCOUNT_SIGNER) == 0 {
        return false;
    }
    if has_vs && (constraint_flags & ACCOUNT_VAULT_SIGNER) == 0 {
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

/// Static privilege-ceiling check for a non-vault `OP_INVOKE` `CpiAccountRecord`.
#[inline]
pub const fn authorize_cpi_account_flags_static(constraint_flags: u8, record_flags: u8) -> bool {
    authorize_cpi_account_flags_static_ex(constraint_flags, record_flags, false)
}

/// Computes effective CPI account meta privileges (`is_signer`, `is_writable`), enforcing record
/// canonicality, `ACCOUNT_SIGNER`/`ACCOUNT_VAULT_SIGNER` mutual exclusion, and the slot's declared
/// privilege ceiling.
#[inline]
pub const fn authorize_cpi_account_flags_ex(
    constraint_flags: u8,
    record_flags: u8,
    account_is_writable: bool,
    allow_vault_signer: bool,
) -> Result<CpiAccountAuth, CpiAuthError> {
    if record_flags & !CPI_ACCOUNT_FLAGS_MASK != 0 {
        return Err(CpiAuthError::InvalidRecordFlags);
    }
    let has_w = (record_flags & ACCOUNT_WRITABLE) != 0;
    let has_dw = (record_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;
    let has_s = (record_flags & ACCOUNT_SIGNER) != 0;
    let has_vs = (record_flags & ACCOUNT_VAULT_SIGNER) != 0;
    if (has_w && has_dw) || (has_s && has_vs) {
        return Err(CpiAuthError::InvalidRecordFlags);
    }
    if (has_s && (constraint_flags & ACCOUNT_SIGNER) == 0)
        || (has_vs && (!allow_vault_signer || (constraint_flags & ACCOUNT_VAULT_SIGNER) == 0))
        || (has_w && (constraint_flags & ACCOUNT_WRITABLE) == 0)
        || (has_dw && (constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) == 0)
    {
        return Err(CpiAuthError::PrivilegeEscalation);
    }
    Ok(CpiAccountAuth {
        is_signer: has_s || has_vs,
        is_writable: has_w || (has_dw && account_is_writable),
    })
}

/// Computes effective CPI account meta privileges for standard `OP_INVOKE` (`allow_vault_signer = false`).
#[inline]
pub const fn authorize_cpi_account_flags(
    constraint_flags: u8,
    record_flags: u8,
    account_is_writable: bool,
) -> Result<CpiAccountAuth, CpiAuthError> {
    authorize_cpi_account_flags_ex(constraint_flags, record_flags, account_is_writable, false)
}

/// Restricts `ACCOUNT_VAULT_SIGNER` CPI authority strictly to the active `vault_pda`.
#[inline]
pub const fn authorize_vault_cpi_signer(
    meta_addr: &[u8; 32],
    record_flags: u8,
    active_vault_addr: Option<&[u8; 32]>,
) -> Result<(), CpiAuthError> {
    if (record_flags & ACCOUNT_VAULT_SIGNER) != 0 {
        let Some(vault) = active_vault_addr else {
            return Err(CpiAuthError::PrivilegeEscalation);
        };
        if !pubkey_eq(meta_addr, vault) {
            return Err(CpiAuthError::PrivilegeEscalation);
        }
    }
    Ok(())
}

/// Checks whether a single CPI account meta violates `template` immutability, `grant_pda`
/// immutability during `RunAsGrant`, or any `ACCOUNT_STRICT_READONLY` slot address.
///
/// Returns `true` if authorized, `false` if a writable CPI meta aliases `template_addr`,
/// `grant_addr`, or any address in `strict_ro_addrs`.
#[inline]
pub fn check_writable_vault_cpi_target(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    grant_addr: Option<&[u8; 32]>,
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
    if let Some(grant) = grant_addr {
        if meta_addr == grant {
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

/// Checks whether a single non-grant CPI account meta violates `template` immutability or any
/// `ACCOUNT_STRICT_READONLY` slot address.
#[inline]
pub fn check_writable_cpi_target(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    strict_ro_addrs: &[&[u8; 32]],
) -> bool {
    check_writable_vault_cpi_target(meta_addr, meta_is_writable, template_addr, None, strict_ro_addrs)
}

/// Bitmask-accelerated variant of [`check_writable_vault_cpi_target`] for the on-chain executor's
/// `strict_ro_mask: u64` (`0..64` runtime accounts).
#[inline]
pub fn check_writable_vault_cpi_target_masked<'a>(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    grant_addr: Option<&[u8; 32]>,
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
    if let Some(grant) = grant_addr {
        if meta_addr == grant {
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

/// Bitmask-accelerated variant of [`check_writable_cpi_target`] (`grant_addr = None`).
#[inline]
pub fn check_writable_cpi_target_masked<'a>(
    meta_addr: &[u8; 32],
    meta_is_writable: bool,
    template_addr: Option<&[u8; 32]>,
    strict_ro_mask: u64,
    addr_at: impl Fn(usize) -> Option<&'a [u8; 32]>,
) -> bool {
    check_writable_vault_cpi_target_masked(
        meta_addr,
        meta_is_writable,
        template_addr,
        None,
        strict_ro_mask,
        addr_at,
    )
}

/// Authorizes a full CPI target list (`(address, is_writable)` pairs) against `template_addr`,
/// `grant_addr`, and `strict_ro_addrs`.
#[inline]
pub fn authorize_vault_cpi(
    cpi_metas: &[(&[u8; 32], bool)],
    template_addr: Option<&[u8; 32]>,
    grant_addr: Option<&[u8; 32]>,
    strict_ro_addrs: &[&[u8; 32]],
) -> Result<(), CpiAuthError> {
    for &(addr, is_writable) in cpi_metas {
        if !check_writable_vault_cpi_target(
            addr,
            is_writable,
            template_addr,
            grant_addr,
            strict_ro_addrs,
        ) {
            return Err(CpiAuthError::StrictReadonlyViolation);
        }
    }
    Ok(())
}

/// Authorizes a full non-grant CPI target list against `template_addr` and `strict_ro_addrs`.
#[inline]
pub fn authorize_cpi(
    cpi_metas: &[(&[u8; 32], bool)],
    template_addr: Option<&[u8; 32]>,
    strict_ro_addrs: &[&[u8; 32]],
) -> Result<(), CpiAuthError> {
    authorize_vault_cpi(cpi_metas, template_addr, None, strict_ro_addrs)
}

/// Static canonicality check for `AccountConstraint.flags`.
#[inline]
pub const fn check_account_constraint_flags(flags: u8, is_row: bool) -> bool {
    if (flags & !ACCOUNT_FLAGS_MASK) != 0 {
        return false;
    }
    if (flags & ACCOUNT_WRITABILITY_MASK).count_ones() > 1 {
        return false;
    }
    if (flags & ACCOUNT_VAULT_SIGNER) != 0 {
        if is_row {
            return false;
        }
        if (flags & (ACCOUNT_SIGNER | ACCOUNT_EXECUTABLE)) != 0 {
            return false;
        }
    }
    true
}

/// Pure predicate checking an account against an `AccountConstraint` v2, including
/// `ACCOUNT_VAULT_SIGNER` matching against `active_vault`.
///
/// Per `BVM2` SVM semantics, `ACCOUNT_STRICT_READONLY` and `ACCOUNT_DYNAMIC_WRITABLE` NEVER
/// reject `is_writable == true` here (Solana unions writability transaction-wide); `STRICT_READONLY`
/// is enforced on CPI writable metas via [`check_writable_vault_cpi_target`].
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn check_account_constraint_ex(
    constraint: &AccountConstraint,
    is_signer: bool,
    is_writable: bool,
    is_executable: bool,
    address: &[u8; 32],
    owner: &[u8; 32],
    data: &[u8],
    pubkeys: &[PubkeyRecord],
    blob: &[u8],
    active_vault: Option<&[u8; 32]>,
) -> bool {
    if (constraint.flags & ACCOUNT_VAULT_SIGNER) != 0 {
        let Some(vault) = active_vault else {
            return false;
        };
        if address != vault {
            return false;
        }
    }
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

/// Non-vault convenience wrapper for [`check_account_constraint_ex`] (`active_vault = None`).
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
    check_account_constraint_ex(
        constraint,
        is_signer,
        is_writable,
        is_executable,
        address,
        owner,
        data,
        pubkeys,
        blob,
        None,
    )
}

/// Returns `true` iff `cap_flags` has BOTH `CAP_VAULT_ELIGIBLE` AND all 6 mandatory requirements
/// (`CAP_IMMUTABLE | CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY |
/// CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS`).
#[inline]
pub const fn is_vault_eligible(cap_flags: u32) -> bool {
    const REQUIRED: u32 = CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS;
    (cap_flags & REQUIRED) == REQUIRED
}

/// Enforces the Strict Vault Gate: if any Phase 2 vault/grant/Dutch-bounty feature bit in
/// `CAP_VAULT_FEATURE_MASK` is set, all 6 safety bits of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` MUST
/// be present, otherwise returns `Err(missing_mask_u16)`.
#[inline]
pub const fn check_strict_vault_gate(cap_flags: u32) -> Result<(), u16> {
    if (cap_flags & CAP_VAULT_FEATURE_MASK) == 0 {
        return Ok(());
    }
    let missing = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags;
    if missing == 0 {
        Ok(())
    } else {
        Err(missing as u16)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantCreateError {
    TemplateNotFinalized,
    TemplateNotVaultEligible,
    InvalidFlags,
    InvalidStateLen,
    InvalidExpiryTs,
    InvalidAutoClose,
    InvalidDelegateConfig,
}

/// Pure authorization check for `CreateGrant` (`IX_CREATE_GRANT = 9`).
#[allow(clippy::too_many_arguments)]
#[inline]
pub const fn authorize_create_grant(
    template_state: u8,
    template_cap_flags: u32,
    grant_flags: u8,
    state_len: u8,
    max_runs: u32,
    expiry_ts: i64,
    delegate: &[u8; 32],
) -> Result<(), GrantCreateError> {
    if template_state != TEMPLATE_STATE_FINALIZED {
        return Err(GrantCreateError::TemplateNotFinalized);
    }
    if !is_vault_eligible(template_cap_flags) {
        return Err(GrantCreateError::TemplateNotVaultEligible);
    }
    if (grant_flags & !GRANT_CREATE_FLAGS_MASK) != 0 {
        return Err(GrantCreateError::InvalidFlags);
    }
    if (state_len as usize) > MAX_GRANT_STATE_LEN {
        return Err(GrantCreateError::InvalidStateLen);
    }
    if expiry_ts < 0 {
        return Err(GrantCreateError::InvalidExpiryTs);
    }
    if (grant_flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0 && max_runs == 0 {
        return Err(GrantCreateError::InvalidAutoClose);
    }
    let is_public = (grant_flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0;
    if is_public != is_zero_pubkey(delegate) {
        return Err(GrantCreateError::InvalidDelegateConfig);
    }
    Ok(())
}

/// Inputs to [`authorize_grant_run`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantRunAuthParams<'a> {
    pub template_addr: &'a [u8; 32],
    pub grant_policy_template: &'a [u8; 32],
    pub template_payload_hash: &'a [u8; 32],
    pub grant_template_payload_hash: &'a [u8; 32],
    pub template_cap_flags: u32,
    pub grant_flags: u8,
    pub grant_owner: &'a [u8; 32],
    pub grant_addr: &'a [u8; 32],
    pub grant_delegate: &'a [u8; 32],
    pub caller_addr: &'a [u8; 32],
    pub caller_is_signer: bool,
    pub expiry_ts: i64,
    pub current_unix_ts: i64,
    pub ready_slot: u64,
    pub current_slot: u64,
    pub max_runs: u32,
    pub runs_used: u32,
    pub expected_bound_params_hash: &'a [u8; 32],
    pub actual_bound_params_hash: &'a [u8; 32],
    pub rent_recipient_addr: Option<&'a [u8; 32]>,
    pub rent_recipient_is_writable: bool,
}

/// State transition computed by [`authorize_grant_run`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantRunDecision {
    pub new_runs_used: u32,
    pub will_auto_close: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantRunError {
    GrantTemplateMismatch,
    HashMismatch,
    TemplateNotVaultEligible,
    GrantRevoked,
    MissingRequiredSignature,
    InvalidGrantDelegate,
    GrantExpired,
    GrantNotReady,
    GrantExhausted,
    BoundParamsHashMismatch,
    AccountNotWritable,
    InvalidRentRecipient,
}

/// Pure authorization and run-counter transition for `RunAsGrant` (`IX_RUN_AS_GRANT = 12`).
#[inline]
pub const fn authorize_grant_run(
    params: &GrantRunAuthParams<'_>,
) -> Result<GrantRunDecision, GrantRunError> {
    if !pubkey_eq(params.template_addr, params.grant_policy_template) {
        return Err(GrantRunError::GrantTemplateMismatch);
    }
    if !pubkey_eq(params.template_payload_hash, params.grant_template_payload_hash) {
        return Err(GrantRunError::HashMismatch);
    }
    if !is_vault_eligible(params.template_cap_flags) {
        return Err(GrantRunError::TemplateNotVaultEligible);
    }
    if (params.grant_flags & GRANT_FLAG_REVOKED) != 0 {
        return Err(GrantRunError::GrantRevoked);
    }
    if (params.grant_flags & GRANT_FLAG_PUBLIC_DELEGATE) == 0 {
        if !params.caller_is_signer {
            return Err(GrantRunError::MissingRequiredSignature);
        }
        if !pubkey_eq(params.caller_addr, params.grant_delegate) {
            return Err(GrantRunError::InvalidGrantDelegate);
        }
    }
    if params.expiry_ts != 0 && (params.expiry_ts < 0 || params.current_unix_ts > params.expiry_ts) {
        return Err(GrantRunError::GrantExpired);
    }
    if params.ready_slot > 0 && params.current_slot < params.ready_slot {
        return Err(GrantRunError::GrantNotReady);
    }
    if params.max_runs > 0 && params.runs_used >= params.max_runs {
        return Err(GrantRunError::GrantExhausted);
    }
    let Some(new_runs_used) = params.runs_used.checked_add(1) else {
        return Err(GrantRunError::GrantExhausted);
    };
    if !pubkey_eq(
        params.actual_bound_params_hash,
        params.expected_bound_params_hash,
    ) {
        return Err(GrantRunError::BoundParamsHashMismatch);
    }
    let auto_close = (params.grant_flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0;
    if auto_close {
        let Some(rr) = params.rent_recipient_addr else {
            return Err(GrantRunError::InvalidRentRecipient);
        };
        if !params.rent_recipient_is_writable {
            return Err(GrantRunError::AccountNotWritable);
        }
        if !pubkey_eq(rr, params.grant_owner) || pubkey_eq(rr, params.grant_addr) {
            return Err(GrantRunError::InvalidRentRecipient);
        }
    }
    let will_auto_close = auto_close && params.max_runs > 0 && new_runs_used == params.max_runs;
    Ok(GrantRunDecision {
        new_runs_used,
        will_auto_close,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantAuthError {
    MissingRequiredSignature,
    InvalidGrantOwner,
}

/// Pure authorization check for `RevokeGrant` (`IX_REVOKE_GRANT = 10`).
#[inline]
pub const fn authorize_grant_revoke(
    signer_is_signer: bool,
    signer_addr: &[u8; 32],
    grant_owner: &[u8; 32],
) -> Result<(), GrantAuthError> {
    if !signer_is_signer {
        return Err(GrantAuthError::MissingRequiredSignature);
    }
    if !pubkey_eq(signer_addr, grant_owner) {
        return Err(GrantAuthError::InvalidGrantOwner);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantCloseError {
    MissingRequiredSignature,
    AccountNotWritable,
    InvalidRentRecipient,
    InvalidGrantOwner,
    GrantNotExpired,
}

/// Pure authorization check for `CloseGrant` (`IX_CLOSE_GRANT = 11`).
///
/// - Rejects `rent_recipient == grant_addr` (prevents self-alias lamport burn).
/// - Owner (`authority == grant_owner`) may close at any time to any writable non-grant recipient.
/// - Non-owner (permissionless expiry sweep) requires `expiry_ts > 0`, `current_unix_ts > expiry_ts`,
///   and `rent_recipient == grant_owner` (prevents rent theft).
#[allow(clippy::too_many_arguments)]
#[inline]
pub const fn authorize_grant_close(
    authority_is_signer: bool,
    authority_addr: &[u8; 32],
    grant_owner: &[u8; 32],
    grant_addr: &[u8; 32],
    rent_recipient_addr: &[u8; 32],
    rent_recipient_is_writable: bool,
    expiry_ts: i64,
    current_unix_ts: i64,
) -> Result<(), GrantCloseError> {
    if !authority_is_signer {
        return Err(GrantCloseError::MissingRequiredSignature);
    }
    if !rent_recipient_is_writable {
        return Err(GrantCloseError::AccountNotWritable);
    }
    if pubkey_eq(rent_recipient_addr, grant_addr) {
        return Err(GrantCloseError::InvalidRentRecipient);
    }
    if pubkey_eq(authority_addr, grant_owner) {
        return Ok(());
    }
    if expiry_ts <= 0 {
        return Err(GrantCloseError::InvalidGrantOwner);
    }
    if current_unix_ts <= expiry_ts {
        return Err(GrantCloseError::GrantNotExpired);
    }
    if !pubkey_eq(rent_recipient_addr, grant_owner) {
        return Err(GrantCloseError::InvalidRentRecipient);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VaultInvokeError {
    MissingRequiredSignature,
    SelfReentryForbidden,
    IncorrectProgramId,
    InvalidVaultAccount,
}

/// Pure authorization check for `VaultOwnerInvoke` (`IX_VAULT_OWNER_INVOKE = 13`).
#[inline]
pub const fn authorize_vault_owner_invoke(
    owner_is_signer: bool,
    target_program: &[u8; 32],
    self_program_id: &[u8; 32],
    target_is_executable: bool,
    vault_owned_by_self: bool,
) -> Result<(), VaultInvokeError> {
    if !owner_is_signer {
        return Err(VaultInvokeError::MissingRequiredSignature);
    }
    if pubkey_eq(target_program, self_program_id) {
        return Err(VaultInvokeError::SelfReentryForbidden);
    }
    if !target_is_executable {
        return Err(VaultInvokeError::IncorrectProgramId);
    }
    if vault_owned_by_self {
        return Err(VaultInvokeError::InvalidVaultAccount);
    }
    Ok(())
}

/// Computes effective CPI account meta privileges for one account in `VaultOwnerInvoke`.
///
/// `explicit_masks`: `None` for passthrough (`flags == 0`), or `Some((req_writable, req_signer))`
/// for explicit masks (`flags & VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS != 0`).
#[inline]
pub const fn authorize_owner_invoke_account(
    acct_addr: &[u8; 32],
    acct_is_signer: bool,
    acct_is_writable: bool,
    vault_addr: &[u8; 32],
    explicit_masks: Option<(bool, bool)>,
) -> Result<CpiAccountAuth, CpiAuthError> {
    let can_sign = acct_is_signer || pubkey_eq(acct_addr, vault_addr);
    match explicit_masks {
        None => Ok(CpiAccountAuth {
            is_signer: can_sign,
            is_writable: acct_is_writable,
        }),
        Some((req_writable, req_signer)) => {
            if req_writable && !acct_is_writable {
                return Err(CpiAuthError::AccountNotWritable);
            }
            if req_signer && !can_sign {
                return Err(CpiAuthError::MissingRequiredSignature);
            }
            Ok(CpiAccountAuth {
                is_signer: req_signer,
                is_writable: req_writable,
            })
        }
    }
}

/// Charged creation fee category (`CreateTemplate` / `FinalizeTemplate` vs `CreateGrant`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeeKind {
    Template,
    Grant,
}

/// Fail-closed state of the singleton `FeeConfig` PDA resolved by [`resolve_fee_config_state`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeeConfigAccountState {
    Uninitialized,
    Initialized {
        treasury: [u8; 32],
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    },
}

/// Metadata for the trailing `treasury` account passed to a charged creation instruction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TreasuryAccountInfo<'a> {
    pub addr: &'a [u8; 32],
    pub owner: &'a [u8; 32],
    pub is_writable: bool,
}

/// Fee payment decision computed by [`authorize_creation_fee`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeePaymentDecision {
    pub lamports: u64,
    pub should_transfer: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeeConfigError {
    MissingRequiredSignature,
    AccountNotWritable,
    InvalidFlags,
    InvalidFreezeConfig,
    InvalidFeeConfig,
    FeeConfigAlreadyInitialized,
    InvalidFeeAuthority,
    FeeConfigFrozen,
    FeeExceedsCap,
    InvalidFeeTreasury,
}

/// Validates `InitFeeConfig` / `UpdateFeeConfig` parameters: flags, freeze-authority biconditional,
/// non-bricking authority address, hard-coded fee caps, and treasury address validity.
#[inline]
pub const fn validate_fee_config_params(
    flags: u8,
    authority: &[u8; 32],
    treasury: &[u8; 32],
    fee_config_addr: &[u8; 32],
    self_program_id: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> Result<(), FeeConfigError> {
    if (flags & !FEE_UPDATE_FLAGS_MASK) != 0 {
        return Err(FeeConfigError::InvalidFlags);
    }
    let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
    let zero_authority = is_zero_pubkey(authority);
    if freeze != zero_authority {
        return Err(FeeConfigError::InvalidFreezeConfig);
    }
    if !zero_authority
        && (pubkey_eq(authority, fee_config_addr) || pubkey_eq(authority, self_program_id))
    {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    if template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS
        || grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS
    {
        return Err(FeeConfigError::FeeExceedsCap);
    }
    if is_zero_pubkey(treasury)
        || pubkey_eq(treasury, fee_config_addr)
        || pubkey_eq(treasury, self_program_id)
    {
        return Err(FeeConfigError::InvalidFeeTreasury);
    }
    Ok(())
}

/// Verifies that `upgrade_authority` signed and matches the active `Some(authority)` recorded in
/// the BPF Loader Upgradeable v3 `ProgramData` account for this program.
#[inline]
pub const fn authorize_program_upgrade_authority(
    upgrade_authority_is_signer: bool,
    upgrade_authority_addr: &[u8; 32],
    program_data_addr: &[u8; 32],
    expected_program_data_addr: &[u8; 32],
    program_data_owner: &[u8; 32],
    program_data_bytes: &[u8],
) -> Result<(), FeeConfigError> {
    if !upgrade_authority_is_signer {
        return Err(FeeConfigError::MissingRequiredSignature);
    }
    if !pubkey_eq(program_data_addr, expected_program_data_addr) {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    if !pubkey_eq(program_data_owner, &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS) {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    if program_data_bytes.len() < PROGRAM_DATA_HEADER_LEN {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    let expected_disc = UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes();
    if program_data_bytes[0] != expected_disc[0]
        || program_data_bytes[1] != expected_disc[1]
        || program_data_bytes[2] != expected_disc[2]
        || program_data_bytes[3] != expected_disc[3]
    {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    if program_data_bytes[12] != 1 {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    let mut i = 0;
    while i < 32 {
        if program_data_bytes[13 + i] != upgrade_authority_addr[i] {
            return Err(FeeConfigError::InvalidFeeAuthority);
        }
        i += 1;
    }
    Ok(())
}

/// Inputs to [`authorize_init_fee_config`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InitFeeConfigAuthParams<'a> {
    pub upgrade_authority_is_signer: bool,
    pub upgrade_authority_addr: &'a [u8; 32],
    pub payer_is_signer: bool,
    pub payer_is_writable: bool,
    pub payer_addr: &'a [u8; 32],
    pub program_data_addr: &'a [u8; 32],
    pub expected_program_data_addr: &'a [u8; 32],
    pub program_data_owner: &'a [u8; 32],
    pub program_data_bytes: &'a [u8],
    pub fee_config_addr: &'a [u8; 32],
    pub expected_fee_config_addr: &'a [u8; 32],
    pub fee_config_is_writable: bool,
    pub fee_config_owner: &'a [u8; 32],
    pub fee_config_data_len: usize,
    pub self_program_id: &'a [u8; 32],
    pub flags: u8,
    pub new_authority: &'a [u8; 32],
    pub new_treasury: &'a [u8; 32],
    pub template_fee_lamports: u64,
    pub grant_fee_lamports: u64,
}

/// Pure authorization check for `InitFeeConfig` (`IX_INIT_FEE_CONFIG = 14`).
#[inline]
pub const fn authorize_init_fee_config(
    params: &InitFeeConfigAuthParams<'_>,
) -> Result<(), FeeConfigError> {
    if !params.upgrade_authority_is_signer || !params.payer_is_signer {
        return Err(FeeConfigError::MissingRequiredSignature);
    }
    if !params.payer_is_writable || !params.fee_config_is_writable {
        return Err(FeeConfigError::AccountNotWritable);
    }
    if let Err(err) = authorize_program_upgrade_authority(
        params.upgrade_authority_is_signer,
        params.upgrade_authority_addr,
        params.program_data_addr,
        params.expected_program_data_addr,
        params.program_data_owner,
        params.program_data_bytes,
    ) {
        return Err(err);
    }
    if !pubkey_eq(params.fee_config_addr, params.expected_fee_config_addr) {
        return Err(FeeConfigError::InvalidFeeConfig);
    }
    if pubkey_eq(params.fee_config_owner, params.self_program_id) {
        return Err(FeeConfigError::FeeConfigAlreadyInitialized);
    }
    if !pubkey_eq(params.fee_config_owner, &SYSTEM_PROGRAM_ADDRESS)
        || params.fee_config_data_len != 0
        || pubkey_eq(params.fee_config_addr, params.payer_addr)
    {
        return Err(FeeConfigError::InvalidFeeConfig);
    }
    validate_fee_config_params(
        params.flags,
        params.new_authority,
        params.new_treasury,
        params.fee_config_addr,
        params.self_program_id,
        params.template_fee_lamports,
        params.grant_fee_lamports,
    )
}

/// Pure authorization check for `UpdateFeeConfig` (`IX_UPDATE_FEE_CONFIG = 15`).
#[allow(clippy::too_many_arguments)]
#[inline]
pub const fn authorize_update_fee_config(
    signer_is_signer: bool,
    signer_addr: &[u8; 32],
    fee_config_is_writable: bool,
    current_authority: &[u8; 32],
    fee_config_addr: &[u8; 32],
    self_program_id: &[u8; 32],
    flags: u8,
    new_authority: &[u8; 32],
    new_treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> Result<(), FeeConfigError> {
    if !signer_is_signer {
        return Err(FeeConfigError::MissingRequiredSignature);
    }
    if !fee_config_is_writable {
        return Err(FeeConfigError::AccountNotWritable);
    }
    if is_zero_pubkey(current_authority) {
        return Err(FeeConfigError::FeeConfigFrozen);
    }
    if !pubkey_eq(signer_addr, current_authority) {
        return Err(FeeConfigError::InvalidFeeAuthority);
    }
    validate_fee_config_params(
        flags,
        new_authority,
        new_treasury,
        fee_config_addr,
        self_program_id,
        template_fee_lamports,
        grant_fee_lamports,
    )
}

/// Fail-closed state resolver for the singleton `FeeConfig` PDA passed to charged creation
/// instructions (`CreateTemplate`, `FinalizeTemplate`, `CreateGrant`).
#[inline]
pub fn resolve_fee_config_state(
    fee_config_addr: &[u8; 32],
    expected_fee_config_addr: &[u8; 32],
    expected_bump: u8,
    fee_config_owner: &[u8; 32],
    self_program_id: &[u8; 32],
    fee_config_data: &[u8],
) -> Result<FeeConfigAccountState, FeeConfigError> {
    if !pubkey_eq(fee_config_addr, expected_fee_config_addr) {
        return Err(FeeConfigError::InvalidFeeConfig);
    }
    if pubkey_eq(fee_config_owner, &SYSTEM_PROGRAM_ADDRESS) {
        if fee_config_data.is_empty() {
            return Ok(FeeConfigAccountState::Uninitialized);
        }
        return Err(FeeConfigError::InvalidFeeConfig);
    }
    if pubkey_eq(fee_config_owner, self_program_id) {
        let Ok(account) = FeeConfigAccount::parse(fee_config_data) else {
            return Err(FeeConfigError::InvalidFeeConfig);
        };
        let header = account.header();
        if header.bump() != expected_bump {
            return Err(FeeConfigError::InvalidFeeConfig);
        }
        let treasury = header.treasury();
        if pubkey_eq(treasury, fee_config_addr) || pubkey_eq(treasury, self_program_id) {
            return Err(FeeConfigError::InvalidFeeConfig);
        }
        return Ok(FeeConfigAccountState::Initialized {
            treasury: *treasury,
            template_fee_lamports: header.template_fee_lamports(),
            grant_fee_lamports: header.grant_fee_lamports(),
        });
    }
    Err(FeeConfigError::InvalidFeeConfig)
}

/// Computes and authorizes the protocol creation fee transfer for `CreateTemplate`,
/// `FinalizeTemplate`, or `CreateGrant`.
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn authorize_creation_fee(
    state: FeeConfigAccountState,
    kind: FeeKind,
    payer_addr: &[u8; 32],
    payer_is_writable: bool,
    fee_config_addr: &[u8; 32],
    self_program_id: &[u8; 32],
    forbidden_aliases: &[&[u8; 32]],
    treasury: Option<TreasuryAccountInfo<'_>>,
) -> Result<FeePaymentDecision, FeeConfigError> {
    let (expected_treasury, lamports, max_cap) = match state {
        FeeConfigAccountState::Uninitialized => {
            return Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            });
        }
        FeeConfigAccountState::Initialized {
            treasury,
            template_fee_lamports,
            grant_fee_lamports,
        } => match kind {
            FeeKind::Template => (treasury, template_fee_lamports, MAX_TEMPLATE_FEE_LAMPORTS),
            FeeKind::Grant => (treasury, grant_fee_lamports, MAX_GRANT_FEE_LAMPORTS),
        },
    };
    if lamports > max_cap {
        return Err(FeeConfigError::FeeExceedsCap);
    }
    if lamports == 0 {
        return Ok(FeePaymentDecision {
            lamports: 0,
            should_transfer: false,
        });
    }
    let Some(tr) = treasury else {
        return Err(FeeConfigError::InvalidFeeTreasury);
    };
    if !pubkey_eq(tr.addr, &expected_treasury) {
        return Err(FeeConfigError::InvalidFeeTreasury);
    }
    if !tr.is_writable {
        return Err(FeeConfigError::AccountNotWritable);
    }
    if is_zero_pubkey(tr.addr)
        || pubkey_eq(tr.addr, fee_config_addr)
        || pubkey_eq(tr.addr, self_program_id)
    {
        return Err(FeeConfigError::InvalidFeeTreasury);
    }
    if pubkey_eq(tr.owner, self_program_id) {
        return Err(FeeConfigError::InvalidFeeTreasury);
    }
    for &forbidden in forbidden_aliases {
        if pubkey_eq(tr.addr, forbidden) {
            return Err(FeeConfigError::InvalidFeeTreasury);
        }
    }
    let should_transfer = !pubkey_eq(tr.addr, payer_addr);
    if should_transfer && !payer_is_writable {
        return Err(FeeConfigError::AccountNotWritable);
    }
    Ok(FeePaymentDecision {
        lamports,
        should_transfer,
    })
}

/// Exact `a × b` as `(high, low)` using only native 32×32→64 wrapping multiplies.
/// Never lowers to compiler-rt's `__multi3`.
#[inline(always)]
pub const fn mul64(a: u64, b: u64) -> (u64, u64) {
    const MASK: u64 = u32::MAX as u64;
    let (a1, a0) = (a >> 32, a & MASK);
    let (b1, b0) = (b >> 32, b & MASK);
    let p00 = a0.wrapping_mul(b0);
    let p01 = a0.wrapping_mul(b1);
    let p10 = a1.wrapping_mul(b0);
    let p11 = a1.wrapping_mul(b1);
    let middle = (p00 >> 32)
        .wrapping_add(p01 & MASK)
        .wrapping_add(p10 & MASK);
    let low = (p00 & MASK) | (middle << 32);
    let high = p11
        .wrapping_add(p01 >> 32)
        .wrapping_add(p10 >> 32)
        .wrapping_add(middle >> 32);
    (high, low)
}

/// `(high × 2^64 + low) ÷ divisor` and remainder, given `high < divisor` (Hacker's Delight `divlu`).
/// Native 64-bit operations only — never lowers to compiler-rt's `__udivti3`.
#[inline(always)]
const fn divlu(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    const HALF: u64 = 1 << 32;
    const MASK: u64 = HALF - 1;
    let shift = divisor.leading_zeros();
    let divisor = divisor << shift;
    let (d1, d0) = (divisor >> 32, divisor & MASK);
    let n32 = if shift == 0 {
        high
    } else {
        (high << shift) | (low >> (64 - shift))
    };
    let n10 = low << shift;
    let (n1, n0) = (n10 >> 32, n10 & MASK);

    let mut q1 = n32 / d1;
    let mut rhat = n32.wrapping_sub(q1.wrapping_mul(d1));
    while q1 >= HALF || q1.wrapping_mul(d0) > (rhat << 32) | n1 {
        q1 -= 1;
        rhat += d1;
        if rhat >= HALF {
            break;
        }
    }
    let n21 = (n32 << 32)
        .wrapping_add(n1)
        .wrapping_sub(q1.wrapping_mul(divisor));
    let mut q0 = n21 / d1;
    rhat = n21.wrapping_sub(q0.wrapping_mul(d1));
    while q0 >= HALF || q0.wrapping_mul(d0) > (rhat << 32) | n0 {
        q0 -= 1;
        rhat += d1;
        if rhat >= HALF {
            break;
        }
    }
    let remainder = (n21 << 32)
        .wrapping_add(n0)
        .wrapping_sub(q0.wrapping_mul(divisor))
        >> shift;
    ((q1 << 32) | q0, remainder)
}

/// Deterministic overflow-free linear Dutch-auction bounty (`OP_DUTCH_BOUNTY`):
/// - `min_bounty > max_bounty` → `None` (`InvalidDutchBounty`)
/// - `duration_slots == 0` → `Some(max_bounty)`
/// - `current_slot <= ready_slot` → `Some(min_bounty)`
/// - `current_slot - ready_slot >= duration_slots` → `Some(max_bounty)`
/// - else `Some(min_bounty + floor((max_bounty - min_bounty) * (current_slot - ready_slot) / duration_slots))`
///
/// Uses pure native 64-bit `mul64` + `divlu` (zero `__multi3` / `__udivti3` calls on SBF).
#[inline]
pub const fn compute_dutch_bounty(
    min_bounty: u64,
    max_bounty: u64,
    ready_slot: u64,
    duration_slots: u64,
    current_slot: u64,
) -> Option<u64> {
    if min_bounty > max_bounty {
        return None;
    }
    if duration_slots == 0 {
        return Some(max_bounty);
    }
    if current_slot <= ready_slot {
        return Some(min_bounty);
    }
    let elapsed = current_slot - ready_slot;
    if elapsed >= duration_slots {
        return Some(max_bounty);
    }
    let span = max_bounty - min_bounty;
    let (high, low) = mul64(span, elapsed);
    let delta = if high == 0 {
        low / duration_slots
    } else {
        // Because `elapsed < duration_slots` and `span < 2^64`, `high < duration_slots` always.
        divlu(high, low, duration_slots).0
    };
    Some(min_bounty + delta)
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
        | OP_INVOKE
        | OP_INVOKE_VAULT_SIGNED => Some(1),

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
        | OP_SET_RETURN_DATA
        | OP_READ_BOUND_PARAM
        | OP_READ_GRANT_STATE
        | OP_WRITE_GRANT_STATE
        | OP_DUTCH_BOUNTY => Some(2),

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
            if f1 > META_GRANT_MAX_RUNS {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if (f1 == META_LOOP_INDEX || f1 >= META_GRANT_OWNER) && f3 != 0 {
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
        OP_INVOKE | OP_INVOKE_VAULT_SIGNED => {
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
        OP_READ_BOUND_PARAM => {
            if f1 & 0x30 != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            if f3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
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
        OP_READ_GRANT_STATE | OP_WRITE_GRANT_STATE => {
            if f1 >= READ_BYTES {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if f3 != 0 || w1_2 != 0 || w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
        }
        OP_DUTCH_BOUNTY => {
            if f1 & !DUTCH_FLAGS_MASK != 0 {
                return Err(TemplateError::InvalidFlags(pc));
            }
            if w1_3 != 0 {
                return Err(TemplateError::InvalidInstruction(pc));
            }
            if (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) == 0 && w1_2 != 0 {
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

/// Static per-instruction WC-CU weight from §6.6 of `BVM2` and Phase 2 §4.4.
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

        OP_READ_BYTES | OP_SLICE_BYTES | OP_READ_BOUND_PARAM | OP_READ_GRANT_STATE => 60,
        OP_WRITE_GRANT_STATE => 70,
        OP_CAPTURE_RETURN_DATA => 250,
        OP_DUTCH_BOUNTY => 260,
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
        OP_INVOKE_VAULT_SIGNED => 1_800,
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
    pub uses_vault_signing: bool,
    pub uses_grant_state: bool,
    pub uses_dutch_bounty: bool,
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
    if (flags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) == CAP_VAULT_ELIGIBLE_REQUIREMENTS {
        flags |= CAP_VAULT_ELIGIBLE;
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
    if facts.uses_vault_signing {
        flags |= CAP_USES_VAULT_SIGNING;
    }
    if facts.uses_grant_state {
        flags |= CAP_USES_GRANT_STATE;
    }
    if facts.uses_dutch_bounty {
        flags |= CAP_USES_DUTCH_BOUNTY;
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

    #[test]
    fn vault_cpi_authorization_and_account_flags_enforce_phase2_invariants() {
        // ACCOUNT_VAULT_SIGNER static flag rules.
        assert!(check_account_constraint_flags(ACCOUNT_VAULT_SIGNER, false));
        assert!(check_account_constraint_flags(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            false
        ));
        assert!(check_account_constraint_flags(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_STRICT_READONLY,
            false
        ));
        assert!(!check_account_constraint_flags(ACCOUNT_VAULT_SIGNER, true)); // row forbidden
        assert!(!check_account_constraint_flags(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_SIGNER,
            false
        ));
        assert!(!check_account_constraint_flags(
            ACCOUNT_VAULT_SIGNER | ACCOUNT_EXECUTABLE,
            false
        ));

        // CPI account flags with allow_vault_signer = false vs true.
        assert!(!authorize_cpi_account_flags_static(
            ACCOUNT_VAULT_SIGNER,
            ACCOUNT_VAULT_SIGNER
        ));
        assert!(authorize_cpi_account_flags_static_ex(
            ACCOUNT_VAULT_SIGNER,
            ACCOUNT_VAULT_SIGNER,
            true
        ));
        assert_eq!(
            authorize_cpi_account_flags_ex(
                ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
                ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
                true,
                true
            ),
            Ok(CpiAccountAuth {
                is_signer: true,
                is_writable: true
            })
        );
        assert_eq!(
            authorize_cpi_account_flags_ex(
                ACCOUNT_VAULT_SIGNER,
                ACCOUNT_VAULT_SIGNER,
                false,
                false
            ),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        assert_eq!(
            authorize_cpi_account_flags_ex(
                ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER,
                ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER,
                false,
                true
            ),
            Err(CpiAuthError::InvalidRecordFlags)
        );

        // Vault signer authority restricted strictly to active vault PDA.
        let vault = [0xAA; 32];
        let other = [0xBB; 32];
        assert_eq!(
            authorize_vault_cpi_signer(&vault, ACCOUNT_VAULT_SIGNER, Some(&vault)),
            Ok(())
        );
        assert_eq!(
            authorize_vault_cpi_signer(&other, ACCOUNT_VAULT_SIGNER, Some(&vault)),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        assert_eq!(
            authorize_vault_cpi_signer(&vault, ACCOUNT_VAULT_SIGNER, None),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        assert_eq!(authorize_vault_cpi_signer(&other, ACCOUNT_WRITABLE, None), Ok(()));

        // Writable CPI aliasing blocked for template_pda, grant_pda, and strict_ro slots.
        let tpl = [1u8; 32];
        let grant = [2u8; 32];
        let ro = [3u8; 32];
        let writable_ok = [4u8; 32];
        assert_eq!(
            authorize_vault_cpi(
                &[(&tpl, false), (&grant, false), (&ro, false), (&writable_ok, true)],
                Some(&tpl),
                Some(&grant),
                &[&ro]
            ),
            Ok(())
        );
        assert_eq!(
            authorize_vault_cpi(&[(&grant, true)], Some(&tpl), Some(&grant), &[&ro]),
            Err(CpiAuthError::StrictReadonlyViolation)
        );
        assert_eq!(
            authorize_vault_cpi(&[(&tpl, true)], Some(&tpl), Some(&grant), &[&ro]),
            Err(CpiAuthError::StrictReadonlyViolation)
        );
        assert_eq!(
            authorize_vault_cpi(&[(&ro, true)], Some(&tpl), Some(&grant), &[&ro]),
            Err(CpiAuthError::StrictReadonlyViolation)
        );

        // Masked variant agrees identically.
        let addrs = [writable_ok, ro];
        let mask = 1u64 << 1;
        assert!(!check_writable_vault_cpi_target_masked(
            &grant,
            true,
            Some(&tpl),
            Some(&grant),
            mask,
            |i| addrs.get(i)
        ));
        assert!(check_writable_vault_cpi_target_masked(
            &grant,
            false,
            Some(&tpl),
            Some(&grant),
            mask,
            |i| addrs.get(i)
        ));
        assert!(check_writable_vault_cpi_target_masked(
            &writable_ok,
            true,
            Some(&tpl),
            Some(&grant),
            mask,
            |i| addrs.get(i)
        ));

        // check_account_constraint_ex checks active_vault when ACCOUNT_VAULT_SIGNER set.
        let vc = AccountConstraint {
            flags: ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
            address_index: NO_INDEX,
            owner_a_index: NO_INDEX,
            owner_b_index: NO_INDEX,
            min_data_len_le: [0; 4],
            disc_offset_le: [0; 2],
            disc_blob_offset_le: [0; 2],
            disc_len: 0,
            reserved: [0; 3],
        };
        assert!(check_account_constraint_ex(
            &vc,
            false, // vault PDA is not an outer tx signer
            true,
            false,
            &vault,
            &[0u8; 32],
            &[],
            &[],
            &[],
            Some(&vault)
        ));
        assert!(!check_account_constraint_ex(
            &vc,
            false,
            true,
            false,
            &other,
            &[0u8; 32],
            &[],
            &[],
            &[],
            Some(&vault)
        ));
        assert!(!check_account_constraint_ex(
            &vc,
            false,
            true,
            false,
            &vault,
            &[0u8; 32],
            &[],
            &[],
            &[],
            None
        ));
    }

    #[test]
    fn strict_vault_gate_and_grant_lifecycle_authorizers_match_spec() {
        let all_six = CAP_VAULT_ELIGIBLE_REQUIREMENTS;
        assert!(!is_vault_eligible(all_six)); // missing CAP_VAULT_ELIGIBLE bit itself
        assert!(is_vault_eligible(all_six | CAP_VAULT_ELIGIBLE));
        assert!(!is_vault_eligible(CAP_VAULT_ELIGIBLE)); // missing the 6 requirements

        // Strict vault gate passes for non-vault templates even if missing requirements.
        assert_eq!(check_strict_vault_gate(0), Ok(()));
        // Fails with exact missing_mask when any vault feature bit is set.
        assert_eq!(
            check_strict_vault_gate(CAP_USES_VAULT_SIGNING),
            Err(CAP_VAULT_ELIGIBLE_REQUIREMENTS as u16)
        );
        assert_eq!(
            check_strict_vault_gate(CAP_USES_GRANT_STATE | (all_six & !CAP_IMMUTABLE)),
            Err(CAP_IMMUTABLE as u16)
        );
        assert_eq!(
            check_strict_vault_gate(CAP_USES_DUTCH_BOUNTY | all_six),
            Ok(())
        );

        let eligible_caps = all_six | CAP_VAULT_ELIGIBLE;
        let owner = [0x11; 32];
        let tpl = [0x22; 32];
        let hash = [0x33; 32];
        let delegate = [0x44; 32];
        let grant_addr = [0x55; 32];
        let bp_hash = [0x66; 32];
        let attacker = [0x99; 32];

        // CreateGrant checks.
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_UPLOADING,
                eligible_caps,
                0,
                16,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::TemplateNotFinalized)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                all_six,
                0,
                16,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::TemplateNotVaultEligible)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                GRANT_FLAG_REVOKED,
                0,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::InvalidFlags)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                0,
                129,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::InvalidStateLen)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                0,
                0,
                0,
                -1,
                &delegate
            ),
            Err(GrantCreateError::InvalidExpiryTs)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
                0,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::InvalidAutoClose)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                GRANT_FLAG_PUBLIC_DELEGATE,
                0,
                0,
                0,
                &delegate
            ),
            Err(GrantCreateError::InvalidDelegateConfig)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                0,
                0,
                0,
                0,
                &[0u8; 32]
            ),
            Err(GrantCreateError::InvalidDelegateConfig)
        );
        assert_eq!(
            authorize_create_grant(
                TEMPLATE_STATE_FINALIZED,
                eligible_caps,
                GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
                128,
                1,
                1_700_000_000,
                &[0u8; 32]
            ),
            Ok(())
        );

        // RunAsGrant checks.
        let base_params = GrantRunAuthParams {
            template_addr: &tpl,
            grant_policy_template: &tpl,
            template_payload_hash: &hash,
            grant_template_payload_hash: &hash,
            template_cap_flags: eligible_caps,
            grant_flags: GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            grant_owner: &owner,
            grant_addr: &grant_addr,
            grant_delegate: &delegate,
            caller_addr: &delegate,
            caller_is_signer: true,
            expiry_ts: 1_000,
            current_unix_ts: 1_000, // exact expiry_ts is STILL valid
            ready_slot: 500,
            current_slot: 500, // exact ready_slot is valid
            max_runs: 2,
            runs_used: 0,
            expected_bound_params_hash: &bp_hash,
            actual_bound_params_hash: &bp_hash,
            rent_recipient_addr: Some(&owner),
            rent_recipient_is_writable: true,
        };
        assert_eq!(
            authorize_grant_run(&base_params),
            Ok(GrantRunDecision {
                new_runs_used: 1,
                will_auto_close: false
            })
        );
        let last_run = GrantRunAuthParams {
            runs_used: 1,
            ..base_params
        };
        assert_eq!(
            authorize_grant_run(&last_run),
            Ok(GrantRunDecision {
                new_runs_used: 2,
                will_auto_close: true
            })
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                template_addr: &attacker,
                ..base_params
            }),
            Err(GrantRunError::GrantTemplateMismatch)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                template_payload_hash: &attacker,
                ..base_params
            }),
            Err(GrantRunError::HashMismatch)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                template_cap_flags: all_six,
                ..base_params
            }),
            Err(GrantRunError::TemplateNotVaultEligible)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                grant_flags: base_params.grant_flags | GRANT_FLAG_REVOKED,
                ..base_params
            }),
            Err(GrantRunError::GrantRevoked)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                caller_is_signer: false,
                ..base_params
            }),
            Err(GrantRunError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                caller_addr: &attacker,
                ..base_params
            }),
            Err(GrantRunError::InvalidGrantDelegate)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                current_unix_ts: 1_001,
                ..base_params
            }),
            Err(GrantRunError::GrantExpired)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                current_slot: 499,
                ..base_params
            }),
            Err(GrantRunError::GrantNotReady)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                runs_used: 2,
                ..base_params
            }),
            Err(GrantRunError::GrantExhausted)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                max_runs: 0,
                runs_used: u32::MAX,
                grant_flags: 0,
                ..base_params
            }),
            Err(GrantRunError::GrantExhausted)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                actual_bound_params_hash: &attacker,
                ..base_params
            }),
            Err(GrantRunError::BoundParamsHashMismatch)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                rent_recipient_is_writable: false,
                ..base_params
            }),
            Err(GrantRunError::AccountNotWritable)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                rent_recipient_addr: Some(&attacker),
                ..base_params
            }),
            Err(GrantRunError::InvalidRentRecipient)
        );
        assert_eq!(
            authorize_grant_run(&GrantRunAuthParams {
                grant_owner: &grant_addr,
                rent_recipient_addr: Some(&grant_addr),
                ..base_params
            }),
            Err(GrantRunError::InvalidRentRecipient)
        );

        // RevokeGrant & CloseGrant checks.
        assert_eq!(authorize_grant_revoke(true, &owner, &owner), Ok(()));
        assert_eq!(
            authorize_grant_revoke(false, &owner, &owner),
            Err(GrantAuthError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_grant_revoke(true, &attacker, &owner),
            Err(GrantAuthError::InvalidGrantOwner)
        );

        // Owner closes anytime to any non-grant writable recipient.
        assert_eq!(
            authorize_grant_close(true, &owner, &owner, &grant_addr, &attacker, true, 0, 0),
            Ok(())
        );
        // Self-alias rent_recipient == grant_addr ALWAYS rejected (even for owner).
        assert_eq!(
            authorize_grant_close(true, &owner, &owner, &grant_addr, &grant_addr, true, 0, 0),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        // Permissionless close requires expiry_ts > 0, now > expiry_ts, and recipient == owner.
        assert_eq!(
            authorize_grant_close(true, &attacker, &owner, &grant_addr, &owner, true, 0, 999),
            Err(GrantCloseError::InvalidGrantOwner)
        );
        assert_eq!(
            authorize_grant_close(true, &attacker, &owner, &grant_addr, &owner, true, 1000, 1000),
            Err(GrantCloseError::GrantNotExpired)
        );
        assert_eq!(
            authorize_grant_close(true, &attacker, &owner, &grant_addr, &attacker, true, 1000, 1001),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        assert_eq!(
            authorize_grant_close(true, &attacker, &owner, &grant_addr, &owner, true, 1000, 1001),
            Ok(())
        );

        // VaultOwnerInvoke checks.
        let self_id = [0xEE; 32];
        let target = [0xDD; 32];
        let vault = [0xAA; 32];
        assert_eq!(
            authorize_vault_owner_invoke(true, &target, &self_id, true, false),
            Ok(())
        );
        assert_eq!(
            authorize_vault_owner_invoke(false, &target, &self_id, true, false),
            Err(VaultInvokeError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_vault_owner_invoke(true, &self_id, &self_id, true, false),
            Err(VaultInvokeError::SelfReentryForbidden)
        );
        assert_eq!(
            authorize_vault_owner_invoke(true, &target, &self_id, false, false),
            Err(VaultInvokeError::IncorrectProgramId)
        );
        assert_eq!(
            authorize_vault_owner_invoke(true, &target, &self_id, true, true),
            Err(VaultInvokeError::InvalidVaultAccount)
        );

        // authorize_owner_invoke_account passthrough & explicit masks.
        assert_eq!(
            authorize_owner_invoke_account(&vault, false, true, &vault, None),
            Ok(CpiAccountAuth {
                is_signer: true,
                is_writable: true
            })
        );
        assert_eq!(
            authorize_owner_invoke_account(&attacker, false, false, &vault, Some((true, false))),
            Err(CpiAuthError::AccountNotWritable)
        );
        assert_eq!(
            authorize_owner_invoke_account(&attacker, false, true, &vault, Some((false, true))),
            Err(CpiAuthError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_owner_invoke_account(&vault, false, true, &vault, Some((false, true))),
            Ok(CpiAccountAuth {
                is_signer: true,
                is_writable: false
            })
        );
    }

    #[test]
    fn compute_dutch_bounty_handles_all_edges_and_matches_u128_reference() {
        // min > max -> None.
        assert_eq!(compute_dutch_bounty(101, 100, 0, 10, 5), None);
        // duration == 0 -> max (even if current_slot <= ready_slot).
        assert_eq!(compute_dutch_bounty(10, 500, 100, 0, 50), Some(500));
        assert_eq!(compute_dutch_bounty(10, 500, 100, 0, 100), Some(500));
        // slot <= ready -> min.
        assert_eq!(compute_dutch_bounty(10, 500, 100, 20, 0), Some(10));
        assert_eq!(compute_dutch_bounty(10, 500, 100, 20, 100), Some(10));
        // elapsed >= duration -> max (even when ready + duration overflows u64).
        assert_eq!(compute_dutch_bounty(10, 500, 100, 20, 120), Some(500));
        assert_eq!(compute_dutch_bounty(10, 500, 100, 20, u64::MAX), Some(500));
        assert_eq!(
            compute_dutch_bounty(10, 500, u64::MAX - 5, 100, u64::MAX),
            Some(10 + (490 * 5) / 100)
        );
        // Extreme 128-bit product exercises divlu (high != 0) without overflow.
        assert_eq!(
            compute_dutch_bounty(0, u64::MAX, 0, u64::MAX, u64::MAX - 1),
            Some(u64::MAX - 1)
        );
        assert_eq!(
            compute_dutch_bounty(1, u64::MAX, 10, u64::MAX, 10 + (1u64 << 63)),
            Some(
                1 + (((u64::MAX - 1) as u128 * (1u64 << 63) as u128) / (u64::MAX as u128)) as u64
            )
        );

        // Deterministic pseudo-random sweep verifying exact equivalence with u128 + monotonicity.
        let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for _ in 0..10_000 {
            let a = next();
            let b = next();
            let (min_b, max_b) = if a <= b { (a, b) } else { (b, a) };
            let ready = next() >> (next() % 32);
            let dur = next().max(1);
            let slot1 = ready.saturating_add(next() % dur);
            let slot2 = slot1.saturating_add(next() % 1024);

            let r1 = compute_dutch_bounty(min_b, max_b, ready, dur, slot1).unwrap();
            let r2 = compute_dutch_bounty(min_b, max_b, ready, dur, slot2).unwrap();
            assert!(r1 >= min_b && r1 <= max_b);
            assert!(r2 >= min_b && r2 <= max_b);
            assert!(r1 <= r2, "monotonicity violated");

            let ref1 = if slot1 <= ready {
                min_b
            } else if slot1 - ready >= dur {
                max_b
            } else {
                min_b + (((max_b - min_b) as u128 * (slot1 - ready) as u128) / (dur as u128)) as u64
            };
            assert_eq!(r1, ref1);
        }
    }

    #[test]
    fn phase2_canonical_decoder_and_static_cu_match_spec() {
        use crate::template::{pack_b4, READ_U64};

        // Word lengths & static CU weights.
        let w_inv = pack_b4(OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0);
        assert_eq!(instruction_word_len(w_inv), Some(1));
        assert_eq!(verify_instruction_canonical(w_inv, 0, 0, 0), Ok(1));
        assert_eq!(static_instruction_cu(w_inv, 0), 1_800);

        let w_bp = pack_b4(OP_READ_BOUND_PARAM, READ_U64, 0, 0);
        assert_eq!(instruction_word_len(w_bp), Some(2));
        assert_eq!(verify_instruction_canonical(w_bp, 0, 0, 0), Ok(2));
        assert_eq!(static_instruction_cu(w_bp, 0), 60);

        let w_rg = pack_b4(OP_READ_GRANT_STATE, READ_U64, 0, 0);
        assert_eq!(instruction_word_len(w_rg), Some(2));
        assert_eq!(verify_instruction_canonical(w_rg, 0, 0, 0), Ok(2));
        assert_eq!(static_instruction_cu(w_rg, 0), 60);

        let w_wg = pack_b4(OP_WRITE_GRANT_STATE, READ_U64, 0, 0);
        assert_eq!(instruction_word_len(w_wg), Some(2));
        assert_eq!(verify_instruction_canonical(w_wg, 0, 0, 0), Ok(2));
        assert_eq!(static_instruction_cu(w_wg, 0), 70);

        let w_db = pack_b4(OP_DUTCH_BOUNTY, 0, 0, 1);
        let w1_db = pack_b4(2, 3, 0, 0);
        assert_eq!(instruction_word_len(w_db), Some(2));
        assert_eq!(verify_instruction_canonical(w_db, w1_db, 0, 0), Ok(2));
        assert_eq!(static_instruction_cu(w_db, 0), 260);

        // Non-canonical rejections.
        assert_eq!(
            verify_instruction_canonical(pack_b4(OP_ACCOUNT_META, META_GRANT_OWNER, 0, 1), 0, 0, 5),
            Err(TemplateError::InvalidInstruction(5))
        );
        assert_eq!(
            verify_instruction_canonical(pack_b4(OP_READ_GRANT_STATE, READ_BYTES, 0, 0), 0, 0, 6),
            Err(TemplateError::InvalidInstruction(6))
        );
        assert_eq!(
            verify_instruction_canonical(pack_b4(OP_DUTCH_BOUNTY, 0x02, 0, 1), 0, 0, 7),
            Err(TemplateError::InvalidFlags(7))
        );
        assert_eq!(
            verify_instruction_canonical(pack_b4(OP_DUTCH_BOUNTY, 0, 0, 1), pack_b4(2, 3, 4, 0), 0, 8),
            Err(TemplateError::InvalidInstruction(8))
        );
    }

    fn make_program_data(
        disc: u32,
        slot: u64,
        option_tag: u8,
        authority: &[u8; 32],
        elf_tail: &[u8],
    ) -> alloc::vec::Vec<u8> {
        let mut out = alloc::vec::Vec::with_capacity(PROGRAM_DATA_HEADER_LEN + elf_tail.len());
        out.extend_from_slice(&disc.to_le_bytes());
        out.extend_from_slice(&slot.to_le_bytes());
        out.push(option_tag);
        out.extend_from_slice(authority);
        out.extend_from_slice(elf_tail);
        out
    }

    #[test]
    fn fee_config_params_validation_enforces_flags_freeze_authority_caps_and_treasury() {
        use crate::template::{
            BALLISTA_PROGRAM_ADDRESS, DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS,
        };

        let authority = [0x11; 32];
        let treasury = [0x22; 32];
        let fee_config = [0x33; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;

        // Valid active config at 0, default, and exact MAX caps (and authority == treasury).
        assert_eq!(
            validate_fee_config_params(0, &authority, &treasury, &fee_config, &self_id, 0, 0),
            Ok(())
        );
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &authority,
                &fee_config,
                &self_id,
                MAX_TEMPLATE_FEE_LAMPORTS,
                MAX_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );

        // Valid genesis freeze (flag set + zero authority), including when fee_config or self_id is zero.
        assert_eq!(
            validate_fee_config_params(
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &[0u8; 32],
                &treasury,
                &fee_config,
                &self_id,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        assert_eq!(
            validate_fee_config_params(
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &[0u8; 32],
                &treasury,
                &[0u8; 32],
                &[0u8; 32],
                0,
                0,
            ),
            Ok(())
        );

        // Unknown flags rejected.
        for bad_flags in [0x02u8, 0x03, 0x80, 0xFF] {
            assert_eq!(
                validate_fee_config_params(
                    bad_flags,
                    &authority,
                    &treasury,
                    &fee_config,
                    &self_id,
                    0,
                    0,
                ),
                Err(FeeConfigError::InvalidFlags)
            );
        }

        // Freeze biconditional enforced in both directions.
        assert_eq!(
            validate_fee_config_params(
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFreezeConfig)
        );
        assert_eq!(
            validate_fee_config_params(0, &[0u8; 32], &treasury, &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFreezeConfig)
        );

        // Refinement B: prevent bricking non-zero authority to un-signable Ballista addresses.
        assert_eq!(
            validate_fee_config_params(0, &fee_config, &treasury, &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            validate_fee_config_params(0, &self_id, &treasury, &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // Exact cap boundaries: MAX + 1 and u64::MAX rejected for both template and grant fees.
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                MAX_TEMPLATE_FEE_LAMPORTS + 1,
                0,
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                u64::MAX,
                0,
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                0,
                MAX_GRANT_FEE_LAMPORTS + 1,
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            validate_fee_config_params(
                0,
                &authority,
                &treasury,
                &fee_config,
                &self_id,
                0,
                u64::MAX,
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );

        // Invalid treasury addresses rejected.
        assert_eq!(
            validate_fee_config_params(0, &authority, &[0u8; 32], &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
        assert_eq!(
            validate_fee_config_params(0, &authority, &fee_config, &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
        assert_eq!(
            validate_fee_config_params(0, &authority, &self_id, &fee_config, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
    }

    #[test]
    fn program_upgrade_authority_checks_bpf_loader_v3_layout_strictly() {
        use crate::template::{BALLISTA_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS};

        let upgrade_auth = [0xAA; 32];
        let program_data = [0xBB; 32];
        let other = [0xCC; 32];
        let valid_min = make_program_data(
            UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
            0,
            1,
            &upgrade_auth,
            &[],
        );
        let valid_with_elf = make_program_data(
            UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
            345_678_901,
            1,
            &upgrade_auth,
            &[0x7F, b'E', b'L', b'F'],
        );

        assert_eq!(
            authorize_program_upgrade_authority(
                true,
                &upgrade_auth,
                &program_data,
                &program_data,
                &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                &valid_min,
            ),
            Ok(())
        );
        assert_eq!(
            authorize_program_upgrade_authority(
                true,
                &upgrade_auth,
                &program_data,
                &program_data,
                &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                &valid_with_elf,
            ),
            Ok(())
        );

        // Non-signer -> MissingRequiredSignature.
        assert_eq!(
            authorize_program_upgrade_authority(
                false,
                &upgrade_auth,
                &program_data,
                &program_data,
                &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                &valid_min,
            ),
            Err(FeeConfigError::MissingRequiredSignature)
        );

        // Wrong program_data PDA.
        assert_eq!(
            authorize_program_upgrade_authority(
                true,
                &upgrade_auth,
                &other,
                &program_data,
                &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                &valid_min,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // Wrong owner.
        for bad_owner in [
            SYSTEM_PROGRAM_ADDRESS,
            BALLISTA_PROGRAM_ADDRESS,
            TOKEN_PROGRAM_ADDRESS,
        ] {
            assert_eq!(
                authorize_program_upgrade_authority(
                    true,
                    &upgrade_auth,
                    &program_data,
                    &program_data,
                    &bad_owner,
                    &valid_min,
                ),
                Err(FeeConfigError::InvalidFeeAuthority)
            );
        }

        // Truncated (< 45 bytes).
        for len in [0usize, 3, 4, 12, 13, 44] {
            assert_eq!(
                authorize_program_upgrade_authority(
                    true,
                    &upgrade_auth,
                    &program_data,
                    &program_data,
                    &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                    &valid_min[..len],
                ),
                Err(FeeConfigError::InvalidFeeAuthority)
            );
        }

        // Wrong enum discriminator (0=Uninitialized, 1=Buffer, 2=Program, 4=unknown).
        for bad_disc in [0u32, 1, 2, 4, u32::MAX] {
            let bytes = make_program_data(bad_disc, 10, 1, &upgrade_auth, &[]);
            assert_eq!(
                authorize_program_upgrade_authority(
                    true,
                    &upgrade_auth,
                    &program_data,
                    &program_data,
                    &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                    &bytes,
                ),
                Err(FeeConfigError::InvalidFeeAuthority)
            );
        }

        // Option::None (immutable program) and corrupt bincode option tags.
        for bad_tag in [0u8, 2, 255] {
            let bytes = make_program_data(
                UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
                10,
                bad_tag,
                &upgrade_auth,
                &[],
            );
            assert_eq!(
                authorize_program_upgrade_authority(
                    true,
                    &upgrade_auth,
                    &program_data,
                    &program_data,
                    &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                    &bytes,
                ),
                Err(FeeConfigError::InvalidFeeAuthority)
            );
        }

        // Authority mismatch (whole key, byte 0, byte 31).
        assert_eq!(
            authorize_program_upgrade_authority(
                true,
                &other,
                &program_data,
                &program_data,
                &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                &valid_min,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        for flip_idx in [0usize, 15, 31] {
            let mut wrong = upgrade_auth;
            wrong[flip_idx] ^= 1;
            assert_eq!(
                authorize_program_upgrade_authority(
                    true,
                    &wrong,
                    &program_data,
                    &program_data,
                    &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
                    &valid_min,
                ),
                Err(FeeConfigError::InvalidFeeAuthority)
            );
        }
    }

    #[test]
    fn authorize_init_and_update_fee_config_enforce_auth_freeze_precedence_and_irreversibility() {
        use crate::template::{
            BALLISTA_PROGRAM_ADDRESS, DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS,
            TOKEN_PROGRAM_ADDRESS,
        };

        let upgrade_auth = [0x11; 32];
        let payer = [0x22; 32];
        let program_data = [0x33; 32];
        let fee_config = [0x44; 32];
        let new_auth = [0x55; 32];
        let treasury = [0x66; 32];
        let attacker = [0x99; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;

        let pd_bytes = make_program_data(
            UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
            100,
            1,
            &upgrade_auth,
            &[0xDE, 0xAD],
        );

        let base = InitFeeConfigAuthParams {
            upgrade_authority_is_signer: true,
            upgrade_authority_addr: &upgrade_auth,
            payer_is_signer: true,
            payer_is_writable: true,
            payer_addr: &payer,
            program_data_addr: &program_data,
            expected_program_data_addr: &program_data,
            program_data_owner: &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            program_data_bytes: &pd_bytes,
            fee_config_addr: &fee_config,
            expected_fee_config_addr: &fee_config,
            fee_config_is_writable: true,
            fee_config_owner: &SYSTEM_PROGRAM_ADDRESS,
            fee_config_data_len: 0,
            self_program_id: &self_id,
            flags: 0,
            new_authority: &new_auth,
            new_treasury: &treasury,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        };

        // Valid: separate upgrade_authority & payer, single-wallet upgrade_authority == payer, and genesis freeze.
        assert_eq!(authorize_init_fee_config(&base), Ok(()));
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                payer_addr: &upgrade_auth,
                ..base
            }),
            Ok(())
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                new_authority: &[0u8; 32],
                ..base
            }),
            Ok(())
        );

        // Signer & writability checks.
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                upgrade_authority_is_signer: false,
                ..base
            }),
            Err(FeeConfigError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                payer_is_signer: false,
                ..base
            }),
            Err(FeeConfigError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                payer_is_writable: false,
                ..base
            }),
            Err(FeeConfigError::AccountNotWritable)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                fee_config_is_writable: false,
                ..base
            }),
            Err(FeeConfigError::AccountNotWritable)
        );

        // ProgramData check failure propagates InvalidFeeAuthority.
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                upgrade_authority_addr: &attacker,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // fee_config PDA, already-initialized, wrong-owner, non-empty, and fee_config == payer checks.
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                fee_config_addr: &attacker,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                fee_config_owner: &self_id,
                fee_config_data_len: 88,
                ..base
            }),
            Err(FeeConfigError::FeeConfigAlreadyInitialized)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                fee_config_owner: &TOKEN_PROGRAM_ADDRESS,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                fee_config_data_len: 1,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                payer_addr: &fee_config,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeConfig)
        );

        // Parameter validation checks inside init (including Refinement B).
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                new_authority: &fee_config,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                new_authority: &self_id,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                template_fee_lamports: MAX_TEMPLATE_FEE_LAMPORTS + 1,
                ..base
            }),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            authorize_init_fee_config(&InitFeeConfigAuthParams {
                new_treasury: &fee_config,
                ..base
            }),
            Err(FeeConfigError::InvalidFeeTreasury)
        );

        // UpdateFeeConfig: live updates, authority rotation, exact caps, 0-fee, freeze transition.
        let rotated_auth = [0x77; 32];
        let rotated_treasury = [0x88; 32];
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &rotated_treasury,
                MAX_TEMPLATE_FEE_LAMPORTS,
                MAX_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &rotated_auth,
                true,
                &rotated_auth,
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &rotated_treasury,
                0,
                0,
            ),
            Ok(())
        );

        // Missing signature & non-writable checks run before freeze/authority checks.
        assert_eq!(
            authorize_update_fee_config(
                false,
                &attacker,
                true,
                &[0u8; 32],
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &rotated_treasury,
                0,
                0,
            ),
            Err(FeeConfigError::MissingRequiredSignature)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &attacker,
                false,
                &[0u8; 32],
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &rotated_treasury,
                0,
                0,
            ),
            Err(FeeConfigError::AccountNotWritable)
        );

        // Freeze precedence: frozen config ALWAYS returns FeeConfigFrozen even for wrong signer
        // or zero signer or invalid parameters.
        for signer in [&new_auth, &attacker, &[0u8; 32]] {
            assert_eq!(
                authorize_update_fee_config(
                    true,
                    signer,
                    true,
                    &[0u8; 32],
                    &fee_config,
                    &self_id,
                    0xFF,
                    &fee_config,
                    &[0u8; 32],
                    u64::MAX,
                    u64::MAX,
                ),
                Err(FeeConfigError::FeeConfigFrozen)
            );
        }

        // Wrong signer on unfrozen config -> InvalidFeeAuthority.
        assert_eq!(
            authorize_update_fee_config(
                true,
                &attacker,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &rotated_treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // 2-step freeze irreversibility: step 1 freezes to [0; 32], step 2 always fails with FeeConfigFrozen.
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &[0u8; 32],
                &rotated_treasury,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &[0u8; 32],
                &fee_config,
                &self_id,
                0,
                &new_auth,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::FeeConfigFrozen)
        );

        // Parameter validation checks inside update (freeze biconditional, Refinement B, caps, treasury).
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &[0u8; 32],
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFreezeConfig)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &rotated_auth,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFreezeConfig)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &fee_config,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &self_id,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &treasury,
                0,
                MAX_GRANT_FEE_LAMPORTS + 1,
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &new_auth,
                true,
                &new_auth,
                &fee_config,
                &self_id,
                0,
                &rotated_auth,
                &self_id,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
    }

    #[test]
    fn resolve_fee_config_state_handles_all_six_states_fail_closed() {
        use crate::template::{
            FeeConfigHeader, BALLISTA_PROGRAM_ADDRESS, DEFAULT_GRANT_FEE_LAMPORTS,
            DEFAULT_TEMPLATE_FEE_LAMPORTS, TOKEN_PROGRAM_ADDRESS,
        };

        let fee_config = [0x44; 32];
        let wrong_pda = [0x99; 32];
        let authority = [0x11; 32];
        let treasury = [0x22; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let expected_bump = 252;

        let valid_bytes = FeeConfigHeader::new(
            expected_bump,
            authority,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap()
        .as_bytes()
        .to_vec();

        // State 1: Wrong PDA address -> InvalidFeeConfig.
        assert_eq!(
            resolve_fee_config_state(
                &wrong_pda,
                &fee_config,
                expected_bump,
                &SYSTEM_PROGRAM_ADDRESS,
                &self_id,
                &[],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );

        // State 2: Canonical PDA, System-owned, data_len == 0 -> Uninitialized.
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &SYSTEM_PROGRAM_ADDRESS,
                &self_id,
                &[],
            ),
            Ok(FeeConfigAccountState::Uninitialized)
        );

        // State 3: Canonical PDA, System-owned, data_len > 0 -> InvalidFeeConfig.
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &SYSTEM_PROGRAM_ADDRESS,
                &self_id,
                &[0],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &SYSTEM_PROGRAM_ADDRESS,
                &self_id,
                &valid_bytes,
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );

        // State 4: Canonical PDA, Ballista-owned, valid 88B header -> Initialized.
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &self_id,
                &self_id,
                &valid_bytes,
            ),
            Ok(FeeConfigAccountState::Initialized {
                treasury,
                template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
            })
        );
        // Also succeeds for frozen zero-fee config.
        let frozen_zero = FeeConfigHeader::new(expected_bump, [0u8; 32], treasury, 0, 0)
            .unwrap()
            .as_bytes()
            .to_vec();
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &self_id,
                &self_id,
                &frozen_zero,
            ),
            Ok(FeeConfigAccountState::Initialized {
                treasury,
                template_fee_lamports: 0,
                grant_fee_lamports: 0,
            })
        );

        // State 5: Canonical PDA, Ballista-owned, corrupt/wrong-bump/wrong-len/bad-treasury/over-cap -> InvalidFeeConfig.
        // Wrong bump.
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump - 1,
                &self_id,
                &self_id,
                &valid_bytes,
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        // Empty / short / long.
        assert_eq!(
            resolve_fee_config_state(&fee_config, &fee_config, expected_bump, &self_id, &self_id, &[]),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &self_id,
                &self_id,
                &valid_bytes[..87],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        let mut long_bytes = valid_bytes.clone();
        long_bytes.push(0);
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &self_id,
                &self_id,
                &long_bytes,
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        // Bad discriminator, version, flags, reserved, zero treasury, over-cap fees.
        let mut bad_disc = valid_bytes.clone();
        bad_disc[0] = 1;
        assert_eq!(
            resolve_fee_config_state(&fee_config, &fee_config, expected_bump, &self_id, &self_id, &bad_disc),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        let mut bad_cap = valid_bytes.clone();
        bad_cap[72..80].copy_from_slice(&(MAX_TEMPLATE_FEE_LAMPORTS + 1).to_le_bytes());
        assert_eq!(
            resolve_fee_config_state(&fee_config, &fee_config, expected_bump, &self_id, &self_id, &bad_cap),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        // Treasury == fee_config or treasury == self_id rejected even when header parses.
        let tr_is_fc = FeeConfigHeader::new(expected_bump, authority, fee_config, 100, 100)
            .unwrap()
            .as_bytes()
            .to_vec();
        assert_eq!(
            resolve_fee_config_state(&fee_config, &fee_config, expected_bump, &self_id, &self_id, &tr_is_fc),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        let tr_is_self = FeeConfigHeader::new(expected_bump, authority, self_id, 100, 100)
            .unwrap()
            .as_bytes()
            .to_vec();
        assert_eq!(
            resolve_fee_config_state(&fee_config, &fee_config, expected_bump, &self_id, &self_id, &tr_is_self),
            Err(FeeConfigError::InvalidFeeConfig)
        );

        // State 6: Canonical PDA, other owner -> InvalidFeeConfig (both empty and valid-shaped data).
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &TOKEN_PROGRAM_ADDRESS,
                &self_id,
                &[],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            resolve_fee_config_state(
                &fee_config,
                &fee_config,
                expected_bump,
                &TOKEN_PROGRAM_ADDRESS,
                &self_id,
                &valid_bytes,
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
    }

    #[test]
    fn authorize_creation_fee_enforces_zero_bypass_aliasing_self_pay_and_payer_writability() {
        use crate::template::{
            BALLISTA_PROGRAM_ADDRESS, DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS,
            TOKEN_PROGRAM_ADDRESS,
        };

        let payer = [0x11; 32];
        let treasury = [0x22; 32];
        let fee_config = [0x33; 32];
        let template = [0x44; 32];
        let grant_pda = [0x55; 32];
        let vault_pda = [0x66; 32];
        let wrong_treasury = [0x99; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let forbidden: [&[u8; 32]; 3] = [&template, &grant_pda, &vault_pda];

        let valid_tr = TreasuryAccountInfo {
            addr: &treasury,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            is_writable: true,
        };
        let bogus_tr = TreasuryAccountInfo {
            addr: &template,
            owner: &self_id,
            is_writable: false,
        };

        // 1. Uninitialized -> 0 fee, no transfer, trailing treasury ignored, payer_is_writable not required.
        for kind in [FeeKind::Template, FeeKind::Grant] {
            for tr in [None, Some(valid_tr), Some(bogus_tr)] {
                for payer_w in [false, true] {
                    assert_eq!(
                        authorize_creation_fee(
                            FeeConfigAccountState::Uninitialized,
                            kind,
                            &payer,
                            payer_w,
                            &fee_config,
                            &self_id,
                            &forbidden,
                            tr,
                        ),
                        Ok(FeePaymentDecision {
                            lamports: 0,
                            should_transfer: false,
                        })
                    );
                }
            }
        }

        // 2. Configured 0-fee for the requested FeeKind (even when the other FeeKind is non-zero).
        let tpl_zero_grant_nonzero = FeeConfigAccountState::Initialized {
            treasury,
            template_fee_lamports: 0,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        };
        assert_eq!(
            authorize_creation_fee(
                tpl_zero_grant_nonzero,
                FeeKind::Template,
                &payer,
                false,
                &fee_config,
                &self_id,
                &forbidden,
                None,
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );
        assert_eq!(
            authorize_creation_fee(
                tpl_zero_grant_nonzero,
                FeeKind::Template,
                &payer,
                false,
                &fee_config,
                &self_id,
                &forbidden,
                Some(bogus_tr),
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );
        assert_eq!(
            authorize_creation_fee(
                tpl_zero_grant_nonzero,
                FeeKind::Grant,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_GRANT_FEE_LAMPORTS,
                should_transfer: true,
            })
        );

        let tpl_nonzero_grant_zero = FeeConfigAccountState::Initialized {
            treasury,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: 0,
        };
        assert_eq!(
            authorize_creation_fee(
                tpl_nonzero_grant_zero,
                FeeKind::Grant,
                &payer,
                false,
                &fee_config,
                &self_id,
                &forbidden,
                None,
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );

        // 3. Direct over-cap state rejected with FeeExceedsCap.
        let over_cap = FeeConfigAccountState::Initialized {
            treasury,
            template_fee_lamports: MAX_TEMPLATE_FEE_LAMPORTS + 1,
            grant_fee_lamports: MAX_GRANT_FEE_LAMPORTS + 1,
        };
        assert_eq!(
            authorize_creation_fee(
                over_cap,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );
        assert_eq!(
            authorize_creation_fee(
                over_cap,
                FeeKind::Grant,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Err(FeeConfigError::FeeExceedsCap)
        );

        // 4. Live non-zero fees (exact MAX caps too).
        let active = FeeConfigAccountState::Initialized {
            treasury,
            template_fee_lamports: MAX_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: MAX_GRANT_FEE_LAMPORTS,
        };
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Ok(FeePaymentDecision {
                lamports: MAX_TEMPLATE_FEE_LAMPORTS,
                should_transfer: true,
            })
        );
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Grant,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &treasury,
                    owner: &TOKEN_PROGRAM_ADDRESS, // non-Ballista owner allowed
                    is_writable: true,
                }),
            ),
            Ok(FeePaymentDecision {
                lamports: MAX_GRANT_FEE_LAMPORTS,
                should_transfer: true,
            })
        );

        // 5. Refinement C: non-self transfer with readonly payer returns AccountNotWritable cleanly.
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                false,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Grant,
                &payer,
                false,
                &fee_config,
                &self_id,
                &forbidden,
                Some(valid_tr),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );

        // 6. Self-payment (treasury == payer): skips CPI (should_transfer == false) even if payer_is_writable == false,
        //    after all treasury guards pass.
        let self_pay_state = FeeConfigAccountState::Initialized {
            treasury: payer,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        };
        let self_pay_tr = TreasuryAccountInfo {
            addr: &payer,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            is_writable: true,
        };
        for payer_w in [false, true] {
            assert_eq!(
                authorize_creation_fee(
                    self_pay_state,
                    FeeKind::Template,
                    &payer,
                    payer_w,
                    &fee_config,
                    &self_id,
                    &forbidden,
                    Some(self_pay_tr),
                ),
                Ok(FeePaymentDecision {
                    lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                    should_transfer: false,
                })
            );
        }
        // Self-pay still rejects readonly treasury, Ballista-owned treasury, and aliased treasury.
        assert_eq!(
            authorize_creation_fee(
                self_pay_state,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &payer,
                    owner: &SYSTEM_PROGRAM_ADDRESS,
                    is_writable: false,
                }),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );
        assert_eq!(
            authorize_creation_fee(
                self_pay_state,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &payer,
                    owner: &self_id,
                    is_writable: true,
                }),
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
        assert_eq!(
            authorize_creation_fee(
                self_pay_state,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &[&payer],
                Some(self_pay_tr),
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );

        // 7. Missing, wrong, readonly, Ballista-owned, invalid-address, and aliased treasury rejections.
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                None,
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &wrong_treasury,
                    owner: &SYSTEM_PROGRAM_ADDRESS,
                    is_writable: true,
                }),
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &treasury,
                    owner: &SYSTEM_PROGRAM_ADDRESS,
                    is_writable: false,
                }),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );
        assert_eq!(
            authorize_creation_fee(
                active,
                FeeKind::Template,
                &payer,
                true,
                &fee_config,
                &self_id,
                &forbidden,
                Some(TreasuryAccountInfo {
                    addr: &treasury,
                    owner: &self_id,
                    is_writable: true,
                }),
            ),
            Err(FeeConfigError::InvalidFeeTreasury)
        );

        // Forbidden treasury addresses ([0; 32], fee_config, self_program_id) rejected even if state matches.
        for bad_tr_addr in [[0u8; 32], fee_config, self_id] {
            let poisoned_state = FeeConfigAccountState::Initialized {
                treasury: bad_tr_addr,
                template_fee_lamports: 1,
                grant_fee_lamports: 1,
            };
            assert_eq!(
                authorize_creation_fee(
                    poisoned_state,
                    FeeKind::Template,
                    &payer,
                    true,
                    &fee_config,
                    &self_id,
                    &forbidden,
                    Some(TreasuryAccountInfo {
                        addr: &bad_tr_addr,
                        owner: &SYSTEM_PROGRAM_ADDRESS,
                        is_writable: true,
                    }),
                ),
                Err(FeeConfigError::InvalidFeeTreasury)
            );
        }

        // Aliasing every forbidden slot (template, grant_pda, vault_pda) rejected.
        for &aliased in &forbidden {
            let aliased_state = FeeConfigAccountState::Initialized {
                treasury: *aliased,
                template_fee_lamports: 1,
                grant_fee_lamports: 1,
            };
            assert_eq!(
                authorize_creation_fee(
                    aliased_state,
                    FeeKind::Grant,
                    &payer,
                    true,
                    &fee_config,
                    &self_id,
                    &forbidden,
                    Some(TreasuryAccountInfo {
                        addr: aliased,
                        owner: &SYSTEM_PROGRAM_ADDRESS,
                        is_writable: true,
                    }),
                ),
                Err(FeeConfigError::InvalidFeeTreasury)
            );
        }
    }
}
