//! Tier-1 `#![forbid(unsafe_code)]` Security Kernel Kani proofs (`ballista_common::kernel`).
//!
//! Every proof models **arbitrary symbolic `Address` equality** (accounts CAN alias!) and verifies
//! the exact authorization, aliasing, vault-signer, Strict Vault Gate, lifecycle, `RunChecked`,
//! `VaultOwnerInvoke`, canonical decode, and Dutch-auction bounty (`mul64` + `divlu`) invariants
//! shared verbatim by `ballista-common` and the on-chain `ballista` program.

use ballista_common::instruction::{FEE_UPDATE_FLAGS_MASK, FEE_UPDATE_FLAG_FREEZE_AUTHORITY};
use ballista_common::kernel::*;
use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_address, any_range, eq_bytes32, one_of, windowed_u64};

/// Proves that `check_writable_cpi_target_masked`, `check_writable_cpi_target`, and `authorize_cpi`
/// reject ANY writable CPI meta aliasing `template_addr` or any `ACCOUNT_STRICT_READONLY` slot,
/// even under arbitrary symbolic `Address` equality across all accounts.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(34))]
pub fn proof_strict_ro_and_template_block_aliased_writable_cpi() {
    let has_template: bool = any();
    let tpl_raw = any_address();
    let template_addr = if has_template { Some(&tpl_raw) } else { None };

    let addrs: [[u8; 32]; 3] = [any_address(), any_address(), any_address()];
    let mask_low: u8 = any::<u8>() & 0x07;

    let meta_addr = any_address();
    let meta_is_writable: bool = any();

    // Independent mathematical specification: a writable meta is forbidden iff it aliases the
    // template or any strict-readonly runtime slot.
    let aliases_template = has_template && eq_bytes32(&meta_addr, &tpl_raw);
    let aliases_strict_ro = ((mask_low & 1) != 0 && eq_bytes32(&meta_addr, &addrs[0]))
        || ((mask_low & 2) != 0 && eq_bytes32(&meta_addr, &addrs[1]))
        || ((mask_low & 4) != 0 && eq_bytes32(&meta_addr, &addrs[2]));
    let expected_ok = !meta_is_writable || (!aliases_template && !aliases_strict_ro);

    // Dispatch concrete `(strict_ro_mask, ro_slice)` so CBMC exits both `for &ro in strict_ro_addrs`
    // and `while strict_ro_mask != 0` in 0..=3 iterations while `unwind(34)` covers `memcmp(32)`.
    let check_with_ro = |strict_ro_mask: u64, ro_slice: &[&[u8; 32]]| {
        let masked_ok = check_writable_cpi_target_masked(
            &meta_addr,
            meta_is_writable,
            template_addr,
            strict_ro_mask,
            |idx| addrs.get(idx),
        );
        let slice_ok =
            check_writable_cpi_target(&meta_addr, meta_is_writable, template_addr, ro_slice);
        let auth_res = authorize_cpi(&[(&meta_addr, meta_is_writable)], template_addr, ro_slice);

        assert_eq!(masked_ok, expected_ok);
        assert_eq!(slice_ok, expected_ok);
        assert_eq!(auth_res.is_ok(), expected_ok);
        if !expected_ok {
            assert_eq!(auth_res, Err(CpiAuthError::StrictReadonlyViolation));
        }
    };

    match mask_low {
        0 => {
            check_with_ro(0, &[]);
        }
        1 => {
            check_with_ro(1, &[&addrs[0]]);
        }
        2 => {
            check_with_ro(2, &[&addrs[1]]);
        }
        3 => {
            check_with_ro(3, &[&addrs[0], &addrs[1]]);
        }
        4 => {
            check_with_ro(4, &[&addrs[2]]);
        }
        5 => {
            check_with_ro(5, &[&addrs[0], &addrs[2]]);
        }
        6 => {
            check_with_ro(6, &[&addrs[1], &addrs[2]]);
        }
        _ => {
            check_with_ro(7, &[&addrs[0], &addrs[1], &addrs[2]]);
        }
    }

    cover!(meta_is_writable && aliases_template, "writable CPI aliasing template is blocked");
    cover!(meta_is_writable && aliases_strict_ro, "writable CPI aliasing strict-RO slot is blocked");
    cover!(!meta_is_writable && aliases_strict_ro, "read-only CPI aliasing strict-RO slot is allowed");
    cover!(meta_is_writable && expected_ok, "non-aliased writable CPI is allowed");
}

/// Proves that `check_writable_vault_cpi_target_masked`, `check_writable_vault_cpi_target`, and
/// `authorize_vault_cpi` reject ANY writable CPI meta aliasing `template_pda`, `grant_pda`, or any
/// `strict_ro_mask` slot under full symbolic address aliasing across a multi-meta CPI call.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(34))]
pub fn proof_vault_cpi_blocks_grant_and_template_write_aliasing() {
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn check_with_ro(
        metas: &[(&[u8; 32], bool); 2],
        has_template: bool,
        has_grant: bool,
        template_pda: &[u8; 32],
        grant_pda: &[u8; 32],
        tpl_opt: Option<&[u8; 32]>,
        grant_opt: Option<&[u8; 32]>,
        runtime_addrs: &[[u8; 32]; 2],
        strict_ro_mask: u64,
        ro_slice: &[&[u8; 32]],
    ) -> bool {
        let mut any_violation = false;
        for &(addr, is_w) in metas {
            let masked_ok = check_writable_vault_cpi_target_masked(
                addr,
                is_w,
                tpl_opt,
                grant_opt,
                strict_ro_mask,
                |idx| runtime_addrs.get(idx),
            );
            let slice_ok =
                check_writable_vault_cpi_target(addr, is_w, tpl_opt, grant_opt, ro_slice);
            let hits_tpl = has_template && eq_bytes32(addr, template_pda);
            let hits_grant = has_grant && eq_bytes32(addr, grant_pda);
            let hits_ro = ((strict_ro_mask & 1) != 0 && eq_bytes32(addr, &runtime_addrs[0]))
                || ((strict_ro_mask & 2) != 0 && eq_bytes32(addr, &runtime_addrs[1]));
            let expected_meta_ok = !is_w || (!hits_tpl && !hits_grant && !hits_ro);
            assert_eq!(masked_ok, expected_meta_ok);
            assert_eq!(slice_ok, expected_meta_ok);
            if !expected_meta_ok {
                any_violation = true;
            }
        }

        let cpi_res = authorize_vault_cpi(metas, tpl_opt, grant_opt, ro_slice);
        if any_violation {
            assert_eq!(cpi_res, Err(CpiAuthError::StrictReadonlyViolation));
            false
        } else {
            assert_eq!(cpi_res, Ok(()));
            true
        }
    }

    let has_template: bool = any();
    let has_grant: bool = any();
    let template_pda = any_address();
    let grant_pda = any_address();
    let tpl_opt = if has_template { Some(&template_pda) } else { None };
    let grant_opt = if has_grant { Some(&grant_pda) } else { None };

    let runtime_addrs: [[u8; 32]; 2] = [any_address(), any_address()];
    let mask_low: u8 = any::<u8>() & 0x03;

    let m0 = any_address();
    let m1 = any_address();
    let w0: bool = any();
    let w1: bool = any();
    let metas: [(&[u8; 32], bool); 2] = [(&m0, w0), (&m1, w1)];

    let cpi_ok = match mask_low {
        0 => check_with_ro(
            &metas,
            has_template,
            has_grant,
            &template_pda,
            &grant_pda,
            tpl_opt,
            grant_opt,
            &runtime_addrs,
            0,
            &[],
        ),
        1 => check_with_ro(
            &metas,
            has_template,
            has_grant,
            &template_pda,
            &grant_pda,
            tpl_opt,
            grant_opt,
            &runtime_addrs,
            1,
            &[&runtime_addrs[0]],
        ),
        2 => check_with_ro(
            &metas,
            has_template,
            has_grant,
            &template_pda,
            &grant_pda,
            tpl_opt,
            grant_opt,
            &runtime_addrs,
            2,
            &[&runtime_addrs[1]],
        ),
        _ => check_with_ro(
            &metas,
            has_template,
            has_grant,
            &template_pda,
            &grant_pda,
            tpl_opt,
            grant_opt,
            &runtime_addrs,
            3,
            &[&runtime_addrs[0], &runtime_addrs[1]],
        ),
    };

    cover!(has_grant && w0 && eq_bytes32(&m0, &grant_pda), "writable CPI aliasing grant_pda rejected");
    cover!(has_template && w1 && eq_bytes32(&m1, &template_pda), "writable CPI aliasing template_pda rejected");
    cover!(cpi_ok && (w0 || w1), "valid writable vault CPI accepted");
}

/// Proves that `ACCOUNT_VAULT_SIGNER` CPI signing is authorized ONLY when:
/// 1. The slot constraint has `ACCOUNT_VAULT_SIGNER` (and is a valid fixed, non-signer,
///    non-executable constraint);
/// 2. The instruction is `OP_INVOKE_VAULT_SIGNED` (`allow_vault_signer == true`);
/// 3. Execution is inside `RunAsGrant` (`in_grant_context == true`);
/// 4. The runtime account address equals `active_vault_pda`.
#[cfg_attr(kani, kani::proof)]
pub fn proof_vault_cpi_signer_only_active_vault() {
    let constraint_flags: u8 = any();
    let record_flags: u8 = any();
    let account_is_writable: bool = any();
    let allow_vault_signer: bool = any();
    let in_grant_context: bool = any();
    let is_row: bool = any();
    let account_addr = any_address();
    let active_vault_pda = any_address();
    let active_vault = if in_grant_context {
        Some(&active_vault_pda)
    } else {
        None
    };

    // 1. AccountConstraint static flag canonicality.
    let cflags_ok = check_account_constraint_flags(constraint_flags, is_row);
    let has_c_vs = (constraint_flags & ACCOUNT_VAULT_SIGNER) != 0;
    let expected_cflags_ok = (constraint_flags & !ACCOUNT_FLAGS_MASK) == 0
        && (constraint_flags & ACCOUNT_WRITABILITY_MASK).count_ones() <= 1
        && (!has_c_vs
            || (!is_row && (constraint_flags & (ACCOUNT_SIGNER | ACCOUNT_EXECUTABLE)) == 0));
    assert_eq!(cflags_ok, expected_cflags_ok);

    // 2. CPI flag ceiling check (static and dynamic agree identically).
    let static_ok =
        authorize_cpi_account_flags_static_ex(constraint_flags, record_flags, allow_vault_signer);
    let dyn_res = authorize_cpi_account_flags_ex(
        constraint_flags,
        record_flags,
        account_is_writable,
        allow_vault_signer,
    );
    assert_eq!(static_ok, dyn_res.is_ok());
    // Standard `OP_INVOKE` wrapper must match `allow_vault_signer == false`.
    assert_eq!(
        authorize_cpi_account_flags_static(constraint_flags, record_flags),
        authorize_cpi_account_flags_static_ex(constraint_flags, record_flags, false)
    );
    assert_eq!(
        authorize_cpi_account_flags(constraint_flags, record_flags, account_is_writable),
        authorize_cpi_account_flags_ex(constraint_flags, record_flags, account_is_writable, false)
    );

    let has_r_s = (record_flags & ACCOUNT_SIGNER) != 0;
    let has_r_vs = (record_flags & ACCOUNT_VAULT_SIGNER) != 0;
    let has_r_w = (record_flags & ACCOUNT_WRITABLE) != 0;
    let has_r_dw = (record_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0;

    if let Ok(auth) = dyn_res {
        assert_eq!(record_flags & !CPI_ACCOUNT_FLAGS_MASK, 0);
        assert!(!(has_r_w && has_r_dw));
        assert!(!(has_r_s && has_r_vs));
        if has_r_s {
            assert!((constraint_flags & ACCOUNT_SIGNER) != 0);
        }
        if has_r_vs {
            assert!(allow_vault_signer);
            assert!(has_c_vs);
        }
        if has_r_w {
            assert!((constraint_flags & ACCOUNT_WRITABLE) != 0);
        }
        if has_r_dw {
            assert!((constraint_flags & ACCOUNT_DYNAMIC_WRITABLE) != 0);
        }
        assert_eq!(auth.is_signer, has_r_s || has_r_vs);
        assert_eq!(auth.is_writable, has_r_w || (has_r_dw && account_is_writable));
    }

    // 3. Active vault PDA signer gate.
    let signer_res = authorize_vault_cpi_signer(&account_addr, record_flags, active_vault);
    if has_r_vs {
        let expected_vault_ok = in_grant_context && account_addr == active_vault_pda;
        assert_eq!(signer_res.is_ok(), expected_vault_ok);
        if !expected_vault_ok {
            assert_eq!(signer_res, Err(CpiAuthError::PrivilegeEscalation));
        }
    } else {
        assert_eq!(signer_res, Ok(()));
    }

    // Combined end-to-end vault-signing authorization:
    let vault_signing_authorized =
        has_r_vs && cflags_ok && dyn_res.is_ok() && signer_res.is_ok();
    if vault_signing_authorized {
        assert!(has_c_vs && !is_row);
        assert!(allow_vault_signer);
        assert!(in_grant_context);
        assert_eq!(account_addr, active_vault_pda);
    }

    // 4. `check_account_constraint_ex` also enforces `active_vault` for `ACCOUNT_VAULT_SIGNER`.
    let constraint = AccountConstraint {
        flags: if cflags_ok { constraint_flags } else { ACCOUNT_VAULT_SIGNER },
        address_index: NO_INDEX,
        owner_a_index: NO_INDEX,
        owner_b_index: NO_INDEX,
        min_data_len_le: [0; 4],
        disc_offset_le: [0; 2],
        disc_blob_offset_le: [0; 2],
        disc_len: 0,
        reserved: [0; 3],
    };
    let acct_ok = check_account_constraint_ex(
        &constraint,
        false,
        account_is_writable,
        false,
        &account_addr,
        &[0u8; 32],
        &[],
        &[],
        &[],
        active_vault,
    );
    if (constraint.flags & ACCOUNT_VAULT_SIGNER) != 0 && acct_ok {
        assert!(in_grant_context && account_addr == active_vault_pda);
    }

    cover!(vault_signing_authorized, "active vault signing authorized");
    cover!(has_r_vs && !in_grant_context, "vault signer rejected outside grant context");
    cover!(has_r_vs && in_grant_context && account_addr != active_vault_pda, "wrong vault rejected");
}

/// Proves that `authorize_grant_run`, `authorize_create_grant`, and `authorize_grant_revoke`
/// enforce every Grant invariant without exception.
#[cfg_attr(kani, kani::proof)]
pub fn proof_grant_run_authorization() {
    let template_addr = any_address();
    let grant_policy_template = any_address();
    let template_payload_hash = any_address();
    let grant_template_payload_hash = any_address();
    let template_cap_flags: u32 = any();
    let grant_flags: u8 = any();
    let grant_owner = any_address();
    let grant_addr = any_address();
    let grant_delegate = any_address();
    let caller_addr = any_address();
    let caller_is_signer: bool = any();
    let expiry_ts: i64 = any();
    let current_unix_ts: i64 = any();
    let ready_slot: u64 = any();
    let current_slot: u64 = any();
    let max_runs: u32 = any();
    let runs_used: u32 = any();
    let expected_bound_params_hash = any_address();
    let actual_bound_params_hash = any_address();
    let has_rent_recipient: bool = any();
    let rent_recipient_raw = any_address();
    let rent_recipient_addr = if has_rent_recipient {
        Some(&rent_recipient_raw)
    } else {
        None
    };
    let rent_recipient_is_writable: bool = any();

    let params = GrantRunAuthParams {
        template_addr: &template_addr,
        grant_policy_template: &grant_policy_template,
        template_payload_hash: &template_payload_hash,
        grant_template_payload_hash: &grant_template_payload_hash,
        template_cap_flags,
        grant_flags,
        grant_owner: &grant_owner,
        grant_addr: &grant_addr,
        grant_delegate: &grant_delegate,
        caller_addr: &caller_addr,
        caller_is_signer,
        expiry_ts,
        current_unix_ts,
        ready_slot,
        current_slot,
        max_runs,
        runs_used,
        expected_bound_params_hash: &expected_bound_params_hash,
        actual_bound_params_hash: &actual_bound_params_hash,
        rent_recipient_addr,
        rent_recipient_is_writable,
    };

    let res = authorize_grant_run(&params);

    let tpl_ok = template_addr == grant_policy_template;
    let hash_ok = template_payload_hash == grant_template_payload_hash;
    let eligible_ok = is_vault_eligible(template_cap_flags);
    let not_revoked = (grant_flags & GRANT_FLAG_REVOKED) == 0;
    let is_public = (grant_flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0;
    let caller_ok = is_public || (caller_is_signer && caller_addr == grant_delegate);
    let not_expired = expiry_ts == 0 || (expiry_ts > 0 && current_unix_ts <= expiry_ts);
    let ready_ok = ready_slot == 0 || current_slot >= ready_slot;
    let runs_ok = (max_runs == 0 || runs_used < max_runs) && runs_used < u32::MAX;
    let bp_ok = actual_bound_params_hash == expected_bound_params_hash;
    let auto_close = (grant_flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0;
    let rr_ok = !auto_close
        || (has_rent_recipient
            && rent_recipient_is_writable
            && rent_recipient_raw == grant_owner
            && rent_recipient_raw != grant_addr);

    let all_ok = tpl_ok
        && hash_ok
        && eligible_ok
        && not_revoked
        && caller_ok
        && not_expired
        && ready_ok
        && runs_ok
        && bp_ok
        && rr_ok;

    assert_eq!(res.is_ok(), all_ok);
    if let Ok(decision) = res {
        assert_eq!(decision.new_runs_used, runs_used + 1);
        assert_eq!(
            decision.will_auto_close,
            auto_close && max_runs > 0 && decision.new_runs_used == max_runs
        );
    }

    // Also verify `authorize_create_grant` and `authorize_grant_revoke`.
    let template_state: u8 = any();
    let state_len: u8 = any();
    let create_res = authorize_create_grant(
        template_state,
        template_cap_flags,
        grant_flags,
        state_len,
        max_runs,
        expiry_ts,
        &grant_delegate,
    );
    let create_expected_ok = template_state == TEMPLATE_STATE_FINALIZED
        && is_vault_eligible(template_cap_flags)
        && (grant_flags & !GRANT_CREATE_FLAGS_MASK) == 0
        && (state_len as usize) <= MAX_GRANT_STATE_LEN
        && expiry_ts >= 0
        && (!auto_close || max_runs > 0)
        && (is_public == (grant_delegate == [0u8; 32]));
    assert_eq!(create_res.is_ok(), create_expected_ok);

    let revoke_res = authorize_grant_revoke(caller_is_signer, &caller_addr, &grant_owner);
    assert_eq!(revoke_res.is_ok(), caller_is_signer && caller_addr == grant_owner);

    cover!(res.is_ok(), "valid grant run authorized");
    cover!(matches!(res, Ok(d) if d.will_auto_close), "auto-close triggered on final run");
    cover!(res == Err(GrantRunError::GrantRevoked), "revoked grant rejected");
    cover!(res == Err(GrantRunError::GrantExpired), "expired grant rejected");
    cover!(res == Err(GrantRunError::GrantExhausted), "exhausted grant rejected");
    cover!(create_res.is_ok(), "valid grant creation authorized");
}

/// Proves that `authorize_grant_close` NEVER allows rent theft or self-alias lamport burn:
/// - `rent_recipient == grant_pda` is ALWAYS rejected (even for `owner`);
/// - Non-owner CANNOT close unless `expiry_ts > 0 && current_unix_ts > expiry_ts`;
/// - Non-owner expiry sweep MUST direct rent strictly to `grant.owner`.
#[cfg_attr(kani, kani::proof)]
pub fn proof_grant_close_never_steals_rent() {
    let authority_is_signer: bool = any();
    let authority_addr = any_address();
    let grant_owner = any_address();
    let grant_addr = any_address();
    let rent_recipient_addr = any_address();
    let rent_recipient_is_writable: bool = any();
    let expiry_ts: i64 = any();
    let current_unix_ts: i64 = any();

    let res = authorize_grant_close(
        authority_is_signer,
        &authority_addr,
        &grant_owner,
        &grant_addr,
        &rent_recipient_addr,
        rent_recipient_is_writable,
        expiry_ts,
        current_unix_ts,
    );

    let is_owner = authority_addr == grant_owner;
    let is_self_alias = rent_recipient_addr == grant_addr;
    let is_expired = expiry_ts > 0 && current_unix_ts > expiry_ts;
    let expected_ok = authority_is_signer
        && rent_recipient_is_writable
        && !is_self_alias
        && (is_owner || (is_expired && rent_recipient_addr == grant_owner));

    assert_eq!(res.is_ok(), expected_ok);

    if res.is_ok() {
        assert!(authority_is_signer);
        assert!(rent_recipient_is_writable);
        assert_ne!(rent_recipient_addr, grant_addr);
        if !is_owner {
            assert!(expiry_ts > 0);
            assert!(current_unix_ts > expiry_ts);
            assert_eq!(rent_recipient_addr, grant_owner);
        }
    }

    cover!(res.is_ok() && is_owner, "owner closes grant");
    cover!(res.is_ok() && !is_owner, "permissionless expiry sweep refunds owner");
    cover!(is_self_alias && res == Err(GrantCloseError::InvalidRentRecipient), "self-alias rejected");
    cover!(!is_owner && is_expired && rent_recipient_addr != grant_owner && res.is_err(), "rent theft rejected");
}

/// Proves that `authorize_vault_owner_invoke` ALWAYS rejects self-reentry (`target == self`),
/// Ballista-owned vaults, non-executable targets, or non-signer owners, and that
/// `authorize_owner_invoke_account` never escalates writable or signer privileges.
#[cfg_attr(kani, kani::proof)]
pub fn proof_vault_owner_invoke_blocks_reentry_and_ballista_vault() {
    let owner_is_signer: bool = any();
    let target_program = any_address();
    let self_program_id = any_address();
    let target_is_executable: bool = any();
    let vault_owned_by_self: bool = any();

    let res = authorize_vault_owner_invoke(
        owner_is_signer,
        &target_program,
        &self_program_id,
        target_is_executable,
        vault_owned_by_self,
    );

    let expected_ok = owner_is_signer
        && target_program != self_program_id
        && target_is_executable
        && !vault_owned_by_self;
    assert_eq!(res.is_ok(), expected_ok);
    if owner_is_signer && target_program == self_program_id {
        assert_eq!(res, Err(VaultInvokeError::SelfReentryForbidden));
    }
    if owner_is_signer
        && target_program != self_program_id
        && target_is_executable
        && vault_owned_by_self
    {
        assert_eq!(res, Err(VaultInvokeError::InvalidVaultAccount));
    }

    // Account privilege ceiling for both passthrough and explicit-mask modes.
    let acct_addr = any_address();
    let vault_addr = any_address();
    let acct_is_signer: bool = any();
    let acct_is_writable: bool = any();
    let use_explicit: bool = any();
    let req_w: bool = any();
    let req_s: bool = any();
    let explicit = if use_explicit {
        Some((req_w, req_s))
    } else {
        None
    };

    let acct_res = authorize_owner_invoke_account(
        &acct_addr,
        acct_is_signer,
        acct_is_writable,
        &vault_addr,
        explicit,
    );
    let can_sign = acct_is_signer || acct_addr == vault_addr;
    match explicit {
        None => {
            assert_eq!(
                acct_res,
                Ok(CpiAccountAuth {
                    is_signer: can_sign,
                    is_writable: acct_is_writable,
                })
            );
        }
        Some((rw, rs)) => {
            if rw && !acct_is_writable {
                assert_eq!(acct_res, Err(CpiAuthError::AccountNotWritable));
            } else if rs && !can_sign {
                assert_eq!(acct_res, Err(CpiAuthError::MissingRequiredSignature));
            } else {
                assert_eq!(
                    acct_res,
                    Ok(CpiAccountAuth {
                        is_signer: rs,
                        is_writable: rw,
                    })
                );
            }
        }
    }
    if let Ok(auth) = acct_res {
        assert!(!auth.is_writable || acct_is_writable);
        assert!(!auth.is_signer || can_sign);
    }

    cover!(res == Err(VaultInvokeError::SelfReentryForbidden), "self-reentry blocked");
    cover!(res == Err(VaultInvokeError::InvalidVaultAccount), "Ballista-owned vault blocked");
    cover!(res.is_ok(), "valid owner escape invoke accepted");
}

/// Proves Strict Vault Gate soundness across all `u32` capability flag bitmasks and all
/// `ManifestFacts` combinations.
#[cfg_attr(kani, kani::proof)]
pub fn proof_strict_vault_gate_soundness() {
    let cap_flags: u32 = any();
    let gate = check_strict_vault_gate(cap_flags);
    let uses_vault_feature = (cap_flags & CAP_VAULT_FEATURE_MASK) != 0;
    let missing = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags;

    if !uses_vault_feature {
        assert_eq!(gate, Ok(()));
    } else if missing == 0 {
        assert_eq!(gate, Ok(()));
        assert_ne!(cap_flags & CAP_IMMUTABLE, 0);
        assert_ne!(cap_flags & CAP_ALL_PROGRAMS_PINNED, 0);
        assert_ne!(cap_flags & CAP_ALL_READS_PINNED, 0);
        assert_ne!(cap_flags & CAP_NO_SELF_REENTRY, 0);
        assert_ne!(cap_flags & CAP_NO_CLOCK_BRANCH, 0);
        assert_ne!(cap_flags & CAP_NO_UNSCANNED_GROUPS, 0);
    } else {
        assert_eq!(gate, Err(missing as u16));
        assert_ne!(missing as u16, 0);
    }

    // `is_vault_eligible` requires BOTH `CAP_VAULT_ELIGIBLE` and all 6 requirements.
    assert_eq!(
        is_vault_eligible(cap_flags),
        (cap_flags & CAP_VAULT_ELIGIBLE) != 0 && missing == 0
    );

    // Manifest derivation sets `CAP_VAULT_ELIGIBLE` iff all 6 booleans hold, and never emits
    // undefined bits outside `CAP_FLAGS_MASK`.
    let facts = ManifestFacts {
        all_programs_pinned: any(),
        all_reads_pinned: any(),
        all_reads_discriminated: any(),
        no_self_reentry: any(),
        no_clock_branch: any(),
        no_clock: any(),
        no_unscanned_groups: any(),
        no_signer_delegation: any(),
        no_dynamic_writable: any(),
        strict_readonly_complete: any(),
        zero_cpi: any(),
        immutable: any(),
        uses_introspection: any(),
        uses_emit: any(),
        uses_return_data: any(),
        has_batch: any(),
        has_groups: any(),
        uses_vault_signing: any(),
        uses_grant_state: any(),
        uses_dutch_bounty: any(),
        worst_case_vm_cu: any(),
        max_expanded_cpis: any(),
        max_cpi_accounts: any(),
        max_signer_slots: any(),
        max_writable_slots: any(),
        pinned_callee_count: any(),
        max_cpi_data_len: any(),
        callee_set_hash: [0; 32],
    };
    let manifest = derive_capability_manifest(facts);
    let mf = manifest.cap_flags();
    assert_eq!(mf & !CAP_FLAGS_MASK, 0);
    let all_six = facts.immutable
        && facts.all_programs_pinned
        && facts.all_reads_pinned
        && facts.no_self_reentry
        && facts.no_clock_branch
        && facts.no_unscanned_groups;
    assert_eq!((mf & CAP_VAULT_ELIGIBLE) != 0, all_six);
    assert_eq!(is_vault_eligible(mf), all_six);
    if all_six {
        assert_eq!(check_strict_vault_gate(mf), Ok(()));
    }
    assert_eq!((mf & CAP_NO_CLOCK) != 0, (mf & CAP_USES_CLOCK) == 0);
    assert_eq!(
        (mf & CAP_NO_UNSCANNED_GROUPS) != 0,
        (mf & CAP_FORWARDS_UNSCANNED_GROUP) == 0
    );
    assert_eq!(
        (mf & CAP_NO_SIGNER_DELEGATION) != 0,
        (mf & CAP_DELEGATES_SIGNER_TO_CPI) == 0
    );

    cover!(gate.is_err(), "strict vault gate rejects ineligible vault template");
    cover!(uses_vault_feature && gate.is_ok(), "strict vault gate accepts eligible vault template");
}

/// Proves template lifecycle transition soundness (`CloseTemplate` always rejects `CAP_IMMUTABLE` /
/// `TEMPLATE_FLAG_IMMUTABLE` templates) and `RunChecked` hash + capability enforcement.
#[cfg_attr(kani, kani::proof)]
pub fn proof_lifecycle_and_run_checked() {
    let state: u8 = any();
    let flags: u8 = any();
    let op = one_of(&[
        LifecycleOp::WriteChunk,
        LifecycleOp::Finalize,
        LifecycleOp::Cancel,
        LifecycleOp::Close,
    ]);
    let res = authorize_lifecycle_transition(state, flags, op);
    match op {
        LifecycleOp::WriteChunk | LifecycleOp::Finalize | LifecycleOp::Cancel => {
            if state == TEMPLATE_STATE_UPLOADING {
                assert_eq!(res, Ok(()));
            } else {
                assert_eq!(res, Err(LifecycleError::NotUploading));
            }
        }
        LifecycleOp::Close => {
            if state != TEMPLATE_STATE_FINALIZED {
                assert_eq!(res, Err(LifecycleError::NotFinalized));
            } else if (flags & TEMPLATE_FLAG_IMMUTABLE) != 0 {
                assert_eq!(res, Err(LifecycleError::Immutable));
            } else {
                assert_eq!(res, Ok(()));
            }
        }
    }

    let actual_hash = any_address();
    let expected_hash = any_address();
    let actual_caps: u32 = any();
    let required_caps: u32 = any();
    let rc = authorize_run_checked(&actual_hash, actual_caps, &expected_hash, required_caps);
    if actual_hash != expected_hash {
        assert_eq!(rc, Err(RunCheckedError::HashMismatch));
    } else if (actual_caps & required_caps) != required_caps {
        assert_eq!(rc, Err(RunCheckedError::CapabilityMismatch));
    } else {
        assert_eq!(rc, Ok(()));
    }

    cover!(res == Err(LifecycleError::Immutable), "immutable close rejected");
    cover!(rc == Ok(()), "RunChecked passes");
    cover!(rc == Err(RunCheckedError::HashMismatch), "RunChecked hash mismatch");
    cover!(rc == Err(RunCheckedError::CapabilityMismatch), "RunChecked capability mismatch");
}

/// Proves `compute_dutch_bounty` bounds, precedence, overflow-freedom, and exact Euclidean ramp
/// interpolation:
/// - Full 64-bit symbolic edge cases (`min > max`, `dur == 0`, `slot == ready`, plus explicit
///   `ready + dur` u64-overflow and `slot < ready` boundary checks, all with zero symbolic `divlu`);
/// - Ramp interpolation (`0 < elapsed < dur`) across 4 concrete-dispatched normalization-shift
///   divisor classes (`3`, `(1<<32)+1`, `1<<63`, `u64::MAX`) with exact Euclidean cross-mult.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_dutch_bounty_bounds_and_monotonicity() {
    #[inline(always)]
    fn check_exact(min_b: u64, max_b: u64, ready: u64, dur: u64, slot: u64) -> bool {
        let got = compute_dutch_bounty(min_b, max_b, ready, dur, slot).expect("min <= max");
        assert!(min_b <= got && got <= max_b);
        if slot <= ready {
            assert_eq!(got, min_b);
        } else {
            let elapsed = slot - ready;
            if elapsed >= dur {
                assert_eq!(got, max_b);
            } else {
                let delta = (got - min_b) as u128;
                let num = ((max_b - min_b) as u128) * (elapsed as u128);
                let d = dur as u128;
                let lo = delta * d;
                assert!(lo <= num);
                assert!(num - lo < d);
            }
        }
        got > min_b && got < max_b
    }

    // Part A: Full-width 64-bit edge cases whose early returns prune `mul64`/`divlu` during symex.
    let min_e: u64 = any();
    let max_e: u64 = any();
    let ready_e: u64 = any();
    let slot_e: u64 = any();

    // `dur == 0` statically returns before `mul64`/`divlu`, checking both `min > max` and `dur == 0`.
    let res_zero_dur = compute_dutch_bounty(min_e, max_e, ready_e, 0, slot_e);
    if min_e > max_e {
        assert_eq!(res_zero_dur, None);
    } else {
        assert_eq!(res_zero_dur, Some(max_e));
    }

    // `slot == ready` with a concrete nonzero power-of-2 duration checks `min > max` precedence
    // over nonzero `dur` and `slot == ready => Some(min_e)` across all 64-bit `min_e, max_e, ready_e`
    // while guaranteeing zero symbolic `divlu` clauses even if symex visits the dead ramp path.
    let res_at_ready = compute_dutch_bounty(min_e, max_e, ready_e, 1u64 << 63, ready_e);
    if min_e > max_e {
        assert_eq!(res_at_ready, None);
    } else {
        assert_eq!(res_at_ready, Some(min_e));
    }

    // Explicit `slot < ready` and `ready + dur` u64-overflow boundary checks (compile-time consts).
    assert_eq!(compute_dutch_bounty(100, 1_000, 50, 10, 49), Some(100));
    assert_eq!(
        compute_dutch_bounty(100, 1_000, u64::MAX - 5, 10, u64::MAX),
        Some(550)
    );
    assert_eq!(
        compute_dutch_bounty(100, 1_000, u64::MAX - 5, 5, u64::MAX),
        Some(1_000)
    );

    // Part B: Exactness on 1 call to `compute_dutch_bounty` across 4 concrete shift-class divisors.
    let min_b = windowed_u64(2);
    let span = windowed_u64(2);
    let ready = windowed_u64(2);
    let el = windowed_u64(2);

    let interior = if let (Some(max_b), Some(slot)) =
        (min_b.checked_add(span), ready.checked_add(el))
    {
        match any_range(0, 3) {
            0 => check_exact(min_b, max_b, ready, 3, slot),
            1 => check_exact(min_b, max_b, ready, (1u64 << 32) + 1, slot),
            2 => check_exact(min_b, max_b, ready, 1u64 << 63, slot),
            _ => check_exact(min_b, max_b, ready, u64::MAX, slot),
        }
    } else {
        false
    };

    cover!(interior, "strict interior ramp point reached");
}

/// Proves slot monotonicity (`s1 <= s2 => bounty(s1) <= bounty(s2)`) for `compute_dutch_bounty`
/// across both fast-path (`high == 0`) and wide `divlu` (`high > 0`) ramp divisions.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_dutch_bounty_monotonicity() {
    #[inline(always)]
    fn check_mono(
        min_b: u64,
        max_b: u64,
        ready: u64,
        dur: u64,
        s1: u64,
        s2: u64,
    ) -> (bool, bool) {
        let b1 = compute_dutch_bounty(min_b, max_b, ready, dur, s1).expect("min <= max");
        let b2 = compute_dutch_bounty(min_b, max_b, ready, dur, s2).expect("min <= max");
        assert!(min_b <= b1 && b1 <= b2 && b2 <= max_b);
        (b1 > min_b && b1 < max_b, b1 < b2)
    }

    let min_b = windowed_u64(2);
    let span = windowed_u64(2);
    let ready = windowed_u64(2);
    let e1 = windowed_u64(2);
    let e2 = windowed_u64(2);
    let (el1, el2) = if e1 <= e2 { (e1, e2) } else { (e2, e1) };

    let (interior, strict_mono) = if let (Some(max_b), Some(s1), Some(s2)) = (
        min_b.checked_add(span),
        ready.checked_add(el1),
        ready.checked_add(el2),
    ) {
        assert!(s1 <= s2);
        match any_range(0, 1) {
            0 => check_mono(min_b, max_b, ready, (1u64 << 32) + 1, s1, s2),
            _ => check_mono(min_b, max_b, ready, (1u64 << 62) + 12_345, s1, s2),
        }
    } else {
        (false, false)
    };

    cover!(interior, "strict interior ramp point reached");
    cover!(strict_mono, "strict monotonicity observed");
}

/// Algebraic proof for native 64-bit `mul64` and `compute_dutch_bounty`'s `divlu` wide-division
/// path: proves `mul64(a, b)` matches exact `u128` product without overflow, and proves `divlu`
/// satisfies the defining Euclidean inequality `q * dur <= span * elapsed < (q + 1) * dur`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(4))]
pub fn proof_mul64_divlu_algebraic() {
    #[inline(always)]
    fn check_divlu(span: u64, elapsed: u64, dur: u64) -> bool {
        if elapsed < dur {
            let q = compute_dutch_bounty(0, span, 0, dur, elapsed).expect("valid bounty");
            let prod = (span as u128) * (elapsed as u128);
            let qd = (q as u128) * (dur as u128);
            assert!(qd <= prod);
            assert!(prod - qd < dur as u128);
            (prod >> 64) != 0
        } else {
            false
        }
    }

    if any::<bool>() {
        // 1. `mul64` exactness across 3×3-bit = 9 symbolic bits per operand (low, mid-32, top).
        let a = windowed_u64(3);
        let b = windowed_u64(3);
        let (hi, lo) = mul64(a, b);
        let combined = ((hi as u128) << 64) | (lo as u128);
        assert_eq!(combined, (a as u128) * (b as u128));
        cover!(hi != 0, "mul64 produces nonzero high 64-bit limb");
    } else {
        // 2. `divlu` Euclidean property exercised through `compute_dutch_bounty` (`min = 0, ready = 0`),
        // dispatching 3 concrete shift-class divisors so CBMC constant-propagates shift/d1/d0.
        let span = windowed_u64(2);
        let elapsed = windowed_u64(2);
        let hit_wide = match any_range(0, 2) {
            0 => check_divlu(span, elapsed, (1u64 << 32) + 1),
            1 => check_divlu(span, elapsed, 1u64 << 63),
            _ => check_divlu(span, elapsed, u64::MAX),
        };
        cover!(hit_wide, "divlu wide-division path (high != 0) exercised");
    }
}

/// Proves pure-`match` canonical instruction decoding (`instruction_word_len`,
/// `verify_instruction_canonical`, `static_instruction_cu`) is total, panic-free, and consistent
/// across all `w0, w1, w2: u32` bit patterns (including opcodes `38..=42` and `META_GRANT_*`).
#[cfg_attr(kani, kani::proof)]
pub fn proof_canonical_decode_total_and_no_panic() {
    let w0: u32 = any();
    let w1: u32 = any();
    let w2: u32 = any();
    let pc = any_range(0, MAX_CODE_WORDS);
    let extra_len = any_range(0, MAX_CPI_DATA_LEN);

    let len_opt = instruction_word_len(w0);
    if let Some(len) = len_opt {
        assert!((1..=3).contains(&len));
    }

    let canon = verify_instruction_canonical(w0, w1, w2, pc);
    match canon {
        Ok(len) => {
            assert_eq!(len_opt, Some(len));
            assert!((1..=3).contains(&len));
        }
        Err(_) => {}
    }

    let _cu = static_instruction_cu(w0, extra_len);
    let op = (w0 & 0xFF) as u8;
    if op == OP_INVOKE_VAULT_SIGNED {
        assert_eq!(len_opt, Some(1));
        assert_eq!(static_instruction_cu(w0, extra_len), 1_800);
    } else if op == OP_DUTCH_BOUNTY {
        assert_eq!(len_opt, Some(2));
        assert_eq!(static_instruction_cu(w0, extra_len), 260);
    }

    cover!(canon.is_ok() && op >= OP_INVOKE_VAULT_SIGNED, "vault/grant opcode canonical decode");
    cover!(canon.is_err() && len_opt.is_some(), "known opcode with non-canonical bits rejected");
}

/// Proves `authorize_init_fee_config`, `authorize_program_upgrade_authority`, and
/// `validate_fee_config_params` require the active BPF Loader Upgradeable v3 `ProgramData`
/// `upgrade_authority` signature, reject re-initialization with `FeeConfigAlreadyInitialized`,
/// enforce hard-coded fee caps, reject bricking authorities (`authority == fee_config || self_id`),
/// validate `treasury`, and enforce the `FREEZE_AUTHORITY <=> authority == [0; 32]` biconditional.
#[cfg_attr(kani, kani::proof)]
pub fn proof_fee_config_init_requires_upgrade_authority_and_enforces_caps() {
    let upgrade_authority_is_signer: bool = any();
    let upgrade_authority_addr = any_address();
    let payer_is_signer: bool = any();
    let payer_is_writable: bool = any();
    let payer_addr = any_address();
    let program_data_addr = any_address();
    let expected_program_data_addr = any_address();
    let program_data_owner = if any::<bool>() {
        BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
    } else {
        any_address()
    };
    let program_data_buf: [u8; 64] = any();
    let program_data_len = any_range(0, 64);
    let program_data_bytes = &program_data_buf[..program_data_len];

    let fee_config_addr = any_address();
    let expected_fee_config_addr = any_address();
    let fee_config_is_writable: bool = any();
    let fee_config_owner = any_address();
    let fee_config_data_len: usize = if any::<bool>() { 0 } else { any() };
    let self_program_id = any_address();

    let flags: u8 = any();
    let new_authority = any_address();
    let new_treasury = any_address();
    let template_fee_lamports: u64 = any();
    let grant_fee_lamports: u64 = any();

    let pd_res = authorize_program_upgrade_authority(
        upgrade_authority_is_signer,
        &upgrade_authority_addr,
        &program_data_addr,
        &expected_program_data_addr,
        &program_data_owner,
        program_data_bytes,
    );
    let expected_pd_ok = upgrade_authority_is_signer
        && program_data_addr == expected_program_data_addr
        && program_data_owner == BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
        && program_data_len >= PROGRAM_DATA_HEADER_LEN
        && program_data_bytes[..4] == UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes()
        && program_data_bytes[12] == 1
        && program_data_bytes[13..45] == upgrade_authority_addr;
    assert_eq!(pd_res.is_ok(), expected_pd_ok);

    let param_res = validate_fee_config_params(
        flags,
        &new_authority,
        &new_treasury,
        &fee_config_addr,
        &self_program_id,
        template_fee_lamports,
        grant_fee_lamports,
    );
    let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
    let zero_auth = new_authority == [0u8; 32];
    let authority_valid =
        zero_auth || (new_authority != fee_config_addr && new_authority != self_program_id);
    let caps_ok = template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS
        && grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS;
    let treasury_valid = new_treasury != [0u8; 32]
        && new_treasury != fee_config_addr
        && new_treasury != self_program_id;
    let expected_params_ok =
        (flags & !FEE_UPDATE_FLAGS_MASK) == 0 && (freeze == zero_auth) && authority_valid && caps_ok && treasury_valid;
    assert_eq!(param_res.is_ok(), expected_params_ok);
    if (flags & !FEE_UPDATE_FLAGS_MASK) == 0 && (freeze == zero_auth) && !authority_valid {
        assert_eq!(param_res, Err(FeeConfigError::InvalidFeeAuthority));
    }

    let params = InitFeeConfigAuthParams {
        upgrade_authority_is_signer,
        upgrade_authority_addr: &upgrade_authority_addr,
        payer_is_signer,
        payer_is_writable,
        payer_addr: &payer_addr,
        program_data_addr: &program_data_addr,
        expected_program_data_addr: &expected_program_data_addr,
        program_data_owner: &program_data_owner,
        program_data_bytes,
        fee_config_addr: &fee_config_addr,
        expected_fee_config_addr: &expected_fee_config_addr,
        fee_config_is_writable,
        fee_config_owner: &fee_config_owner,
        fee_config_data_len,
        self_program_id: &self_program_id,
        flags,
        new_authority: &new_authority,
        new_treasury: &new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    };
    let res = authorize_init_fee_config(&params);

    let expected_init_ok = upgrade_authority_is_signer
        && payer_is_signer
        && payer_is_writable
        && fee_config_is_writable
        && expected_pd_ok
        && fee_config_addr == expected_fee_config_addr
        && fee_config_owner != self_program_id
        && fee_config_owner == SYSTEM_PROGRAM_ADDRESS
        && fee_config_data_len == 0
        && fee_config_addr != payer_addr
        && expected_params_ok;
    assert_eq!(res.is_ok(), expected_init_ok);

    if upgrade_authority_is_signer
        && payer_is_signer
        && payer_is_writable
        && fee_config_is_writable
        && expected_pd_ok
        && fee_config_addr == expected_fee_config_addr
        && fee_config_owner == self_program_id
    {
        assert_eq!(res, Err(FeeConfigError::FeeConfigAlreadyInitialized));
    }

    cover!(res.is_ok() && !freeze, "mutable FeeConfig init accepted");
    cover!(res.is_ok() && freeze, "genesis-frozen FeeConfig init accepted");
    cover!(
        res == Err(FeeConfigError::FeeConfigAlreadyInitialized),
        "re-init rejected as FeeConfigAlreadyInitialized"
    );
    cover!(
        param_res == Err(FeeConfigError::InvalidFeeAuthority),
        "bricking authority rejected"
    );
    cover!(res == Err(FeeConfigError::FeeExceedsCap), "over-cap init rejected");
    cover!(
        res == Err(FeeConfigError::InvalidFeeTreasury),
        "invalid treasury init rejected"
    );
}

/// Proves `authorize_update_fee_config` enforces exact authority, hard-coded caps, treasury
/// validity, bricking-authority rejection, freeze-flag biconditional, and 2-step induction proving
/// that once a config transitions to frozen (`authority == [0; 32]`), EVERY subsequent update
/// attempt with a signing caller and writable `fee_config` ALWAYS fails with `FeeConfigFrozen`.
#[cfg_attr(kani, kani::proof)]
pub fn proof_fee_config_update_caps_authority_and_freeze_irreversibility() {
    let signer_is_signer: bool = any();
    let signer_addr = any_address();
    let fee_config_is_writable: bool = any();
    let current_authority = any_address();
    let fee_config_addr = any_address();
    let self_program_id = any_address();
    let flags: u8 = any();
    let new_authority = any_address();
    let new_treasury = any_address();
    let template_fee_lamports: u64 = any();
    let grant_fee_lamports: u64 = any();

    let res1 = authorize_update_fee_config(
        signer_is_signer,
        &signer_addr,
        fee_config_is_writable,
        &current_authority,
        &fee_config_addr,
        &self_program_id,
        flags,
        &new_authority,
        &new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );

    // Freeze precedence: once frozen, signer/param checks cannot bypass `FeeConfigFrozen`.
    if signer_is_signer && fee_config_is_writable && current_authority == [0u8; 32] {
        assert_eq!(res1, Err(FeeConfigError::FeeConfigFrozen));
    }

    let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
    let zero_new_auth = new_authority == [0u8; 32];
    let expected_ok1 = signer_is_signer
        && fee_config_is_writable
        && current_authority != [0u8; 32]
        && signer_addr == current_authority
        && (flags & !FEE_UPDATE_FLAGS_MASK) == 0
        && (freeze == zero_new_auth)
        && (zero_new_auth
            || (new_authority != fee_config_addr && new_authority != self_program_id))
        && template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS
        && grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS
        && new_treasury != [0u8; 32]
        && new_treasury != fee_config_addr
        && new_treasury != self_program_id;
    assert_eq!(res1.is_ok(), expected_ok1);

    // 2-step induction: apply step 1 to a valid `FeeConfigHeader` and check step 2.
    if res1.is_ok() {
        let mut hdr = FeeConfigHeader::new(254, current_authority, [0x77; 32], 0, 0)
            .expect("baseline header is valid");
        hdr.update(
            new_authority,
            new_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        );
        assert!(FeeConfigAccount::parse(hdr.as_bytes()).is_ok());
        assert_eq!(hdr.is_frozen(), freeze);

        if freeze {
            assert_eq!(hdr.authority(), &[0u8; 32]);

            let signer2_is_signer: bool = any();
            let signer2_addr = any_address();
            let fc2_is_writable: bool = any();
            let flags2: u8 = any();
            let new_auth2 = any_address();
            let new_treasury2 = any_address();
            let tpl_fee2: u64 = any();
            let grant_fee2: u64 = any();

            // Step 2 with arbitrary signer/writability flags NEVER succeeds.
            let res2_any = authorize_update_fee_config(
                signer2_is_signer,
                &signer2_addr,
                fc2_is_writable,
                hdr.authority(),
                &fee_config_addr,
                &self_program_id,
                flags2,
                &new_auth2,
                &new_treasury2,
                tpl_fee2,
                grant_fee2,
            );
            assert!(res2_any.is_err());
            if signer2_is_signer && fc2_is_writable {
                assert_eq!(res2_any, Err(FeeConfigError::FeeConfigFrozen));
            }

            // Step 2 with any signing caller & writable account ALWAYS returns `FeeConfigFrozen`.
            let res2_signed = authorize_update_fee_config(
                true,
                &signer2_addr,
                true,
                hdr.authority(),
                &fee_config_addr,
                &self_program_id,
                flags2,
                &new_auth2,
                &new_treasury2,
                tpl_fee2,
                grant_fee2,
            );
            assert_eq!(res2_signed, Err(FeeConfigError::FeeConfigFrozen));
            cover!(true, "2-step freeze irreversibility proved");
        } else {
            assert_ne!(hdr.authority(), &[0u8; 32]);
            assert_ne!(hdr.authority(), &fee_config_addr);
            assert_ne!(hdr.authority(), &self_program_id);
            cover!(true, "live mutable FeeConfig update accepted");
        }
    }

    cover!(
        res1 == Err(FeeConfigError::FeeConfigFrozen),
        "frozen config update rejected"
    );
    cover!(
        res1 == Err(FeeConfigError::InvalidFeeAuthority),
        "wrong or bricking authority rejected"
    );
    cover!(
        res1 == Err(FeeConfigError::FeeExceedsCap),
        "over-cap update rejected"
    );
}

fn check_authorize_creation_fee_invariants(
    state: FeeConfigAccountState,
    kind: FeeKind,
    payer_addr: &[u8; 32],
    payer_is_writable: bool,
    fee_config_addr: &[u8; 32],
    self_program_id: &[u8; 32],
    template_addr: &[u8; 32],
    grant_addr: &[u8; 32],
    vault_addr: &[u8; 32],
    has_treasury: bool,
    tr_addr: &[u8; 32],
    tr_owner: &[u8; 32],
    tr_is_writable: bool,
) -> Result<FeePaymentDecision, FeeConfigError> {
    let tr_opt = if has_treasury {
        Some(TreasuryAccountInfo {
            addr: tr_addr,
            owner: tr_owner,
            is_writable: tr_is_writable,
        })
    } else {
        None
    };
    let dec = match kind {
        FeeKind::Template => authorize_creation_fee(
            state,
            FeeKind::Template,
            payer_addr,
            payer_is_writable,
            fee_config_addr,
            self_program_id,
            &[template_addr],
            tr_opt,
        ),
        FeeKind::Grant => authorize_creation_fee(
            state,
            FeeKind::Grant,
            payer_addr,
            payer_is_writable,
            fee_config_addr,
            self_program_id,
            &[template_addr, grant_addr, vault_addr],
            tr_opt,
        ),
    };

    match state {
        FeeConfigAccountState::Uninitialized => {
            assert_eq!(
                dec,
                Ok(FeePaymentDecision {
                    lamports: 0,
                    should_transfer: false,
                })
            );
        }
        FeeConfigAccountState::Initialized {
            treasury: cfg_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        } => {
            let (fee, max_cap) = match kind {
                FeeKind::Template => (template_fee_lamports, MAX_TEMPLATE_FEE_LAMPORTS),
                FeeKind::Grant => (grant_fee_lamports, MAX_GRANT_FEE_LAMPORTS),
            };
            if fee > max_cap {
                assert_eq!(dec, Err(FeeConfigError::FeeExceedsCap));
            } else if fee == 0 {
                assert_eq!(
                    dec,
                    Ok(FeePaymentDecision {
                        lamports: 0,
                        should_transfer: false,
                    })
                );
            } else {
                let forbidden_hit = match kind {
                    FeeKind::Template => eq_bytes32(tr_addr, template_addr),
                    FeeKind::Grant => {
                        eq_bytes32(tr_addr, template_addr)
                            || eq_bytes32(tr_addr, grant_addr)
                            || eq_bytes32(tr_addr, vault_addr)
                    }
                };
                let self_pay = eq_bytes32(tr_addr, payer_addr);
                let treasury_ok = has_treasury
                    && eq_bytes32(tr_addr, &cfg_treasury)
                    && tr_is_writable
                    && !eq_bytes32(tr_addr, &[0u8; 32])
                    && !eq_bytes32(tr_addr, fee_config_addr)
                    && !eq_bytes32(tr_addr, self_program_id)
                    && !eq_bytes32(tr_owner, self_program_id)
                    && !forbidden_hit;
                let expected_ok = treasury_ok && (self_pay || payer_is_writable);
                assert_eq!(dec.is_ok(), expected_ok);

                if treasury_ok && !self_pay && !payer_is_writable {
                    assert_eq!(dec, Err(FeeConfigError::AccountNotWritable));
                }

                if let Ok(d) = dec {
                    // Zero-bypass & hard-cap upper bound.
                    assert_eq!(d.lamports, fee);
                    assert!(d.lamports > 0);
                    assert!(d.lamports <= max_cap);
                    assert_eq!(d.should_transfer, !self_pay);
                    if d.should_transfer {
                        assert!(payer_is_writable);
                    }
                    assert!(tr_is_writable);
                    assert!(eq_bytes32(tr_addr, &cfg_treasury));
                    assert!(!eq_bytes32(tr_addr, &[0u8; 32]));
                    assert!(!eq_bytes32(tr_addr, fee_config_addr));
                    assert!(!eq_bytes32(tr_addr, self_program_id));
                    assert!(!eq_bytes32(tr_owner, self_program_id));
                    assert!(!forbidden_hit);
                }
            }
        }
    }
    dec
}

/// Proves fail-closed `resolve_fee_config_state` across arbitrary raw `0..=96 B` account bytes
/// and unconstrained symbolic PDA/owner/self-program addresses (`INV-FEE-02`).
#[cfg_attr(kani, kani::proof)]
pub fn proof_resolve_fee_config_state_fail_closed() {
    let raw_bytes: [u8; 96] = any();
    let raw_len = any_range(0, 96);
    let fee_config_data = &raw_bytes[..raw_len];

    let fee_config_addr = any_address();
    let expected_fee_config_addr = any_address();
    let expected_bump: u8 = any();
    let fee_config_owner = any_address();
    let self_program_id = any_address();

    let resolved = resolve_fee_config_state(
        &fee_config_addr,
        &expected_fee_config_addr,
        expected_bump,
        &fee_config_owner,
        &self_program_id,
        fee_config_data,
    );

    if fee_config_addr != expected_fee_config_addr {
        assert_eq!(resolved, Err(FeeConfigError::InvalidFeeConfig));
    } else if fee_config_owner == SYSTEM_PROGRAM_ADDRESS {
        if raw_len == 0 {
            assert_eq!(resolved, Ok(FeeConfigAccountState::Uninitialized));
        } else {
            assert_eq!(resolved, Err(FeeConfigError::InvalidFeeConfig));
        }
    } else if fee_config_owner != self_program_id {
        assert_eq!(resolved, Err(FeeConfigError::InvalidFeeConfig));
    } else if let Ok(FeeConfigAccountState::Initialized {
        treasury,
        template_fee_lamports,
        grant_fee_lamports,
    }) = resolved
    {
        assert_eq!(raw_len, FEE_CONFIG_ACCOUNT_LEN);
        assert_eq!(raw_bytes[2], expected_bump);
        assert_ne!(treasury, [0u8; 32]);
        assert_ne!(treasury, fee_config_addr);
        assert_ne!(treasury, self_program_id);
        assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
    }

    cover!(
        resolved == Ok(FeeConfigAccountState::Uninitialized),
        "empty System-owned PDA resolves Uninitialized"
    );
    cover!(
        matches!(resolved, Ok(FeeConfigAccountState::Initialized { .. })),
        "valid Ballista-owned FeeConfig resolves Initialized"
    );
    cover!(
        resolved == Err(FeeConfigError::InvalidFeeConfig),
        "malformed or wrong-PDA FeeConfig fails closed"
    );
}

/// Proves zero-bypass, cap-bounded, fully anti-aliased `authorize_creation_fee` across symbolic
/// `FeeConfigAccountState`, `payer`, `template`, `grant`, `vault`, `fee_config`, `treasury`, and
/// `self_program_id` addresses (including `payer_is_writable` enforcement).
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_creation_fee_zero_bypass_and_treasury_aliasing() {
    let fee_config_addr = any_address();
    let self_program_id = any_address();

    let payer_addr = any_address();
    let payer_is_writable: bool = any();
    let template_addr = any_address();
    let grant_addr = any_address();
    let vault_addr = any_address();
    let has_treasury: bool = any();
    let tr_addr = any_address();
    let tr_owner = any_address();
    let tr_is_writable: bool = any();
    let kind = one_of(&[FeeKind::Template, FeeKind::Grant]);

    let direct_state = if any::<bool>() {
        FeeConfigAccountState::Uninitialized
    } else {
        FeeConfigAccountState::Initialized {
            treasury: any_address(),
            template_fee_lamports: any(),
            grant_fee_lamports: any(),
        }
    };
    let dec = check_authorize_creation_fee_invariants(
        direct_state,
        kind,
        &payer_addr,
        payer_is_writable,
        &fee_config_addr,
        &self_program_id,
        &template_addr,
        &grant_addr,
        &vault_addr,
        has_treasury,
        &tr_addr,
        &tr_owner,
        tr_is_writable,
    );

    cover!(
        matches!(dec, Ok(FeePaymentDecision { lamports, should_transfer: true }) if lamports > 0),
        "normal creation fee transfer authorized"
    );
    cover!(
        matches!(dec, Ok(FeePaymentDecision { lamports, should_transfer: false }) if lamports > 0),
        "self-payment skips transfer CPI"
    );
    cover!(
        dec == Err(FeeConfigError::AccountNotWritable),
        "readonly treasury or payer rejected"
    );
    cover!(
        dec == Err(FeeConfigError::InvalidFeeTreasury),
        "aliased or invalid treasury rejected"
    );
    cover!(
        dec == Err(FeeConfigError::FeeExceedsCap),
        "over-cap state rejected by defense-in-depth cap check"
    );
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
    fn mirror_strict_ro_and_template_block_aliased_writable_cpi() {
        // Exhaustive alias & writability matrix on 4 slots + template.
        let keys = [[0x01; 32], [0x02; 32], [0x03; 32], [0x04; 32], [0x05; 32]];
        for mask in 0u64..16 {
            for tpl_idx in 0..keys.len() {
                for meta_idx in 0..keys.len() {
                    for is_w in [false, true] {
                        let addrs = [keys[0], keys[1], keys[2], keys[3]];
                        let got = check_writable_cpi_target_masked(
                            &keys[meta_idx],
                            is_w,
                            Some(&keys[tpl_idx]),
                            mask,
                            |i| addrs.get(i),
                        );
                        let ro_hit = (0..4).any(|i| ((mask >> i) & 1) != 0 && keys[meta_idx] == addrs[i]);
                        let expected = !is_w || (meta_idx != tpl_idx && !ro_hit);
                        assert_eq!(got, expected);
                    }
                }
            }
        }
        run_many(0x1001, 2_000, proof_strict_ro_and_template_block_aliased_writable_cpi);
    }

    #[test]
    fn mirror_vault_cpi_blocks_grant_and_template_write_aliasing() {
        let tpl = [0xA1; 32];
        let grant = [0xB2; 32];
        let ro = [0xC3; 32];
        let ok = [0xD4; 32];
        // Direct aliasing checks: writable alias to grant/tpl/ro ALWAYS rejected (kills VM-01 & VM-02).
        for bad in [&tpl, &grant, &ro] {
            assert_eq!(
                authorize_vault_cpi(&[(&ok, true), (bad, true)], Some(&tpl), Some(&grant), &[&ro]),
                Err(CpiAuthError::StrictReadonlyViolation)
            );
            assert_eq!(
                authorize_vault_cpi(&[(bad, false)], Some(&tpl), Some(&grant), &[&ro]),
                Ok(())
            );
            assert!(!check_writable_vault_cpi_target_masked(
                bad,
                true,
                Some(&tpl),
                Some(&grant),
                1,
                |idx| (idx == 0).then_some(&ro),
            ));
        }
        run_many(0x2002, 2_000, proof_vault_cpi_blocks_grant_and_template_write_aliasing);
    }

    #[test]
    fn mirror_vault_cpi_signer_only_active_vault() {
        // Exhaustive over all 256 constraint_flags × 64 relevant record_flags × allow_vault_signer.
        for cflags in 0u8..=u8::MAX {
            for is_row in [false, true] {
                let ok = check_account_constraint_flags(cflags, is_row);
                if (cflags & ACCOUNT_VAULT_SIGNER) != 0 && is_row {
                    assert!(!ok);
                }
                if (cflags & (ACCOUNT_VAULT_SIGNER | ACCOUNT_SIGNER))
                    == (ACCOUNT_VAULT_SIGNER | ACCOUNT_SIGNER)
                {
                    assert!(!ok);
                }
            }
            for rflags in [
                0u8,
                ACCOUNT_SIGNER,
                ACCOUNT_WRITABLE,
                ACCOUNT_DYNAMIC_WRITABLE,
                ACCOUNT_VAULT_SIGNER,
                ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE,
                ACCOUNT_VAULT_SIGNER | ACCOUNT_SIGNER,
                ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE,
                0x80,
            ] {
                for allow_vs in [false, true] {
                    let s = authorize_cpi_account_flags_static_ex(cflags, rflags, allow_vs);
                    let d = authorize_cpi_account_flags_ex(cflags, rflags, true, allow_vs);
                    assert_eq!(s, d.is_ok());
                    if (rflags & ACCOUNT_VAULT_SIGNER) != 0 && !allow_vs {
                        assert!(!s);
                    }
                }
            }
        }
        // Explicit active-vault mismatch check (kills CUST-02 deterministically).
        let vault_a = [0xAA; 32];
        let vault_b = [0xBB; 32];
        assert_eq!(
            authorize_vault_cpi_signer(&vault_a, ACCOUNT_VAULT_SIGNER, Some(&vault_a)),
            Ok(())
        );
        assert_eq!(
            authorize_vault_cpi_signer(&vault_b, ACCOUNT_VAULT_SIGNER, Some(&vault_a)),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        assert_eq!(
            authorize_vault_cpi_signer(&vault_a, ACCOUNT_VAULT_SIGNER, None),
            Err(CpiAuthError::PrivilegeEscalation)
        );
        run_many(0x3003, 2_000, proof_vault_cpi_signer_only_active_vault);
    }

    #[test]
    fn mirror_grant_run_authorization() {
        // Deterministic baseline + single-field mutations (kills CUST-05 & CUST-06).
        let tpl = [0x11; 32];
        let hash = [0x22; 32];
        let owner = [0x33; 32];
        let grant = [0x44; 32];
        let delegate = [0x55; 32];
        let bp_hash = EMPTY_BOUND_PARAMS_HASH;
        let eligible_caps = CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS;
        let base = GrantRunAuthParams {
            template_addr: &tpl,
            grant_policy_template: &tpl,
            template_payload_hash: &hash,
            grant_template_payload_hash: &hash,
            template_cap_flags: eligible_caps,
            grant_flags: 0,
            grant_owner: &owner,
            grant_addr: &grant,
            grant_delegate: &delegate,
            caller_addr: &delegate,
            caller_is_signer: true,
            expiry_ts: 1_700_000_000,
            current_unix_ts: 1_699_000_000,
            ready_slot: 100,
            current_slot: 100,
            max_runs: 5,
            runs_used: 0,
            expected_bound_params_hash: &bp_hash,
            actual_bound_params_hash: &bp_hash,
            rent_recipient_addr: Some(&owner),
            rent_recipient_is_writable: true,
        };
        assert_eq!(
            authorize_grant_run(&base),
            Ok(GrantRunDecision {
                new_runs_used: 1,
                will_auto_close: false,
            })
        );
        let mut revoked = base;
        revoked.grant_flags = GRANT_FLAG_REVOKED;
        assert_eq!(authorize_grant_run(&revoked), Err(GrantRunError::GrantRevoked));
        let mut not_eligible = base;
        not_eligible.template_cap_flags = CAP_VAULT_ELIGIBLE_REQUIREMENTS;
        assert_eq!(
            authorize_grant_run(&not_eligible),
            Err(GrantRunError::TemplateNotVaultEligible)
        );
        let mut missing_req = base;
        missing_req.template_cap_flags = eligible_caps & !CAP_IMMUTABLE;
        assert_eq!(
            authorize_grant_run(&missing_req),
            Err(GrantRunError::TemplateNotVaultEligible)
        );
        run_many(0x4004, 3_000, proof_grant_run_authorization);
    }

    #[test]
    fn mirror_grant_close_never_steals_rent() {
        let owner = [0x11; 32];
        let grant = [0x22; 32];
        let sweeper = [0x33; 32];
        // Self-alias rent_recipient == grant_pda MUST fail even for owner (kills CUST-07).
        assert_eq!(
            authorize_grant_close(true, &owner, &owner, &grant, &grant, true, 0, 100),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        assert_eq!(
            authorize_grant_close(true, &owner, &owner, &grant, &owner, true, 0, 100),
            Ok(())
        );
        // Non-owner cannot steal rent to sweeper after expiry.
        assert_eq!(
            authorize_grant_close(true, &sweeper, &owner, &grant, &sweeper, true, 50, 100),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        run_many(0x5005, 3_000, proof_grant_close_never_steals_rent);
    }

    #[test]
    fn mirror_vault_owner_invoke_blocks_reentry_and_ballista_vault() {
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let target = [0x55; 32];
        assert_eq!(authorize_vault_owner_invoke(true, &target, &self_id, true, false), Ok(()));
        // Self-reentry and Ballista-owned vault rejected (kills CUST-03 & CUST-04).
        assert_eq!(
            authorize_vault_owner_invoke(true, &self_id, &self_id, true, false),
            Err(VaultInvokeError::SelfReentryForbidden)
        );
        assert_eq!(
            authorize_vault_owner_invoke(true, &target, &self_id, true, true),
            Err(VaultInvokeError::InvalidVaultAccount)
        );
        run_many(0x6006, 2_000, proof_vault_owner_invoke_blocks_reentry_and_ballista_vault);
    }

    #[test]
    fn mirror_strict_vault_gate_soundness() {
        // Exhaustive check over every subset of the 6 requirement bits × every non-empty feature mask.
        let req_bits = [
            CAP_IMMUTABLE,
            CAP_ALL_PROGRAMS_PINNED,
            CAP_ALL_READS_PINNED,
            CAP_NO_SELF_REENTRY,
            CAP_NO_CLOCK_BRANCH,
            CAP_NO_UNSCANNED_GROUPS,
        ];
        for feat_bits in 0u32..8 {
            let feat = (feat_bits << 24) & CAP_VAULT_FEATURE_MASK;
            for req_idx in 0u32..64 {
                let mut caps = feat;
                for (b, &bit) in req_bits.iter().enumerate() {
                    if (req_idx & (1 << b)) != 0 {
                        caps |= bit;
                    }
                }
                let gate = check_strict_vault_gate(caps);
                if feat == 0 || req_idx == 63 {
                    assert_eq!(gate, Ok(()));
                } else {
                    assert_eq!(gate, Err((CAP_VAULT_ELIGIBLE_REQUIREMENTS & !caps) as u16));
                }
            }
        }
        run_many(0x7007, 2_000, proof_strict_vault_gate_soundness);
    }

    #[test]
    fn mirror_lifecycle_and_run_checked() {
        // Exhaustive over states 0..=3, flags 0..=3, all 4 ops.
        for state in 0u8..=3 {
            for flags in 0u8..=3 {
                for op in [
                    LifecycleOp::WriteChunk,
                    LifecycleOp::Finalize,
                    LifecycleOp::Cancel,
                    LifecycleOp::Close,
                ] {
                    let res = authorize_lifecycle_transition(state, flags, op);
                    if op == LifecycleOp::Close
                        && state == TEMPLATE_STATE_FINALIZED
                        && (flags & TEMPLATE_FLAG_IMMUTABLE) != 0
                    {
                        assert_eq!(res, Err(LifecycleError::Immutable));
                    }
                }
            }
        }
        run_many(0x8008, 2_000, proof_lifecycle_and_run_checked);
    }

    #[test]
    fn mirror_dutch_bounty_bounds_and_monotonicity() {
        // Full 64-bit random + extreme-boundary verification against u128 reference.
        sym::seed(0x9009);
        for _ in 0..10_000 {
            let a: u64 = any();
            let b: u64 = any();
            let ready: u64 = any();
            let dur: u64 = any();
            let s1: u64 = any();
            let s2: u64 = any();
            let (slot1, slot2) = if s1 <= s2 { (s1, s2) } else { (s2, s1) };
            let r1 = compute_dutch_bounty(a, b, ready, dur, slot1);
            let r2 = compute_dutch_bounty(a, b, ready, dur, slot2);
            if a > b {
                assert_eq!(r1, None);
                assert_eq!(r2, None);
            } else {
                let v1 = r1.unwrap();
                let v2 = r2.unwrap();
                assert!(a <= v1 && v1 <= v2 && v2 <= b);
            }
        }
        run_many(0x9109, 2_000, proof_dutch_bounty_bounds_and_monotonicity);
        run_many(0x9209, 2_000, proof_dutch_bounty_monotonicity);
    }

    #[test]
    fn mirror_mul64_divlu_algebraic() {
        // Extreme 64-bit values directly hitting `mul64` and `divlu`.
        let edges = [
            0u64,
            1,
            2,
            3,
            (1 << 32) - 1,
            1 << 32,
            (1 << 32) + 1,
            (1 << 63) - 1,
            1 << 63,
            u64::MAX - 1,
            u64::MAX,
        ];
        for &a in &edges {
            for &b in &edges {
                let (hi, lo) = mul64(a, b);
                assert_eq!(((hi as u128) << 64) | (lo as u128), (a as u128) * (b as u128));
            }
        }
        // Extreme divlu normalization cases.
        for &dur in &[3u64, (1 << 32) - 1, (1 << 32) + 1, (1 << 63), u64::MAX] {
            for &span in &[u64::MAX, (1 << 63) + 7, (1 << 48) - 1] {
                let elapsed = dur - 1;
                let got = compute_dutch_bounty(0, span, 0, dur, elapsed).unwrap();
                let expected = ((span as u128 * elapsed as u128) / dur as u128) as u64;
                assert_eq!(got, expected);
            }
        }
        run_many(0xA00A, 2_000, proof_mul64_divlu_algebraic);
    }

    #[test]
    fn mirror_canonical_decode_total_and_no_panic() {
        // Sweep every opcode 0..=255 with representative w1/w2 patterns.
        for op in 0u8..=u8::MAX {
            for f1 in [0u8, 1, 8, 14, 15, 0x40, 0x80, 0xFF] {
                let w0 = pack_b4(op, f1, 0, 0);
                let len = instruction_word_len(w0);
                let canon = verify_instruction_canonical(w0, 0, 0, 0);
                if let Ok(n) = canon {
                    assert_eq!(len, Some(n));
                }
                let _ = static_instruction_cu(w0, 64);
            }
        }
        run_many(0xB00B, 3_000, proof_canonical_decode_total_and_no_panic);
    }

    #[test]
    fn mirror_fee_config_init_requires_upgrade_authority_and_enforces_caps() {
        let upg = [0x11; 32];
        let payer = [0x22; 32];
        let pd_addr = [0x33; 32];
        let fc_addr = [0x44; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let new_auth = [0x55; 32];
        let treasury = [0x66; 32];

        let mut pd = [0u8; PROGRAM_DATA_HEADER_LEN];
        pd[..4].copy_from_slice(&UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes());
        pd[12] = 1;
        pd[13..45].copy_from_slice(&upg);

        let base = InitFeeConfigAuthParams {
            upgrade_authority_is_signer: true,
            upgrade_authority_addr: &upg,
            payer_is_signer: true,
            payer_is_writable: true,
            payer_addr: &payer,
            program_data_addr: &pd_addr,
            expected_program_data_addr: &pd_addr,
            program_data_owner: &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            program_data_bytes: &pd,
            fee_config_addr: &fc_addr,
            expected_fee_config_addr: &fc_addr,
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
        assert_eq!(authorize_init_fee_config(&base), Ok(()));

        // Re-init returns FeeConfigAlreadyInitialized.
        let mut reinit = base;
        reinit.fee_config_owner = &self_id;
        assert_eq!(
            authorize_init_fee_config(&reinit),
            Err(FeeConfigError::FeeConfigAlreadyInitialized)
        );

        // Refinement B: bricking authority (`fee_config` or `self_program_id`) rejected.
        let mut auth_is_fc = base;
        auth_is_fc.new_authority = &fc_addr;
        assert_eq!(
            authorize_init_fee_config(&auth_is_fc),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        let mut auth_is_self = base;
        auth_is_self.new_authority = &self_id;
        assert_eq!(
            authorize_init_fee_config(&auth_is_self),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // Genesis freeze succeeds.
        let mut frozen = base;
        frozen.flags = FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
        frozen.new_authority = &[0u8; 32];
        assert_eq!(authorize_init_fee_config(&frozen), Ok(()));

        // Immutable ProgramData (`Option::None` tag == 0) rejected.
        let mut pd_none = pd;
        pd_none[12] = 0;
        let mut bad_pd = base;
        bad_pd.program_data_bytes = &pd_none;
        assert_eq!(
            authorize_init_fee_config(&bad_pd),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // Wrong ProgramData owner rejected (kills FEE-05 deterministically).
        let fake_loader = [0xEE; 32];
        let mut bad_owner = base;
        bad_owner.program_data_owner = &fake_loader;
        assert_eq!(
            authorize_init_fee_config(&bad_owner),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // Over-cap fees rejected for BOTH template and grant (kills FEE-03 & FEE-04).
        let mut over = base;
        over.template_fee_lamports = MAX_TEMPLATE_FEE_LAMPORTS + 1;
        assert_eq!(
            authorize_init_fee_config(&over),
            Err(FeeConfigError::FeeExceedsCap)
        );
        let mut over_grant = base;
        over_grant.grant_fee_lamports = MAX_GRANT_FEE_LAMPORTS + 1;
        assert_eq!(
            authorize_init_fee_config(&over_grant),
            Err(FeeConfigError::FeeExceedsCap)
        );

        run_many(
            0xF001,
            3_000,
            proof_fee_config_init_requires_upgrade_authority_and_enforces_caps,
        );
    }

    #[test]
    fn mirror_fee_config_update_caps_authority_and_freeze_irreversibility() {
        let auth = [0x11; 32];
        let next_auth = [0x22; 32];
        let fc_addr = [0x44; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let treasury = [0x66; 32];

        // Live rotation up to exact protocol caps succeeds.
        assert_eq!(
            authorize_update_fee_config(
                true,
                &auth,
                true,
                &auth,
                &fc_addr,
                &self_id,
                0,
                &next_auth,
                &treasury,
                MAX_TEMPLATE_FEE_LAMPORTS,
                MAX_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );

        // Refinement B: bricking new_authority rejected.
        assert_eq!(
            authorize_update_fee_config(
                true,
                &auth,
                true,
                &auth,
                &fc_addr,
                &self_id,
                0,
                &fc_addr,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            authorize_update_fee_config(
                true,
                &auth,
                true,
                &auth,
                &fc_addr,
                &self_id,
                0,
                &self_id,
                &treasury,
                0,
                0,
            ),
            Err(FeeConfigError::InvalidFeeAuthority)
        );

        // 2-step freeze induction: step 1 freezes, step 2 ALWAYS returns FeeConfigFrozen.
        assert_eq!(
            authorize_update_fee_config(
                true,
                &auth,
                true,
                &auth,
                &fc_addr,
                &self_id,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &[0u8; 32],
                &treasury,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        for caller in [&auth, &next_auth, &[0u8; 32]] {
            assert_eq!(
                authorize_update_fee_config(
                    true,
                    caller,
                    true,
                    &[0u8; 32],
                    &fc_addr,
                    &self_id,
                    0,
                    &next_auth,
                    &treasury,
                    0,
                    0,
                ),
                Err(FeeConfigError::FeeConfigFrozen)
            );
        }

        run_many(
            0xF002,
            3_000,
            proof_fee_config_update_caps_authority_and_freeze_irreversibility,
        );
    }

    #[test]
    fn mirror_creation_fee_zero_bypass_and_treasury_aliasing() {
        let fc_addr = [0x11; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        let auth = [0x22; 32];
        let treasury = [0x33; 32];
        let payer = [0x44; 32];
        let tpl = [0x55; 32];
        let grant = [0x66; 32];
        let vault = [0x77; 32];
        let bump = 253u8;

        // Uninitialized -> 0 fee.
        let uninit = resolve_fee_config_state(
            &fc_addr,
            &fc_addr,
            bump,
            &SYSTEM_PROGRAM_ADDRESS,
            &self_id,
            &[],
        )
        .unwrap();
        assert_eq!(uninit, FeeConfigAccountState::Uninitialized);
        assert_eq!(
            authorize_creation_fee(uninit, FeeKind::Template, &payer, false, &fc_addr, &self_id, &[&tpl], None),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );

        // Initialized valid header -> resolves and enforces transfer / self-pay / aliasing / Refinement C.
        let hdr = FeeConfigHeader::new(
            bump,
            auth,
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let state = resolve_fee_config_state(
            &fc_addr,
            &fc_addr,
            bump,
            &self_id,
            &self_id,
            hdr.as_bytes(),
        )
        .unwrap();
        let tr_info = TreasuryAccountInfo {
            addr: &treasury,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            is_writable: true,
        };
        assert_eq!(
            authorize_creation_fee(
                state,
                FeeKind::Template,
                &payer,
                true,
                &fc_addr,
                &self_id,
                &[&tpl],
                Some(tr_info),
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: true,
            })
        );
        // Refinement C: non-writable payer rejected when should_transfer == true.
        assert_eq!(
            authorize_creation_fee(
                state,
                FeeKind::Grant,
                &payer,
                false,
                &fc_addr,
                &self_id,
                &[&tpl, &grant, &vault],
                Some(tr_info),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );
        // Self-payment skips transfer CPI even when payer_is_writable == false.
        assert_eq!(
            authorize_creation_fee(
                state,
                FeeKind::Grant,
                &treasury,
                false,
                &fc_addr,
                &self_id,
                &[&tpl, &grant, &vault],
                Some(tr_info),
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_GRANT_FEE_LAMPORTS,
                should_transfer: false,
            })
        );
        // Aliased template/grant/vault treasury rejected.
        for bad_alias in [tpl, grant, vault] {
            let bad_state = FeeConfigAccountState::Initialized {
                treasury: bad_alias,
                template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
            };
            assert_eq!(
                authorize_creation_fee(
                    bad_state,
                    FeeKind::Grant,
                    &payer,
                    true,
                    &fc_addr,
                    &self_id,
                    &[&tpl, &grant, &vault],
                    Some(TreasuryAccountInfo {
                        addr: &bad_alias,
                        owner: &SYSTEM_PROGRAM_ADDRESS,
                        is_writable: true,
                    }),
                ),
                Err(FeeConfigError::InvalidFeeTreasury)
            );
        }

        // Corrupted Ballista-owned or non-empty System-owned FeeConfig fails closed (kills FEE-02).
        assert_eq!(
            resolve_fee_config_state(
                &fc_addr,
                &fc_addr,
                bump,
                &SYSTEM_PROGRAM_ADDRESS,
                &self_id,
                &[0u8; 1],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );
        assert_eq!(
            resolve_fee_config_state(
                &fc_addr,
                &fc_addr,
                bump,
                &self_id,
                &self_id,
                &[0u8; FEE_CONFIG_ACCOUNT_LEN],
            ),
            Err(FeeConfigError::InvalidFeeConfig)
        );

        run_many(0xF003, 3_000, proof_resolve_fee_config_state_fail_closed);
        run_many(
            0xF004,
            3_000,
            proof_creation_fee_zero_bypass_and_treasury_aliasing,
        );
    }
}
