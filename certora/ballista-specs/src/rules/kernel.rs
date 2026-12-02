//! Certora CVLR rules for `ballista_common::kernel` (`#![forbid(unsafe_code)]`).
//!
//! Every rule models **arbitrary symbolic `Address` equality** via `nondet_pubkey()` so aliased
//! accounts (`template_pda`, `grant_pda`, `vault_pda`, `owner`, `rent_recipient`, `strict_ro`
//! slots, and CPI metas) are fully explored. All helper return structs use whole `u64` words to
//! prevent sub-word stack-cell reconstruction loss in the Certora SBF front end.

use ballista_common::instruction::{FEE_UPDATE_FLAGS_MASK, FEE_UPDATE_FLAG_FREEZE_AUTHORITY};
use ballista_common::kernel::*;
use ballista_common::template::*;
use cvlr::prelude::*;
use cvlr_pinocchio::{nondet_bytes, nondet_slice};

use super::util::{is_zero_pubkey, nondet_pubkey, pick, pubkey_eq, slice32_eq_pubkey};

// ------------------------------------------------------------------------------------------------
// 1. Template Lifecycle & RunChecked
// ------------------------------------------------------------------------------------------------

#[repr(C)]
struct LifecycleSummary {
    ok: u64,
    is_immutable_err: u64,
    state: u64,
    flags: u64,
    op_tag: u64,
}

fn eval_lifecycle() -> LifecycleSummary {
    let state: u8 = nondet();
    let flags: u8 = nondet();
    let op_tag: u64 = pick!(0, 1, 2, 3);
    let op = match op_tag {
        0 => LifecycleOp::WriteChunk,
        1 => LifecycleOp::Finalize,
        2 => LifecycleOp::Cancel,
        _ => LifecycleOp::Close,
    };
    let res = authorize_lifecycle_transition(state, flags, op);
    LifecycleSummary {
        ok: u64::from(res.is_ok()),
        is_immutable_err: u64::from(matches!(res, Err(LifecycleError::Immutable))),
        state: u64::from(state),
        flags: u64::from(flags),
        op_tag,
    }
}

/// `CloseTemplate` ALWAYS rejects `TEMPLATE_FLAG_IMMUTABLE` and non-finalized templates;
/// upload operations (`WriteChunk`, `Finalize`, `Cancel`) succeed iff `state == UPLOADING`.
#[rule]
pub fn rule_kernel_lifecycle_immutability() {
    let s = eval_lifecycle();
    clog!(s.ok, s.state, s.flags, s.op_tag);
    if s.op_tag == 3 {
        let finalized = s.state == TEMPLATE_STATE_FINALIZED as u64;
        let immutable = (s.flags & TEMPLATE_FLAG_IMMUTABLE as u64) != 0;
        if s.ok != 0 {
            cvlr_assert!(finalized);
            cvlr_assert!(!immutable);
        } else if finalized && immutable {
            cvlr_assert!(s.is_immutable_err != 0);
        }
    } else {
        let uploading = s.state == TEMPLATE_STATE_UPLOADING as u64;
        cvlr_assert!((s.ok != 0) == uploading);
    }
}

#[rule]
pub fn rule_kernel_lifecycle_reaches_immutable_refusal() {
    let s = eval_lifecycle();
    cvlr_satisfy!(s.op_tag == 3 && s.is_immutable_err != 0);
}

/// Twin (MUST FAIL): claims finalized immutable templates can be closed.
#[rule]
pub fn rule_kernel_lifecycle_twin_allows_closing_immutable() {
    let s = eval_lifecycle();
    let finalized = s.state == TEMPLATE_STATE_FINALIZED as u64;
    let immutable = (s.flags & TEMPLATE_FLAG_IMMUTABLE as u64) != 0;
    if s.op_tag == 3 && finalized && immutable {
        cvlr_assert!(s.ok != 0);
    }
}

/// `authorize_run_checked` enforces exact payload hash equality BEFORE capability mask inclusion.
#[rule]
pub fn rule_kernel_run_checked_hash_and_caps() {
    let actual_hash = nondet_pubkey();
    let expected_hash = nondet_pubkey();
    let actual_caps: u32 = nondet();
    let required_caps: u32 = nondet();
    let hash_eq = pubkey_eq(&actual_hash, &expected_hash);
    let caps_ok = (actual_caps & required_caps) == required_caps;

    match authorize_run_checked(&actual_hash, actual_caps, &expected_hash, required_caps) {
        Ok(()) => {
            cvlr_assert!(hash_eq);
            cvlr_assert!(caps_ok);
        }
        Err(RunCheckedError::HashMismatch) => {
            cvlr_assert!(!hash_eq);
        }
        Err(RunCheckedError::CapabilityMismatch) => {
            cvlr_assert!(hash_eq);
            cvlr_assert!(!caps_ok);
        }
    }
}

#[rule]
pub fn rule_kernel_run_checked_reaches_acceptance() {
    let actual_hash = nondet_pubkey();
    let expected_hash = nondet_pubkey();
    let actual_caps: u32 = nondet();
    let required_caps: u32 = nondet();
    let ok = authorize_run_checked(&actual_hash, actual_caps, &expected_hash, required_caps).is_ok();
    cvlr_satisfy!(ok && required_caps != 0);
}

/// Twin (MUST FAIL): claims `RunChecked` succeeds even when `CAP_IMMUTABLE` is required and absent.
#[rule]
pub fn rule_kernel_run_checked_twin_ignores_missing_cap() {
    let hash = nondet_pubkey();
    let actual_caps: u32 = nondet();
    cvlr_assume!((actual_caps & CAP_IMMUTABLE) == 0);
    let ok = authorize_run_checked(&hash, actual_caps, &hash, CAP_IMMUTABLE).is_ok();
    cvlr_assert!(ok);
}

// ------------------------------------------------------------------------------------------------
// 2. CPI Privilege Ceiling & ACCOUNT_VAULT_SIGNER
// ------------------------------------------------------------------------------------------------

/// Proves CPI flag authorization never escalates privileges beyond declared constraints, enforces
/// `SIGNER` / `VAULT_SIGNER` and `WRITABLE` / `DYNAMIC_WRITABLE` mutual exclusion, and proves
/// `authorize_vault_cpi_signer` allows vault signing ONLY in grant context for `active_vault_pda`.
#[rule]
pub fn rule_kernel_cpi_privilege_ceiling_and_vault_signer() {
    let cflags: u8 = nondet();
    let rflags: u8 = nondet();
    let acct_writable: bool = nondet();
    let allow_vs: bool = nondet();
    let in_grant: bool = nondet();
    let meta_addr = nondet_pubkey();
    let active_vault = nondet_pubkey();
    let active_opt = if in_grant { Some(&active_vault) } else { None };

    let static_ok = authorize_cpi_account_flags_static_ex(cflags, rflags, allow_vs);
    let dyn_res = authorize_cpi_account_flags_ex(cflags, rflags, acct_writable, allow_vs);
    cvlr_assert!(static_ok == dyn_res.is_ok());

    let has_s = (rflags & ACCOUNT_SIGNER) != 0;
    let has_vs = (rflags & ACCOUNT_VAULT_SIGNER) != 0;
    let has_w = (rflags & ACCOUNT_WRITABLE) != 0;
    let has_dw = (rflags & ACCOUNT_DYNAMIC_WRITABLE) != 0;

    if let Ok(auth) = dyn_res {
        cvlr_assert!((rflags & !CPI_ACCOUNT_FLAGS_MASK) == 0);
        cvlr_assert!(!(has_s && has_vs));
        cvlr_assert!(!(has_w && has_dw));
        if has_s {
            cvlr_assert!((cflags & ACCOUNT_SIGNER) != 0);
        }
        if has_vs {
            cvlr_assert!(allow_vs);
            cvlr_assert!((cflags & ACCOUNT_VAULT_SIGNER) != 0);
        }
        if has_w {
            cvlr_assert!((cflags & ACCOUNT_WRITABLE) != 0);
        }
        if has_dw {
            cvlr_assert!((cflags & ACCOUNT_DYNAMIC_WRITABLE) != 0);
        }
        cvlr_assert!(auth.is_signer == (has_s || has_vs));
        cvlr_assert!(auth.is_writable == (has_w || (has_dw && acct_writable)));
    }

    let signer_res = authorize_vault_cpi_signer(&meta_addr, rflags, active_opt);
    if has_vs {
        let expected_ok = in_grant && pubkey_eq(&meta_addr, &active_vault);
        cvlr_assert!(signer_res.is_ok() == expected_ok);
    } else {
        cvlr_assert!(signer_res.is_ok());
    }
}

#[rule]
pub fn rule_kernel_cpi_vault_signer_reaches_active_vault() {
    let meta_addr = nondet_pubkey();
    let active_vault = nondet_pubkey();
    let ok = authorize_vault_cpi_signer(&meta_addr, ACCOUNT_VAULT_SIGNER, Some(&active_vault)).is_ok();
    cvlr_satisfy!(ok);
}

/// Twin (MUST FAIL): claims `authorize_vault_cpi_signer` allows a non-vault address to sign.
#[rule]
pub fn rule_kernel_cpi_vault_signer_twin_allows_wrong_vault() {
    let meta_addr = nondet_pubkey();
    let active_vault = nondet_pubkey();
    cvlr_assume!(!pubkey_eq(&meta_addr, &active_vault));
    let ok = authorize_vault_cpi_signer(&meta_addr, ACCOUNT_VAULT_SIGNER, Some(&active_vault)).is_ok();
    cvlr_assert!(ok);
}

// ------------------------------------------------------------------------------------------------
// 3. Symbolic Account Aliasing (STRICT_READONLY, template_pda, grant_pda)
// ------------------------------------------------------------------------------------------------

/// Models arbitrary symbolic `Address` equality across `template_addr`, 3 runtime accounts, and
/// a CPI meta: proves `check_writable_cpi_target_masked` rejects ANY writable alias to `template`
/// or any `ACCOUNT_STRICT_READONLY` slot.
#[rule]
pub fn rule_kernel_strict_ro_and_template_block_aliased_writable_cpi() {
    let has_tpl: bool = nondet();
    let tpl = nondet_pubkey();
    let tpl_opt = if has_tpl { Some(&tpl) } else { None };
    let a0 = nondet_pubkey();
    let a1 = nondet_pubkey();
    let a2 = nondet_pubkey();
    let addrs = [a0, a1, a2];
    let mask_low: u8 = nondet();
    cvlr_assume!(mask_low < 8);
    let mask = mask_low as u64;

    let meta_addr = nondet_pubkey();
    let is_w: bool = nondet();

    let allowed = check_writable_cpi_target_masked(&meta_addr, is_w, tpl_opt, mask, |i| addrs.get(i));

    let hits_tpl = has_tpl && pubkey_eq(&meta_addr, &tpl);
    let hits_ro0 = (mask_low & 1) != 0 && pubkey_eq(&meta_addr, &a0);
    let hits_ro1 = (mask_low & 2) != 0 && pubkey_eq(&meta_addr, &a1);
    let hits_ro2 = (mask_low & 4) != 0 && pubkey_eq(&meta_addr, &a2);

    if is_w && (hits_tpl || hits_ro0 || hits_ro1 || hits_ro2) {
        cvlr_assert!(!allowed);
    }
    if !is_w {
        cvlr_assert!(allowed);
    }
}

/// Models full symbolic `Address` aliasing across `template_pda`, `grant_pda`, 2 `strict_ro`
/// slots, and a 2-meta CPI call: proves `authorize_vault_cpi` and
/// `check_writable_vault_cpi_target_masked` reject ANY writable alias to `template_pda`,
/// `grant_pda`, or any `strict_ro` slot.
#[rule]
pub fn rule_kernel_vault_cpi_blocks_symbolic_aliasing() {
    let tpl = nondet_pubkey();
    let grant = nondet_pubkey();
    let ro0 = nondet_pubkey();
    let ro1 = nondet_pubkey();
    let addrs = [ro0, ro1];
    let mask: u64 = 0b11;

    let m0 = nondet_pubkey();
    let m1 = nondet_pubkey();
    let w0: bool = nondet();
    let w1: bool = nondet();

    let ok0 = check_writable_vault_cpi_target_masked(&m0, w0, Some(&tpl), Some(&grant), mask, |i| {
        addrs.get(i)
    });
    let ok1 = check_writable_vault_cpi_target_masked(&m1, w1, Some(&tpl), Some(&grant), mask, |i| {
        addrs.get(i)
    });
    let auth = authorize_vault_cpi(&[(&m0, w0), (&m1, w1)], Some(&tpl), Some(&grant), &[&ro0, &ro1]);

    cvlr_assert!(auth.is_ok() == (ok0 && ok1));

    if w0 && (pubkey_eq(&m0, &tpl) || pubkey_eq(&m0, &grant) || pubkey_eq(&m0, &ro0) || pubkey_eq(&m0, &ro1)) {
        cvlr_assert!(!ok0);
        cvlr_assert!(auth.is_err());
    }
    if w1 && (pubkey_eq(&m1, &tpl) || pubkey_eq(&m1, &grant) || pubkey_eq(&m1, &ro0) || pubkey_eq(&m1, &ro1)) {
        cvlr_assert!(!ok1);
        cvlr_assert!(auth.is_err());
    }
}

#[rule]
pub fn rule_kernel_vault_cpi_reaches_grant_alias_rejection() {
    let tpl = nondet_pubkey();
    let grant = nondet_pubkey();
    let ro = nondet_pubkey();
    let m = nondet_pubkey();
    let is_w: bool = nondet();
    let res = authorize_vault_cpi(&[(&m, is_w)], Some(&tpl), Some(&grant), &[&ro]);
    cvlr_satisfy!(is_w && pubkey_eq(&m, &grant) && matches!(res, Err(CpiAuthError::StrictReadonlyViolation)));
}

/// Twin (MUST FAIL): claims a writable CPI meta aliasing `grant_pda` is accepted.
#[rule]
pub fn rule_kernel_vault_cpi_twin_allows_writable_grant_alias() {
    let tpl = nondet_pubkey();
    let grant = nondet_pubkey();
    let m = nondet_pubkey();
    cvlr_assume!(pubkey_eq(&m, &grant));
    let res = authorize_vault_cpi(&[(&m, true)], Some(&tpl), Some(&grant), &[]);
    cvlr_assert!(res.is_ok());
}

// ------------------------------------------------------------------------------------------------
// 4. Strict Vault Gate & CapabilityManifest
// ------------------------------------------------------------------------------------------------

/// Proves `check_strict_vault_gate` rejects ANY template with any bit in `CAP_VAULT_FEATURE_MASK`
/// unless all 6 bits of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` are set, returning the exact
/// `missing_mask`, and proves `derive_capability_manifest` computes `CAP_VAULT_ELIGIBLE` soundly.
#[rule]
pub fn rule_kernel_strict_vault_gate_enforces_all_six_caps() {
    let cap_flags: u32 = nondet();
    let has_feature = (cap_flags & CAP_VAULT_FEATURE_MASK) != 0;
    let missing = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags;

    match check_strict_vault_gate(cap_flags) {
        Ok(()) => {
            if has_feature {
                cvlr_assert!(missing == 0);
                cvlr_assert!((cap_flags & CAP_IMMUTABLE) != 0);
                cvlr_assert!((cap_flags & CAP_ALL_PROGRAMS_PINNED) != 0);
                cvlr_assert!((cap_flags & CAP_ALL_READS_PINNED) != 0);
                cvlr_assert!((cap_flags & CAP_NO_SELF_REENTRY) != 0);
                cvlr_assert!((cap_flags & CAP_NO_CLOCK_BRANCH) != 0);
                cvlr_assert!((cap_flags & CAP_NO_UNSCANNED_GROUPS) != 0);
            }
        }
        Err(got_missing) => {
            cvlr_assert!(has_feature);
            cvlr_assert!(missing != 0);
            cvlr_assert!(got_missing as u32 == missing);
        }
    }

    let eligible = is_vault_eligible(cap_flags);
    cvlr_assert!(eligible == ((cap_flags & CAP_VAULT_ELIGIBLE) != 0 && missing == 0));
}

#[rule]
pub fn rule_kernel_strict_vault_gate_reaches_missing_mask() {
    let cap_flags: u32 = nondet();
    let res = check_strict_vault_gate(cap_flags);
    cvlr_satisfy!(matches!(res, Err(mask) if mask == CAP_IMMUTABLE as u16));
}

/// Twin (MUST FAIL): claims a mutable template using `CAP_USES_VAULT_SIGNING` passes the gate.
#[rule]
pub fn rule_kernel_strict_vault_gate_twin_allows_mutable_vault_policy() {
    let cap_flags: u32 = nondet();
    cvlr_assume!((cap_flags & CAP_USES_VAULT_SIGNING) != 0);
    cvlr_assume!((cap_flags & CAP_IMMUTABLE) == 0);
    cvlr_assert!(check_strict_vault_gate(cap_flags).is_ok());
}

// ------------------------------------------------------------------------------------------------
// 5. Grant Creation, Execution & Revocation Authorization
// ------------------------------------------------------------------------------------------------

/// Proves `authorize_create_grant` rejects non-finalized or non-vault-eligible templates,
/// invalid flags (`REVOKED` or unknown), `state_len > 128`, negative expiry, `AUTO_CLOSE` with
/// `max_runs == 0`, and mismatched `PUBLIC_DELEGATE` vs zero delegate.
#[rule]
pub fn rule_kernel_create_grant_authorization() {
    let template_state: u8 = nondet();
    let cap_flags: u32 = nondet();
    let grant_flags: u8 = nondet();
    let state_len: u8 = nondet();
    let max_runs: u32 = nondet();
    let expiry_ts: i64 = nondet();
    let delegate = nondet_pubkey();

    let ok = authorize_create_grant(
        template_state,
        cap_flags,
        grant_flags,
        state_len,
        max_runs,
        expiry_ts,
        &delegate,
    )
    .is_ok();

    let is_public = (grant_flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0;
    let is_auto = (grant_flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0;
    if ok {
        cvlr_assert!(template_state == TEMPLATE_STATE_FINALIZED);
        cvlr_assert!(is_vault_eligible(cap_flags));
        cvlr_assert!((grant_flags & !GRANT_CREATE_FLAGS_MASK) == 0);
        cvlr_assert!((state_len as usize) <= MAX_GRANT_STATE_LEN);
        cvlr_assert!(expiry_ts >= 0);
        if is_auto {
            cvlr_assert!(max_runs > 0);
        }
        cvlr_assert!(is_public == is_zero_pubkey(&delegate));
    }
}

/// Proves `authorize_grant_run` NEVER permits execution if `REVOKED`, expired, not ready,
/// exhausted (including `u32::MAX` overflow), template/payload/bound-params hash mismatch,
/// ineligible template, unauthorized private caller, or invalid/self-aliased auto-close recipient.
#[rule]
pub fn rule_kernel_grant_run_authorization() {
    let template_addr = nondet_pubkey();
    let grant_policy_template = nondet_pubkey();
    let template_payload_hash = nondet_pubkey();
    let grant_template_payload_hash = nondet_pubkey();
    let template_cap_flags: u32 = nondet();
    let grant_flags: u8 = nondet();
    let grant_owner = nondet_pubkey();
    let grant_addr = nondet_pubkey();
    let grant_delegate = nondet_pubkey();
    let caller_addr = nondet_pubkey();
    let caller_is_signer: bool = nondet();
    let expiry_ts: i64 = nondet();
    let current_unix_ts: i64 = nondet();
    let ready_slot: u64 = nondet();
    let current_slot: u64 = nondet();
    let max_runs: u32 = nondet();
    let runs_used: u32 = nondet();
    let expected_bp_hash = nondet_pubkey();
    let actual_bp_hash = nondet_pubkey();
    let has_rr: bool = nondet();
    let rr_addr = nondet_pubkey();
    let rr_opt = if has_rr { Some(&rr_addr) } else { None };
    let rr_writable: bool = nondet();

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
        expected_bound_params_hash: &expected_bp_hash,
        actual_bound_params_hash: &actual_bp_hash,
        rent_recipient_addr: rr_opt,
        rent_recipient_is_writable: rr_writable,
    };

    if let Ok(decision) = authorize_grant_run(&params) {
        cvlr_assert!(pubkey_eq(&template_addr, &grant_policy_template));
        cvlr_assert!(pubkey_eq(&template_payload_hash, &grant_template_payload_hash));
        cvlr_assert!(is_vault_eligible(template_cap_flags));
        cvlr_assert!((grant_flags & GRANT_FLAG_REVOKED) == 0);
        if (grant_flags & GRANT_FLAG_PUBLIC_DELEGATE) == 0 {
            cvlr_assert!(caller_is_signer);
            cvlr_assert!(pubkey_eq(&caller_addr, &grant_delegate));
        }
        if expiry_ts != 0 {
            cvlr_assert!(expiry_ts > 0);
            cvlr_assert!(current_unix_ts <= expiry_ts);
        }
        if ready_slot > 0 {
            cvlr_assert!(current_slot >= ready_slot);
        }
        if max_runs > 0 {
            cvlr_assert!(runs_used < max_runs);
        }
        cvlr_assert!(runs_used < u32::MAX);
        cvlr_assert!(decision.new_runs_used == runs_used + 1);
        cvlr_assert!(pubkey_eq(&actual_bp_hash, &expected_bp_hash));
        let auto_close = (grant_flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0;
        if auto_close {
            cvlr_assert!(has_rr);
            cvlr_assert!(rr_writable);
            cvlr_assert!(pubkey_eq(&rr_addr, &grant_owner));
            cvlr_assert!(!pubkey_eq(&rr_addr, &grant_addr));
        }
        cvlr_assert!(decision.will_auto_close == (auto_close && max_runs > 0 && decision.new_runs_used == max_runs));
    }
}

#[rule]
pub fn rule_kernel_grant_run_reaches_auto_close() {
    let tpl = nondet_pubkey();
    let hash = nondet_pubkey();
    let owner = nondet_pubkey();
    let grant = nondet_pubkey();
    let bp = nondet_pubkey();
    let caps = CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS;
    let params = GrantRunAuthParams {
        template_addr: &tpl,
        grant_policy_template: &tpl,
        template_payload_hash: &hash,
        grant_template_payload_hash: &hash,
        template_cap_flags: caps,
        grant_flags: GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        grant_owner: &owner,
        grant_addr: &grant,
        grant_delegate: &[0u8; 32],
        caller_addr: &owner,
        caller_is_signer: false,
        expiry_ts: 0,
        current_unix_ts: 0,
        ready_slot: 0,
        current_slot: 0,
        max_runs: 1,
        runs_used: 0,
        expected_bound_params_hash: &bp,
        actual_bound_params_hash: &bp,
        rent_recipient_addr: Some(&owner),
        rent_recipient_is_writable: true,
    };
    let res = authorize_grant_run(&params);
    cvlr_satisfy!(matches!(res, Ok(GrantRunDecision { new_runs_used: 1, will_auto_close: true })));
}

/// Twin (MUST FAIL): claims a revoked grant can still run.
#[rule]
pub fn rule_kernel_grant_run_twin_allows_revoked_grant() {
    let tpl = nondet_pubkey();
    let hash = nondet_pubkey();
    let owner = nondet_pubkey();
    let grant = nondet_pubkey();
    let bp = nondet_pubkey();
    let caps = CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS;
    let params = GrantRunAuthParams {
        template_addr: &tpl,
        grant_policy_template: &tpl,
        template_payload_hash: &hash,
        grant_template_payload_hash: &hash,
        template_cap_flags: caps,
        grant_flags: GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_REVOKED,
        grant_owner: &owner,
        grant_addr: &grant,
        grant_delegate: &[0u8; 32],
        caller_addr: &owner,
        caller_is_signer: true,
        expiry_ts: 0,
        current_unix_ts: 0,
        ready_slot: 0,
        current_slot: 0,
        max_runs: 0,
        runs_used: 0,
        expected_bound_params_hash: &bp,
        actual_bound_params_hash: &bp,
        rent_recipient_addr: None,
        rent_recipient_is_writable: false,
    };
    cvlr_assert!(authorize_grant_run(&params).is_ok());
}

/// Proves `authorize_grant_revoke` succeeds iff the signer is `grant_owner`.
#[rule]
pub fn rule_kernel_grant_revoke_owner_only() {
    let is_signer: bool = nondet();
    let signer = nondet_pubkey();
    let owner = nondet_pubkey();
    let ok = authorize_grant_revoke(is_signer, &signer, &owner).is_ok();
    cvlr_assert!(ok == (is_signer && pubkey_eq(&signer, &owner)));
}

// ------------------------------------------------------------------------------------------------
// 6. CloseGrant Anti-Rent-Theft & Self-Alias Guard
// ------------------------------------------------------------------------------------------------

/// Proves `authorize_grant_close`:
/// - NEVER allows `rent_recipient == grant_pda` (even when `authority == owner`);
/// - NEVER allows a non-owner to close before `expiry_ts` (`expiry_ts > 0 && now > expiry_ts`);
/// - NEVER allows a non-owner expiry sweep to direct rent to anyone other than `grant.owner`.
#[rule]
pub fn rule_kernel_grant_close_no_rent_theft_and_no_self_alias() {
    let is_signer: bool = nondet();
    let authority = nondet_pubkey();
    let owner = nondet_pubkey();
    let grant_pda = nondet_pubkey();
    let recipient = nondet_pubkey();
    let recipient_writable: bool = nondet();
    let expiry_ts: i64 = nondet();
    let now_ts: i64 = nondet();

    let res = authorize_grant_close(
        is_signer,
        &authority,
        &owner,
        &grant_pda,
        &recipient,
        recipient_writable,
        expiry_ts,
        now_ts,
    );

    if res.is_ok() {
        cvlr_assert!(is_signer);
        cvlr_assert!(recipient_writable);
        cvlr_assert!(!pubkey_eq(&recipient, &grant_pda));
        if !pubkey_eq(&authority, &owner) {
            cvlr_assert!(expiry_ts > 0);
            cvlr_assert!(now_ts > expiry_ts);
            cvlr_assert!(pubkey_eq(&recipient, &owner));
        }
    }
}

#[rule]
pub fn rule_kernel_grant_close_reaches_permissionless_expiry_sweep() {
    let authority = nondet_pubkey();
    let owner = nondet_pubkey();
    let grant_pda = nondet_pubkey();
    let recipient = nondet_pubkey();
    let expiry_ts: i64 = nondet();
    let now_ts: i64 = nondet();
    let res = authorize_grant_close(
        true,
        &authority,
        &owner,
        &grant_pda,
        &recipient,
        true,
        expiry_ts,
        now_ts,
    );
    cvlr_satisfy!(res.is_ok() && !pubkey_eq(&authority, &owner));
}

/// Twin (MUST FAIL): claims a non-owner can sweep an expired grant's rent to themselves.
#[rule]
pub fn rule_kernel_grant_close_twin_allows_non_owner_rent_theft() {
    let attacker = nondet_pubkey();
    let owner = nondet_pubkey();
    let grant_pda = nondet_pubkey();
    cvlr_assume!(!pubkey_eq(&attacker, &owner));
    cvlr_assume!(!pubkey_eq(&attacker, &grant_pda));
    let res = authorize_grant_close(true, &attacker, &owner, &grant_pda, &attacker, true, 100, 200);
    cvlr_assert!(res.is_ok());
}

// ------------------------------------------------------------------------------------------------
// 7. VaultOwnerInvoke Anti-Self-Reentry & Privilege Ceiling
// ------------------------------------------------------------------------------------------------

/// Proves `authorize_vault_owner_invoke` ALWAYS rejects `target_program == self_program_id`,
/// Ballista-owned `vault_pda`, non-executable targets, or non-signer `owner`, and proves
/// `authorize_owner_invoke_account` never escalates writable or signer privileges.
#[rule]
pub fn rule_kernel_vault_owner_invoke_no_self_reentry_and_ceiling() {
    let owner_is_signer: bool = nondet();
    let target = nondet_pubkey();
    let self_id = nondet_pubkey();
    let target_exec: bool = nondet();
    let vault_owned_by_self: bool = nondet();

    let res = authorize_vault_owner_invoke(
        owner_is_signer,
        &target,
        &self_id,
        target_exec,
        vault_owned_by_self,
    );
    if res.is_ok() {
        cvlr_assert!(owner_is_signer);
        cvlr_assert!(!pubkey_eq(&target, &self_id));
        cvlr_assert!(target_exec);
        cvlr_assert!(!vault_owned_by_self);
    }

    let acct = nondet_pubkey();
    let vault = nondet_pubkey();
    let acct_s: bool = nondet();
    let acct_w: bool = nondet();
    let explicit: bool = nondet();
    let req_w: bool = nondet();
    let req_s: bool = nondet();
    let masks = if explicit { Some((req_w, req_s)) } else { None };
    let can_sign = acct_s || pubkey_eq(&acct, &vault);

    if let Ok(auth) = authorize_owner_invoke_account(&acct, acct_s, acct_w, &vault, masks) {
        if auth.is_writable {
            cvlr_assert!(acct_w);
        }
        if auth.is_signer {
            cvlr_assert!(can_sign);
        }
    }
}

#[rule]
pub fn rule_kernel_vault_owner_invoke_reaches_self_reentry_refusal() {
    let target = nondet_pubkey();
    let self_id = nondet_pubkey();
    let res = authorize_vault_owner_invoke(true, &target, &self_id, true, false);
    cvlr_satisfy!(matches!(res, Err(VaultInvokeError::SelfReentryForbidden)));
}

/// Twin (MUST FAIL): claims `VaultOwnerInvoke` allows calling `self_program_id`.
#[rule]
pub fn rule_kernel_vault_owner_invoke_twin_allows_self_reentry() {
    let self_id = nondet_pubkey();
    let res = authorize_vault_owner_invoke(true, &self_id, &self_id, true, false);
    cvlr_assert!(res.is_ok());
}

// ------------------------------------------------------------------------------------------------
// 8. Dutch Auction Bounty (`compute_dutch_bounty`, `mul64`, `divlu`)
// ------------------------------------------------------------------------------------------------

/// Full-width 64-bit edge cases of `compute_dutch_bounty` (loop-free, exact):
/// - `min > max` <=> `None`
/// - `dur == 0` => `Some(max)`
/// - `slot <= ready` => `Some(min)`
/// - `slot - ready >= dur` => `Some(max)` (overflow-free even if `ready + dur > u64::MAX`)
#[rule]
pub fn rule_kernel_dutch_bounty_edge_cases_and_bounds() {
    let min_b: u64 = nondet();
    let max_b: u64 = nondet();
    let ready: u64 = nondet();
    let dur: u64 = nondet();
    let slot: u64 = nondet();

    if min_b > max_b {
        cvlr_assert!(compute_dutch_bounty(min_b, max_b, ready, dur, slot).is_none());
    } else if dur == 0 {
        cvlr_assert!(compute_dutch_bounty(min_b, max_b, ready, 0, slot) == Some(max_b));
    } else if slot <= ready {
        cvlr_assert!(compute_dutch_bounty(min_b, max_b, ready, dur, slot) == Some(min_b));
    } else if slot - ready >= dur {
        cvlr_assert!(compute_dutch_bounty(min_b, max_b, ready, dur, slot) == Some(max_b));
    }
}

/// Twin (MUST FAIL): claims `compute_dutch_bounty` returns `Some` when `min > max`.
#[rule]
pub fn rule_kernel_dutch_bounty_twin_allows_inverted_bounds() {
    let min_b: u64 = nondet();
    let max_b: u64 = nondet();
    cvlr_assume!(min_b > max_b);
    cvlr_assert!(compute_dutch_bounty(min_b, max_b, 0, 10, 5).is_some());
}

/// Native 64-bit `mul64(a, b)` equals exact `u128` product `(a as u128) * (b as u128)` for ALL
/// `u64` inputs without invoking `__multi3`.
#[rule]
pub fn rule_kernel_mul64_matches_u128_product() {
    let a: u64 = nondet();
    let b: u64 = nondet();
    let (hi, lo) = mul64(a, b);
    let combined = ((hi as u128) << 64) | (lo as u128);
    let exact = (a as u128) * (b as u128);
    cvlr_assert!(combined == exact);
}

/// Twin (MUST FAIL): claims `mul64` is off by one.
#[rule]
pub fn rule_kernel_mul64_twin_is_off_by_one() {
    let a: u64 = nondet();
    let b: u64 = nondet();
    let (hi, lo) = mul64(a, b);
    let combined = ((hi as u128) << 64) | (lo as u128);
    cvlr_assert!(combined == (a as u128) * (b as u128) + 1);
}

/// Proves linear ramp bounds (`min <= b1 <= b2 <= max`) and slot monotonicity across fixed
/// representative normalization-shift divisor classes (`dur ∈ {10, 1_000, 1<<32 - 1, 1<<63}`).
#[rule]
pub fn rule_kernel_dutch_bounty_ramp_bounds_and_monotonicity() {
    let min_b: u64 = nondet();
    let max_b: u64 = nondet();
    cvlr_assume!(min_b <= max_b);
    let ready: u64 = nondet();
    let dur: u64 = pick!(10u64, 1_000, (1u64 << 32) - 1, 1u64 << 63);
    let slot1: u64 = nondet();
    let slot2: u64 = nondet();
    cvlr_assume!(slot1 <= slot2);

    let Some(b1) = compute_dutch_bounty(min_b, max_b, ready, dur, slot1) else {
        cvlr_assert!(false);
        return;
    };
    let Some(b2) = compute_dutch_bounty(min_b, max_b, ready, dur, slot2) else {
        cvlr_assert!(false);
        return;
    };
    cvlr_assert!(min_b <= b1);
    cvlr_assert!(b1 <= b2);
    cvlr_assert!(b2 <= max_b);
}

#[rule]
pub fn rule_kernel_dutch_bounty_reaches_ramp_midpoint() {
    let slot: u64 = nondet();
    let b = compute_dutch_bounty(100, 200, 50, 100, slot);
    cvlr_satisfy!(b == Some(150));
}

/// Normalized-divisor probe (`run-candidates.conf`, `INV-VM-02`): keeps `min_b`, `max_b`,
/// `ready`, `dur`, and `slot` fully symbolic while fixing `dur >= (1u64 << 63)` so `divlu`'s
/// normalization shift is statically `0`, eliminating symbolic shift blowup.
#[rule]
pub fn rule_kernel_dutch_bounty_divlu_normalized_divisor() {
    let min_b: u64 = nondet();
    let max_b: u64 = nondet();
    cvlr_assume!(min_b <= max_b);
    let ready: u64 = nondet();
    let dur: u64 = nondet();
    cvlr_assume!(dur >= (1u64 << 63));
    let slot: u64 = nondet();
    let Some(b) = compute_dutch_bounty(min_b, max_b, ready, dur, slot) else {
        cvlr_assert!(false);
        return;
    };
    cvlr_assert!(min_b <= b);
    cvlr_assert!(b <= max_b);
}

/// Report-only probe (`run-blocked.conf`, `specs/INVARIANTS.md` `INV-VM-02`): full arbitrary
/// symbolic `dur: u64` exercising `divlu`'s inner normalization correction loops across all shifts
/// `0..=63` (tracked as an Unbounded Lean 4 / Aristotle Target).
#[rule]
pub fn rule_kernel_dutch_bounty_full_symbolic_divisor_divlu() {
    let min_b: u64 = nondet();
    let max_b: u64 = nondet();
    cvlr_assume!(min_b <= max_b);
    let ready: u64 = nondet();
    let dur: u64 = nondet();
    let slot: u64 = nondet();
    let Some(b) = compute_dutch_bounty(min_b, max_b, ready, dur, slot) else {
        cvlr_assert!(false);
        return;
    };
    cvlr_assert!(min_b <= b);
    cvlr_assert!(b <= max_b);
}

// ------------------------------------------------------------------------------------------------
// 9. Pure-`match` Canonical Instruction Decode (Zero Global `OPERAND_FIELDS` Table)
// ------------------------------------------------------------------------------------------------

/// Proves `verify_instruction_canonical` agrees with `instruction_word_len` on every accepted
/// `(w0, w1, w2)` word triple and never panics.
#[rule]
pub fn rule_kernel_canonical_decode_matches_word_len() {
    let w0: u32 = nondet();
    let w1: u32 = nondet();
    let w2: u32 = nondet();
    let pc: usize = nondet();
    cvlr_assume!(pc < MAX_CODE_WORDS);

    let len_opt = instruction_word_len(w0);
    if let Ok(len) = verify_instruction_canonical(w0, w1, w2, pc) {
        cvlr_assert!(len_opt == Some(len));
        cvlr_assert!(len >= 1);
        cvlr_assert!(len <= 3);
    }
}

#[rule]
pub fn rule_kernel_canonical_decode_reaches_phase2_opcodes() {
    let op: u8 = pick!(
        OP_INVOKE_VAULT_SIGNED,
        OP_READ_BOUND_PARAM,
        OP_READ_GRANT_STATE,
        OP_WRITE_GRANT_STATE,
        OP_DUTCH_BOUNTY
    );
    let w0 = pack_b4(op, 0, 0, 0);
    let ok = verify_instruction_canonical(w0, 0, 0, 0).is_ok();
    cvlr_satisfy!(ok);
}

/// Twin (MUST FAIL): claims an unknown opcode (`op > OP_DUTCH_BOUNTY`) passes canonical decode.
#[rule]
pub fn rule_kernel_canonical_decode_twin_accepts_unknown_opcode() {
    let op: u8 = nondet();
    cvlr_assume!(op > OP_DUTCH_BOUNTY);
    let w0 = pack_b4(op, 0, 0, 0);
    cvlr_assert!(verify_instruction_canonical(w0, 0, 0, 0).is_ok());
}

// ------------------------------------------------------------------------------------------------
// 10. Protocol Creation Fees (`FeeConfig` Init, Update & Creation Fee Guards)
// ------------------------------------------------------------------------------------------------

fn program_data_header_matches(bytes: &[u8], authority: &[u8; 32]) -> bool {
    bytes.len() >= PROGRAM_DATA_HEADER_LEN
        && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            == UPGRADEABLE_LOADER_STATE_PROGRAM_DATA
        && bytes[12] == 1
        && slice32_eq_pubkey(bytes, 13, authority)
}

fn build_program_data_header(authority: &[u8; 32]) -> &'static mut [u8; PROGRAM_DATA_HEADER_LEN] {
    let pd = nondet_bytes::<PROGRAM_DATA_HEADER_LEN>();
    let disc = UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes();
    pd[0] = disc[0];
    pd[1] = disc[1];
    pd[2] = disc[2];
    pd[3] = disc[3];
    pd[12] = 1;
    pd[13..45].copy_from_slice(authority);
    pd
}

/// Proves `authorize_init_fee_config` requires BPF Loader Upgradeable v3 `ProgramData` upgrade
/// authority signature, rejects re-init with `FeeConfigAlreadyInitialized`, rejects bricking
/// authorities (`authority == fee_config || self_program_id`), enforces hard-coded caps, validates
/// `treasury`, and enforces the `FREEZE_AUTHORITY <=> authority == [0; 32]` biconditional.
#[rule]
pub fn rule_kernel_fee_config_init_requires_program_data_upgrade_authority() {
    let upgrade_authority_is_signer: bool = nondet();
    let upgrade_authority = nondet_pubkey();
    let payer_is_signer: bool = nondet();
    let payer_is_writable: bool = nondet();
    let payer = nondet_pubkey();
    let program_data_addr = nondet_pubkey();
    let expected_program_data_addr = nondet_pubkey();
    let program_data_owner = nondet_pubkey();
    let program_data_bytes: &[u8] = nondet_slice::<64>();

    let fee_config_addr = nondet_pubkey();
    let expected_fee_config_addr = nondet_pubkey();
    let fee_config_is_writable: bool = nondet();
    let fee_config_owner = nondet_pubkey();
    let fee_config_data_len: usize = nondet();
    let self_program_id = nondet_pubkey();

    let flags: u8 = nondet();
    let new_authority = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let template_fee_lamports: u64 = nondet();
    let grant_fee_lamports: u64 = nondet();

    let params = InitFeeConfigAuthParams {
        upgrade_authority_is_signer,
        upgrade_authority_addr: &upgrade_authority,
        payer_is_signer,
        payer_is_writable,
        payer_addr: &payer,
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
    let pd_ok = program_data_header_matches(program_data_bytes, &upgrade_authority);

    if res.is_ok() {
        cvlr_assert!(upgrade_authority_is_signer);
        cvlr_assert!(payer_is_signer);
        cvlr_assert!(payer_is_writable);
        cvlr_assert!(fee_config_is_writable);
        cvlr_assert!(pubkey_eq(&program_data_addr, &expected_program_data_addr));
        cvlr_assert!(pubkey_eq(
            &program_data_owner,
            &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
        ));
        cvlr_assert!(pd_ok);
        cvlr_assert!(pubkey_eq(&fee_config_addr, &expected_fee_config_addr));
        cvlr_assert!(!pubkey_eq(&fee_config_owner, &self_program_id));
        cvlr_assert!(pubkey_eq(&fee_config_owner, &SYSTEM_PROGRAM_ADDRESS));
        cvlr_assert!(fee_config_data_len == 0);
        cvlr_assert!(!pubkey_eq(&fee_config_addr, &payer));
        cvlr_assert!((flags & !FEE_UPDATE_FLAGS_MASK) == 0);
        let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
        let zero_auth = is_zero_pubkey(&new_authority);
        cvlr_assert!(freeze == zero_auth);
        if !zero_auth {
            cvlr_assert!(!pubkey_eq(&new_authority, &fee_config_addr));
            cvlr_assert!(!pubkey_eq(&new_authority, &self_program_id));
        }
        cvlr_assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
        cvlr_assert!(!is_zero_pubkey(&new_treasury));
        cvlr_assert!(!pubkey_eq(&new_treasury, &fee_config_addr));
        cvlr_assert!(!pubkey_eq(&new_treasury, &self_program_id));
    } else if upgrade_authority_is_signer
        && payer_is_signer
        && payer_is_writable
        && fee_config_is_writable
        && pubkey_eq(&program_data_addr, &expected_program_data_addr)
        && pubkey_eq(&program_data_owner, &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS)
        && pd_ok
        && pubkey_eq(&fee_config_addr, &expected_fee_config_addr)
        && pubkey_eq(&fee_config_owner, &self_program_id)
    {
        cvlr_assert!(matches!(res, Err(FeeConfigError::FeeConfigAlreadyInitialized)));
    }
}

#[rule]
pub fn rule_kernel_fee_config_init_reaches_acceptance() {
    let upgrade_authority = nondet_pubkey();
    let payer = nondet_pubkey();
    let program_data_addr = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let new_authority = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let template_fee: u64 = nondet();
    let grant_fee: u64 = nondet();
    let pd = build_program_data_header(&upgrade_authority);

    let params = InitFeeConfigAuthParams {
        upgrade_authority_is_signer: true,
        upgrade_authority_addr: &upgrade_authority,
        payer_is_signer: true,
        payer_is_writable: true,
        payer_addr: &payer,
        program_data_addr: &program_data_addr,
        expected_program_data_addr: &program_data_addr,
        program_data_owner: &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
        program_data_bytes: pd,
        fee_config_addr: &fee_config_addr,
        expected_fee_config_addr: &fee_config_addr,
        fee_config_is_writable: true,
        fee_config_owner: &SYSTEM_PROGRAM_ADDRESS,
        fee_config_data_len: 0,
        self_program_id: &self_program_id,
        flags: 0,
        new_authority: &new_authority,
        new_treasury: &new_treasury,
        template_fee_lamports: template_fee,
        grant_fee_lamports: grant_fee,
    };
    let ok = authorize_init_fee_config(&params).is_ok();
    cvlr_satisfy!(
        ok && template_fee == DEFAULT_TEMPLATE_FEE_LAMPORTS
            && grant_fee == DEFAULT_GRANT_FEE_LAMPORTS
    );
}

/// Twin (MUST FAIL): claims `authorize_init_fee_config` accepts a caller who does not match
/// `ProgramData`'s recorded `upgrade_authority`.
#[rule]
pub fn rule_kernel_fee_config_init_twin_allows_wrong_upgrade_authority() {
    let recorded_authority = nondet_pubkey();
    let caller_authority = nondet_pubkey();
    cvlr_assume!(!pubkey_eq(&caller_authority, &recorded_authority));

    let payer = nondet_pubkey();
    let program_data_addr = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let new_authority = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let pd = build_program_data_header(&recorded_authority);

    let params = InitFeeConfigAuthParams {
        upgrade_authority_is_signer: true,
        upgrade_authority_addr: &caller_authority,
        payer_is_signer: true,
        payer_is_writable: true,
        payer_addr: &payer,
        program_data_addr: &program_data_addr,
        expected_program_data_addr: &program_data_addr,
        program_data_owner: &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
        program_data_bytes: pd,
        fee_config_addr: &fee_config_addr,
        expected_fee_config_addr: &fee_config_addr,
        fee_config_is_writable: true,
        fee_config_owner: &SYSTEM_PROGRAM_ADDRESS,
        fee_config_data_len: 0,
        self_program_id: &self_program_id,
        flags: 0,
        new_authority: &new_authority,
        new_treasury: &new_treasury,
        template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
        grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
    };
    cvlr_assert!(authorize_init_fee_config(&params).is_ok());
}

/// Proves `authorize_update_fee_config` enforces exact authority, hard-coded caps, treasury
/// validity, non-bricking authority, freeze-flag biconditional, and 2-step freeze irreversibility
/// (`current_authority == [0; 32]` ALWAYS returns `FeeConfigFrozen`).
#[rule]
pub fn rule_kernel_fee_config_update_caps_authority_and_freeze() {
    let signer_is_signer: bool = nondet();
    let signer = nondet_pubkey();
    let fee_config_is_writable: bool = nondet();
    let current_authority = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let flags: u8 = nondet();
    let new_authority = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let template_fee_lamports: u64 = nondet();
    let grant_fee_lamports: u64 = nondet();

    let res1 = authorize_update_fee_config(
        signer_is_signer,
        &signer,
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

    if signer_is_signer && fee_config_is_writable && is_zero_pubkey(&current_authority) {
        cvlr_assert!(matches!(res1, Err(FeeConfigError::FeeConfigFrozen)));
    }

    if res1.is_ok() {
        cvlr_assert!(signer_is_signer);
        cvlr_assert!(fee_config_is_writable);
        cvlr_assert!(!is_zero_pubkey(&current_authority));
        cvlr_assert!(pubkey_eq(&signer, &current_authority));
        cvlr_assert!((flags & !FEE_UPDATE_FLAGS_MASK) == 0);
        let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
        let zero_new = is_zero_pubkey(&new_authority);
        cvlr_assert!(freeze == zero_new);
        if !zero_new {
            cvlr_assert!(!pubkey_eq(&new_authority, &fee_config_addr));
            cvlr_assert!(!pubkey_eq(&new_authority, &self_program_id));
        }
        cvlr_assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
        cvlr_assert!(!is_zero_pubkey(&new_treasury));
        cvlr_assert!(!pubkey_eq(&new_treasury, &fee_config_addr));
        cvlr_assert!(!pubkey_eq(&new_treasury, &self_program_id));

        // 2-step freeze irreversibility induction: any subsequent signed writable update fails.
        if freeze {
            let signer2 = nondet_pubkey();
            let flags2: u8 = nondet();
            let new_auth2 = nondet_pubkey();
            let new_treasury2 = nondet_pubkey();
            let tpl_fee2: u64 = nondet();
            let grant_fee2: u64 = nondet();
            let res2 = authorize_update_fee_config(
                true,
                &signer2,
                true,
                &new_authority,
                &fee_config_addr,
                &self_program_id,
                flags2,
                &new_auth2,
                &new_treasury2,
                tpl_fee2,
                grant_fee2,
            );
            cvlr_assert!(matches!(res2, Err(FeeConfigError::FeeConfigFrozen)));
        }
    }
}

#[rule]
pub fn rule_kernel_fee_config_update_reaches_freeze_transition() {
    let current_authority = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let tpl_fee: u64 = nondet();
    let grant_fee: u64 = nondet();

    let step1 = authorize_update_fee_config(
        true,
        &current_authority,
        true,
        &current_authority,
        &fee_config_addr,
        &self_program_id,
        FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
        &[0u8; 32],
        &new_treasury,
        tpl_fee,
        grant_fee,
    );
    let signer2 = nondet_pubkey();
    let new_auth2 = nondet_pubkey();
    let step2 = authorize_update_fee_config(
        true,
        &signer2,
        true,
        &[0u8; 32],
        &fee_config_addr,
        &self_program_id,
        0,
        &new_auth2,
        &new_treasury,
        tpl_fee,
        grant_fee,
    );
    cvlr_satisfy!(step1.is_ok() && matches!(step2, Err(FeeConfigError::FeeConfigFrozen)));
}

/// Twin (MUST FAIL): claims `authorize_update_fee_config` accepts `template_fee_lamports` above
/// `MAX_TEMPLATE_FEE_LAMPORTS`.
#[rule]
pub fn rule_kernel_fee_config_update_twin_allows_exceeding_cap() {
    let authority = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let treasury = nondet_pubkey();
    let tpl_fee: u64 = nondet();
    cvlr_assume!(tpl_fee > MAX_TEMPLATE_FEE_LAMPORTS);

    let res = authorize_update_fee_config(
        true,
        &authority,
        true,
        &authority,
        &fee_config_addr,
        &self_program_id,
        0,
        &authority,
        &treasury,
        tpl_fee,
        0,
    );
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims a permanently frozen `FeeConfig` (`current_authority == [0; 32]`) can
/// be unfrozen by a subsequent `UpdateFeeConfig`.
#[rule]
pub fn rule_kernel_fee_config_update_twin_unfreezes_frozen_config() {
    let signer = nondet_pubkey();
    let fee_config_addr = nondet_pubkey();
    let self_program_id = nondet_pubkey();
    let new_authority = nondet_pubkey();
    let treasury = nondet_pubkey();

    let res = authorize_update_fee_config(
        true,
        &signer,
        true,
        &[0u8; 32],
        &fee_config_addr,
        &self_program_id,
        0,
        &new_authority,
        &treasury,
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    );
    cvlr_assert!(res.is_ok());
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn eval_authorize_creation_fee(
    state: FeeConfigAccountState,
    kind: FeeKind,
    payer: &[u8; 32],
    payer_is_writable: bool,
    fee_config: &[u8; 32],
    self_id: &[u8; 32],
    forbidden: &[&[u8; 32]],
    has_treasury: bool,
    treasury: &[u8; 32],
    treasury_owner: &[u8; 32],
    treasury_writable: bool,
) -> Result<FeePaymentDecision, FeeConfigError> {
    let tr_opt = if has_treasury {
        Some(TreasuryAccountInfo {
            addr: treasury,
            owner: treasury_owner,
            is_writable: treasury_writable,
        })
    } else {
        None
    };
    authorize_creation_fee(
        state,
        kind,
        payer,
        payer_is_writable,
        fee_config,
        self_id,
        forbidden,
        tr_opt,
    )
}

/// Models full symbolic `Address` aliasing across `fee_config`, `treasury`, `payer`, `template`,
/// `grant`, `vault`, and `self_program_id`; proves fail-closed `resolve_fee_config_state`,
/// zero-bypass creation fee enforcement, treasury matching/writability/non-Ballista-owner/
/// non-aliasing guards, self-payment transfer skip, and `payer_is_writable` enforcement.
#[rule]
pub fn rule_kernel_creation_fee_zero_bypass_and_treasury_guards() {
    let fee_config = nondet_pubkey();
    let expected_fee_config = nondet_pubkey();
    let expected_bump: u8 = nondet();
    let fee_config_owner = nondet_pubkey();
    let self_id = nondet_pubkey();
    let fee_config_data: &[u8] = nondet_slice::<96>();

    let state_res = resolve_fee_config_state(
        &fee_config,
        &expected_fee_config,
        expected_bump,
        &fee_config_owner,
        &self_id,
        fee_config_data,
    );

    if !pubkey_eq(&fee_config, &expected_fee_config) {
        cvlr_assert!(matches!(state_res, Err(FeeConfigError::InvalidFeeConfig)));
    } else if pubkey_eq(&fee_config_owner, &SYSTEM_PROGRAM_ADDRESS) {
        if fee_config_data.is_empty() {
            cvlr_assert!(matches!(state_res, Ok(FeeConfigAccountState::Uninitialized)));
        } else {
            cvlr_assert!(matches!(state_res, Err(FeeConfigError::InvalidFeeConfig)));
        }
    } else if !pubkey_eq(&fee_config_owner, &self_id) {
        cvlr_assert!(matches!(state_res, Err(FeeConfigError::InvalidFeeConfig)));
    }

    let Ok(state) = state_res else {
        return;
    };

    if let FeeConfigAccountState::Initialized {
        treasury: cfg_tr,
        template_fee_lamports,
        grant_fee_lamports,
    } = state
    {
        cvlr_assert!(pubkey_eq(&fee_config, &expected_fee_config));
        cvlr_assert!(pubkey_eq(&fee_config_owner, &self_id));
        cvlr_assert!(!pubkey_eq(&fee_config_owner, &SYSTEM_PROGRAM_ADDRESS));
        cvlr_assert!(fee_config_data.len() == FEE_CONFIG_ACCOUNT_LEN);
        cvlr_assert!(fee_config_data[2] == expected_bump);
        cvlr_assert!(!is_zero_pubkey(&cfg_tr));
        cvlr_assert!(!pubkey_eq(&cfg_tr, &fee_config));
        cvlr_assert!(!pubkey_eq(&cfg_tr, &self_id));
        cvlr_assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
    }

    let is_grant: bool = nondet();
    let kind = if is_grant {
        FeeKind::Grant
    } else {
        FeeKind::Template
    };
    let payer = nondet_pubkey();
    let payer_is_writable: bool = nondet();
    let template = nondet_pubkey();
    let grant = nondet_pubkey();
    let vault = nondet_pubkey();
    let has_treasury: bool = nondet();
    let treasury = nondet_pubkey();
    let treasury_owner = nondet_pubkey();
    let treasury_writable: bool = nondet();

    let forbidden_template = [&template];
    let forbidden_grant = [&template, &grant, &vault];
    let forbidden: &[&[u8; 32]] = if is_grant {
        &forbidden_grant
    } else {
        &forbidden_template
    };

    let dec = eval_authorize_creation_fee(
        state,
        kind,
        &payer,
        payer_is_writable,
        &fee_config,
        &self_id,
        forbidden,
        has_treasury,
        &treasury,
        &treasury_owner,
        treasury_writable,
    );

    match state {
        FeeConfigAccountState::Uninitialized => {
            cvlr_assert!(matches!(
                dec,
                Ok(FeePaymentDecision {
                    lamports: 0,
                    should_transfer: false,
                })
            ));
        }
        FeeConfigAccountState::Initialized {
            treasury: cfg_tr,
            template_fee_lamports,
            grant_fee_lamports,
        } => {
            let (fee, max_cap) = if is_grant {
                (grant_fee_lamports, MAX_GRANT_FEE_LAMPORTS)
            } else {
                (template_fee_lamports, MAX_TEMPLATE_FEE_LAMPORTS)
            };
            if fee == 0 {
                cvlr_assert!(matches!(
                    dec,
                    Ok(FeePaymentDecision {
                        lamports: 0,
                        should_transfer: false,
                    })
                ));
            } else if let Ok(d) = dec {
                // Zero-bypass & cap bound.
                cvlr_assert!(d.lamports == fee);
                cvlr_assert!(d.lamports > 0);
                cvlr_assert!(d.lamports <= max_cap);
                // Treasury guards & full anti-aliasing.
                cvlr_assert!(has_treasury);
                cvlr_assert!(pubkey_eq(&treasury, &cfg_tr));
                cvlr_assert!(treasury_writable);
                cvlr_assert!(!is_zero_pubkey(&treasury));
                cvlr_assert!(!pubkey_eq(&treasury, &fee_config));
                cvlr_assert!(!pubkey_eq(&treasury, &self_id));
                cvlr_assert!(!pubkey_eq(&treasury_owner, &self_id));
                cvlr_assert!(!pubkey_eq(&treasury, &template));
                if is_grant {
                    cvlr_assert!(!pubkey_eq(&treasury, &grant));
                    cvlr_assert!(!pubkey_eq(&treasury, &vault));
                }
                let self_pay = pubkey_eq(&treasury, &payer);
                cvlr_assert!(d.should_transfer == !self_pay);
                if d.should_transfer {
                    cvlr_assert!(payer_is_writable);
                }
            } else {
                let forbidden_hit = pubkey_eq(&treasury, &template)
                    || (is_grant
                        && (pubkey_eq(&treasury, &grant) || pubkey_eq(&treasury, &vault)));
                let self_pay = pubkey_eq(&treasury, &payer);
                if has_treasury
                    && pubkey_eq(&treasury, &cfg_tr)
                    && treasury_writable
                    && !is_zero_pubkey(&treasury)
                    && !pubkey_eq(&treasury, &fee_config)
                    && !pubkey_eq(&treasury, &self_id)
                    && !pubkey_eq(&treasury_owner, &self_id)
                    && !forbidden_hit
                    && !self_pay
                    && !payer_is_writable
                {
                    cvlr_assert!(matches!(dec, Err(FeeConfigError::AccountNotWritable)));
                }
            }
        }
    }
}

#[rule]
pub fn rule_kernel_creation_fee_reaches_transfer_and_self_pay() {
    let cfg_tr = nondet_pubkey();
    let payer = nondet_pubkey();
    let fee_config = nondet_pubkey();
    let self_id = nondet_pubkey();
    let template = nondet_pubkey();
    let grant = nondet_pubkey();
    let vault = nondet_pubkey();
    let tr_owner = nondet_pubkey();

    let state = FeeConfigAccountState::Initialized {
        treasury: cfg_tr,
        template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
        grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
    };
    let tr = TreasuryAccountInfo {
        addr: &cfg_tr,
        owner: &tr_owner,
        is_writable: true,
    };
    let transfer_dec = authorize_creation_fee(
        state,
        FeeKind::Grant,
        &payer,
        true,
        &fee_config,
        &self_id,
        &[&template, &grant, &vault],
        Some(tr),
    );
    let self_pay_dec = authorize_creation_fee(
        state,
        FeeKind::Template,
        &cfg_tr,
        false,
        &fee_config,
        &self_id,
        &[&template],
        Some(tr),
    );
    cvlr_satisfy!(
        matches!(
            transfer_dec,
            Ok(FeePaymentDecision {
                lamports: DEFAULT_GRANT_FEE_LAMPORTS,
                should_transfer: true,
            })
        ) && matches!(
            self_pay_dec,
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: false,
            })
        )
    );
}

/// Twin (MUST FAIL): claims `authorize_creation_fee` accepts a treasury aliased to `template`.
#[rule]
pub fn rule_kernel_creation_fee_twin_allows_aliased_template_treasury() {
    let template = nondet_pubkey();
    let payer = nondet_pubkey();
    let fee_config = nondet_pubkey();
    let self_id = nondet_pubkey();
    let tr_owner = nondet_pubkey();

    let state = FeeConfigAccountState::Initialized {
        treasury: template,
        template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
        grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
    };
    let res = authorize_creation_fee(
        state,
        FeeKind::Template,
        &payer,
        true,
        &fee_config,
        &self_id,
        &[&template],
        Some(TreasuryAccountInfo {
            addr: &template,
            owner: &tr_owner,
            is_writable: true,
        }),
    );
    cvlr_assert!(res.is_ok());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_smoke_and_aliasing_checks_pass() {
        let tpl = [0x11; 32];
        let grant = [0x22; 32];
        let ro = [0x33; 32];
        let other = [0x44; 32];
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
        assert_eq!(
            authorize_vault_cpi(&[(&other, true)], Some(&tpl), Some(&grant), &[&ro]),
            Ok(())
        );
        assert_eq!(
            authorize_grant_close(true, &other, &tpl, &grant, &other, true, 100, 200),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        assert_eq!(
            authorize_grant_close(true, &tpl, &tpl, &grant, &grant, true, 0, 0),
            Err(GrantCloseError::InvalidRentRecipient)
        );
        assert_eq!(
            authorize_vault_owner_invoke(true, &tpl, &tpl, true, false),
            Err(VaultInvokeError::SelfReentryForbidden)
        );
        assert_eq!(
            check_strict_vault_gate(CAP_USES_VAULT_SIGNING | (CAP_VAULT_ELIGIBLE_REQUIREMENTS & !CAP_IMMUTABLE)),
            Err(CAP_IMMUTABLE as u16)
        );
        assert_eq!(compute_dutch_bounty(100, 200, 50, 100, 100), Some(150));
        assert_eq!(compute_dutch_bounty(201, 200, 50, 100, 100), None);
        // Normalized-divisor regime (`dur >= 1 << 63`, `shift == 0` in `divlu`).
        assert_eq!(
            compute_dutch_bounty(100, 300, 10, 1u64 << 63, 10 + (1u64 << 62)),
            Some(200)
        );
        assert_eq!(
            compute_dutch_bounty(100, 300, 10, u64::MAX, u64::MAX),
            Some(299)
        );

        // FeeConfig Refinements B & C host smoke checks.
        let fc = [0x55; 32];
        let self_id = BALLISTA_PROGRAM_ADDRESS;
        assert_eq!(
            validate_fee_config_params(0, &fc, &other, &fc, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        assert_eq!(
            validate_fee_config_params(0, &self_id, &other, &fc, &self_id, 0, 0),
            Err(FeeConfigError::InvalidFeeAuthority)
        );
        let active_state = FeeConfigAccountState::Initialized {
            treasury: other,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        };
        let tr = TreasuryAccountInfo {
            addr: &other,
            owner: &SYSTEM_PROGRAM_ADDRESS,
            is_writable: true,
        };
        assert_eq!(
            authorize_creation_fee(
                active_state,
                FeeKind::Template,
                &tpl,
                false,
                &fc,
                &self_id,
                &[&grant],
                Some(tr),
            ),
            Err(FeeConfigError::AccountNotWritable)
        );
        assert_eq!(
            authorize_creation_fee(
                active_state,
                FeeKind::Template,
                &other,
                false,
                &fc,
                &self_id,
                &[&grant],
                Some(tr),
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: false,
            })
        );
    }

    #[test]
    fn rt_host_execution_of_sound_rules() {
        // Under `--features rt`, `nondet()` returns default values; every sound rule runs without panic.
        rule_kernel_lifecycle_immutability();
        rule_kernel_run_checked_hash_and_caps();
        rule_kernel_cpi_privilege_ceiling_and_vault_signer();
        rule_kernel_strict_ro_and_template_block_aliased_writable_cpi();
        rule_kernel_vault_cpi_blocks_symbolic_aliasing();
        rule_kernel_strict_vault_gate_enforces_all_six_caps();
        rule_kernel_create_grant_authorization();
        rule_kernel_grant_run_authorization();
        rule_kernel_grant_revoke_owner_only();
        rule_kernel_grant_close_no_rent_theft_and_no_self_alias();
        rule_kernel_vault_owner_invoke_no_self_reentry_and_ceiling();
        rule_kernel_dutch_bounty_edge_cases_and_bounds();
        rule_kernel_mul64_matches_u128_product();
        rule_kernel_dutch_bounty_ramp_bounds_and_monotonicity();
        rule_kernel_dutch_bounty_full_symbolic_divisor_divlu();
        rule_kernel_canonical_decode_matches_word_len();
        rule_kernel_fee_config_init_requires_program_data_upgrade_authority();
        rule_kernel_fee_config_update_caps_authority_and_freeze();
        rule_kernel_creation_fee_zero_bypass_and_treasury_guards();
    }
}
