//! Pinocchio handler CVLR specifications for `ballista::processor::grant` (`INV-CUSTODY-03`,
//! `INV-CUSTODY-04`, `INV-CUSTODY-06`, `INV-CUSTODY-08`, `INV-FEE-07`):
//! - `revoke_grant_checked`
//! - `close_grant_checked`
//! - `validate_vault_owner_invoke_checked`
//!
//! Exercises true SVM duplicate-account pointer aliasing via `cvlr_pinocchio::{maybe_alias_slot,
//! maybe_alias_any_2}`.

use ballista::{
    error::BallistaError,
    processor::grant::{
        close_grant_checked, revoke_grant_checked, validate_vault_owner_invoke_checked,
    },
};
use ballista_common::template::{
    GrantAccount, GrantAccountHeader, EMPTY_BOUND_PARAMS_HASH, GRANT_ACCOUNT_HEADER_LEN,
    GRANT_FLAG_PUBLIC_DELEGATE, SYSTEM_PROGRAM_ADDRESS,
};
use cvlr::prelude::*;
use cvlr_pinocchio::{
    heap_views, maybe_alias_any_2, maybe_alias_slot, nondet_address, nondet_slice, AccountSlot,
};
use pinocchio::Address;

use super::util::pubkey_eq;

/// Heap slot capacity covering `GrantAccountHeader` (200 B) + inline state (`<= 16 B`).
const GRANT_SLOT_DATA: usize = GRANT_ACCOUNT_HEADER_LEN + 16;

#[inline(always)]
fn write_grant_slot(
    slot: &mut AccountSlot<GRANT_SLOT_DATA>,
    addr: Address,
    writable: bool,
    lamports: u64,
    header: &GrantAccountHeader,
) {
    slot.header.address = addr;
    slot.header.owner = ballista::ID;
    slot.header.is_writable = u8::from(writable);
    slot.header.lamports = lamports;
    slot.header.data_len = GRANT_ACCOUNT_HEADER_LEN as u64;
    slot.data[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
}

#[inline(always)]
fn sample_grant_header(owner: [u8; 32], expiry_ts: i64) -> GrantAccountHeader {
    GrantAccountHeader::new(
        250,
        251,
        GRANT_FLAG_PUBLIC_DELEGATE,
        0,
        0,
        1,
        owner,
        [0xAA; 32],
        [0xBB; 32],
        [0u8; 32],
        EMPTY_BOUND_PARAMS_HASH,
        1,
        expiry_ts,
        0,
    )
    .unwrap()
}

/// Proves `revoke_grant_checked` returning `Ok(())` enforces owner signer + header owner match,
/// writable Ballista-owned `grant_pda`, PDA verifier acceptance, and post-call
/// `GrantAccount::parse().header().is_revoked() == true` (even when `owner` may alias `grant_pda`).
#[rule]
pub fn rule_pinocchio_revoke_grant_owner_only_and_irreversible() {
    let grant_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    let owner_view = maybe_alias_slot(grant_slot);
    let accounts = heap_views([owner_view, grant_slot.view()]);

    let pre_owner_is_signer = accounts[0].is_signer();
    let pre_owner_addr = *accounts[0].address().as_array();
    let pre_grant_writable = accounts[1].is_writable();
    let pre_grant_owner = *accounts[1].owner().as_array();
    let (pre_valid, pre_hdr_owner) = match accounts[1].try_borrow() {
        Ok(d) => match GrantAccount::parse(&d) {
            Ok(parsed) => (true, *parsed.header().owner()),
            Err(_) => (false, [0u8; 32]),
        },
        Err(_) => (false, [0u8; 32]),
    };

    let pda_ok: bool = nondet();
    let res = revoke_grant_checked(accounts, |_addr, _hdr| {
        if pda_ok {
            Ok(())
        } else {
            Err(BallistaError::InvalidGrantAccount.into())
        }
    });

    if res.is_ok() {
        cvlr_assert!(pda_ok);
        cvlr_assert!(pre_owner_is_signer);
        cvlr_assert!(pre_grant_writable);
        cvlr_assert!(pubkey_eq(&pre_grant_owner, ballista::ID.as_array()));
        cvlr_assert!(pre_valid);
        cvlr_assert!(pubkey_eq(&pre_owner_addr, &pre_hdr_owner));

        let post = accounts[1].try_borrow();
        cvlr_assert!(post.is_ok());
        if let Ok(d) = post {
            let parsed = GrantAccount::parse(&d);
            cvlr_assert!(parsed.is_ok());
            if let Ok(grant) = parsed {
                cvlr_assert!(grant.header().is_revoked());
                cvlr_assert!(pubkey_eq(grant.header().owner(), &pre_hdr_owner));
            }
        }
    }
}

/// Proves `close_grant_checked` blocks self-alias lamport burn (`rent_recipient != grant_pda`),
/// prevents non-owner rent theft (`!is_owner => expiry_ts > 0 && now_ts > expiry_ts &&
/// rent_recipient == header.owner`), conserves lamports exactly (`post_rr == pre_rr + pre_grant`,
/// `post_grant == 0`), and closes `grant_pda` (`data_len == 0`, System-owned).
#[rule]
pub fn rule_pinocchio_close_grant_lamport_conservation_and_anti_self_alias() {
    let grant_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    let auth_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    let rr_view = maybe_alias_any_2(grant_slot, auth_slot);
    let accounts = heap_views([auth_slot.view(), grant_slot.view(), rr_view]);

    let pre_auth_is_signer = accounts[0].is_signer();
    let pre_auth_addr = *accounts[0].address().as_array();
    let pre_grant_addr = *accounts[1].address().as_array();
    let pre_grant_owner = *accounts[1].owner().as_array();
    let pre_grant_writable = accounts[1].is_writable();
    let pre_grant_lamports = accounts[1].lamports();
    let pre_rr_addr = *accounts[2].address().as_array();
    let pre_rr_writable = accounts[2].is_writable();
    let pre_rr_lamports = accounts[2].lamports();

    cvlr_assume!(pre_rr_lamports.checked_add(pre_grant_lamports).is_some());

    let (pre_valid, pre_hdr_owner, pre_expiry_ts) = match accounts[1].try_borrow() {
        Ok(d) => match GrantAccount::parse(&d) {
            Ok(parsed) => {
                let h = parsed.header();
                (true, *h.owner(), h.expiry_ts())
            }
            Err(_) => (false, [0u8; 32], 0),
        },
        Err(_) => (false, [0u8; 32], 0),
    };

    let pda_ok: bool = nondet();
    let now_ts: i64 = nondet();
    let res = close_grant_checked(
        accounts,
        |_addr, _hdr| {
            if pda_ok {
                Ok(())
            } else {
                Err(BallistaError::InvalidGrantAccount.into())
            }
        },
        || Ok(now_ts),
    );

    if res.is_ok() {
        cvlr_assert!(pda_ok);
        cvlr_assert!(pre_auth_is_signer);
        cvlr_assert!(pre_grant_writable);
        cvlr_assert!(pre_rr_writable);
        cvlr_assert!(pubkey_eq(&pre_grant_owner, ballista::ID.as_array()));
        cvlr_assert!(pre_valid);
        cvlr_assert!(!pubkey_eq(&pre_rr_addr, &pre_grant_addr));

        if !pubkey_eq(&pre_auth_addr, &pre_hdr_owner) {
            cvlr_assert!(pre_expiry_ts > 0);
            cvlr_assert!(now_ts > pre_expiry_ts);
            cvlr_assert!(pubkey_eq(&pre_rr_addr, &pre_hdr_owner));
        }

        // Exact lamport conservation and account closure.
        cvlr_assert!(accounts[1].lamports() == 0);
        cvlr_assert!(accounts[1].data_len() == 0);
        cvlr_assert!(pubkey_eq(
            accounts[1].owner().as_array(),
            &SYSTEM_PROGRAM_ADDRESS
        ));
        cvlr_assert!(accounts[2].lamports() == pre_rr_lamports + pre_grant_lamports);
    }
}

/// Non-vacuity reachability check for `close_grant_checked`.
#[rule]
pub fn rule_pinocchio_close_grant_reaches_ok() {
    let owner_addr = [0x11u8; 32];
    let grant_addr = Address::new_from_array([0x22u8; 32]);
    let hdr = sample_grant_header(owner_addr, 0);

    let owner_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    owner_slot.header.address = Address::new_from_array(owner_addr);
    owner_slot.header.is_signer = 1;
    owner_slot.header.is_writable = 1;
    let pre_owner_lamports: u64 = nondet();
    let pre_grant_lamports: u64 = nondet();
    cvlr_assume!(pre_owner_lamports.checked_add(pre_grant_lamports).is_some());
    owner_slot.header.lamports = pre_owner_lamports;

    let grant_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    write_grant_slot(grant_slot, grant_addr, true, pre_grant_lamports, &hdr);

    // Owner closes grant and recovers rent directly into their own wallet (real-world alias).
    let accounts = heap_views([owner_slot.view(), grant_slot.view(), owner_slot.view()]);
    let res = close_grant_checked(accounts, |_, _| Ok(()), || Ok(0));
    cvlr_satisfy!(res.is_ok());
}

/// Proves `validate_vault_owner_invoke_checked` enforces owner signer, executable non-self target
/// program, non-Ballista-owned `vault_pda == expected_vault`, explicit mask bounds, and exact
/// per-account privilege ceilings (`is_w => acct.is_writable()`, `is_s => acct.is_signer() ||
/// acct == vault_pda`) with 2 CPI accounts that may alias `vault_pda` or `owner`.
#[rule]
pub fn rule_pinocchio_vault_owner_invoke_safety_and_privilege_ceiling() {
    let owner_slot = AccountSlot::<0>::nondet();
    let vault_slot = AccountSlot::<0>::nondet();
    let target_slot = AccountSlot::<0>::nondet();
    let cpi0_view = maybe_alias_any_2(vault_slot, owner_slot);
    let cpi1_view = maybe_alias_any_2(vault_slot, owner_slot);

    let accounts = heap_views([
        owner_slot.view(),
        vault_slot.view(),
        target_slot.view(),
        cpi0_view,
        cpi1_view,
    ]);

    let expected_vault = nondet_address();
    let use_masks: bool = nondet();
    let w_mask: u64 = nondet();
    let s_mask: u64 = nondet();
    let explicit_masks = if use_masks {
        Some((w_mask, s_mask))
    } else {
        None
    };
    let cpi_data: &[u8] = nondet_slice::<64>();

    let mut emitted_count = 0usize;
    let mut e0_w = false;
    let mut e0_s = false;
    let mut e1_w = false;
    let mut e1_s = false;

    let res = validate_vault_owner_invoke_checked(
        accounts,
        &expected_vault,
        explicit_masks,
        cpi_data,
        |i, _acct, is_w, is_s| {
            emitted_count += 1;
            if i == 0 {
                e0_w = is_w;
                e0_s = is_s;
            } else if i == 1 {
                e1_w = is_w;
                e1_s = is_s;
            }
        },
    );

    if res.is_ok() {
        let owner = &accounts[0];
        let vault = &accounts[1];
        let target = &accounts[2];
        let cpi0 = &accounts[3];
        let cpi1 = &accounts[4];

        cvlr_assert!(owner.is_signer());
        cvlr_assert!(target.executable());
        cvlr_assert!(!pubkey_eq(target.address().as_array(), ballista::ID.as_array()));
        cvlr_assert!(!pubkey_eq(vault.owner().as_array(), ballista::ID.as_array()));
        cvlr_assert!(pubkey_eq(
            vault.address().as_array(),
            expected_vault.as_array()
        ));
        if use_masks {
            cvlr_assert!(((w_mask | s_mask) & !0b11u64) == 0);
        }

        cvlr_assert!(emitted_count == 2);
        if e0_w {
            cvlr_assert!(cpi0.is_writable());
        }
        if e0_s {
            cvlr_assert!(
                cpi0.is_signer() || pubkey_eq(cpi0.address().as_array(), vault.address().as_array())
            );
        }
        if e1_w {
            cvlr_assert!(cpi1.is_writable());
        }
        if e1_s {
            cvlr_assert!(
                cpi1.is_signer() || pubkey_eq(cpi1.address().as_array(), vault.address().as_array())
            );
        }
    }
}

/// Unconditional escape-hatch liveness (`INV-CUSTODY-04`): `validate_vault_owner_invoke_checked`
/// succeeds with zero grants, zero templates, zero `Clock`, and zero `FeeConfig`.
#[rule]
pub fn rule_pinocchio_vault_owner_invoke_liveness() {
    let owner_slot = AccountSlot::<0>::nondet();
    owner_slot.header.is_signer = 1;

    let vault_slot = AccountSlot::<0>::nondet();
    let expected_vault = vault_slot.header.address;
    vault_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    vault_slot.header.is_writable = 1;

    let target_slot = AccountSlot::<0>::nondet();
    target_slot.header.address = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    target_slot.header.executable = 1;

    let accounts = heap_views([
        owner_slot.view(),
        vault_slot.view(),
        target_slot.view(),
        vault_slot.view(),
    ]);
    let res = validate_vault_owner_invoke_checked(
        accounts,
        &expected_vault,
        None,
        &[],
        |_, _, _, _| {},
    );
    cvlr_satisfy!(res.is_ok());
}

/// Twin (MUST FAIL): claims `revoke_grant_checked` succeeds when signer != `header.owner`.
#[rule]
pub fn rule_twin_pinocchio_revoke_grant_allows_non_owner() {
    let real_owner = [0x11u8; 32];
    let grant_addr = Address::new_from_array([0x22u8; 32]);
    let hdr = sample_grant_header(real_owner, 0);

    let stranger_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    stranger_slot.header.is_signer = 1;
    cvlr_assume!(!pubkey_eq(stranger_slot.header.address.as_array(), &real_owner));

    let grant_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    write_grant_slot(grant_slot, grant_addr, true, 10_000, &hdr);

    let accounts = heap_views([stranger_slot.view(), grant_slot.view()]);
    let res = revoke_grant_checked(accounts, |_, _| Ok(()));
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims `close_grant_checked` succeeds when `rent_recipient` aliases `grant_pda`
/// (which would burn all rent lamports).
#[rule]
pub fn rule_twin_pinocchio_close_grant_allows_self_alias_lamport_burn() {
    let owner_addr = [0x11u8; 32];
    let grant_addr = Address::new_from_array([0x22u8; 32]);
    let hdr = sample_grant_header(owner_addr, 0);

    let owner_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    owner_slot.header.address = Address::new_from_array(owner_addr);
    owner_slot.header.is_signer = 1;

    let grant_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
    write_grant_slot(grant_slot, grant_addr, true, 10_000, &hdr);

    // `rent_recipient` is the exact same `AccountSlot` as `grant_pda`.
    let accounts = heap_views([owner_slot.view(), grant_slot.view(), grant_slot.view()]);
    let res = close_grant_checked(accounts, |_, _| Ok(()), || Ok(0));
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims `validate_vault_owner_invoke_checked` allows `target_program == ballista::ID`.
#[rule]
pub fn rule_twin_pinocchio_vault_owner_invoke_allows_self_reentry() {
    let owner_slot = AccountSlot::<0>::nondet();
    owner_slot.header.is_signer = 1;

    let vault_slot = AccountSlot::<0>::nondet();
    let expected_vault = vault_slot.header.address;
    vault_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);

    let target_slot = AccountSlot::<0>::nondet();
    target_slot.header.address = ballista::ID;
    target_slot.header.executable = 1;

    let accounts = heap_views([owner_slot.view(), vault_slot.view(), target_slot.view()]);
    let res = validate_vault_owner_invoke_checked(
        accounts,
        &expected_vault,
        None,
        &[],
        |_, _, _, _| {},
    );
    cvlr_assert!(res.is_ok());
}

#[cfg(all(test, feature = "rt"))]
mod tests {
    use super::*;
    use pinocchio::error::ProgramError;

    #[test]
    fn rt_sound_grant_rules_run_without_panic() {
        rule_pinocchio_revoke_grant_owner_only_and_irreversible();
        rule_pinocchio_close_grant_lamport_conservation_and_anti_self_alias();
        rule_pinocchio_vault_owner_invoke_safety_and_privilege_ceiling();
    }

    #[test]
    fn revoke_grant_checked_enforces_owner_only_and_persists_revoked_flag() {
        let owner = [0x11; 32];
        let stranger = [0x99; 32];
        let grant_addr = Address::new_from_array([0x22; 32]);
        let hdr = sample_grant_header(owner, 0);

        let owner_s = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        owner_s.header.address = Address::new_from_array(owner);
        owner_s.header.is_signer = 1;

        let owner_ns = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        owner_ns.header.address = Address::new_from_array(owner);
        owner_ns.header.is_signer = 0;

        let stranger_s = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        stranger_s.header.address = Address::new_from_array(stranger);
        stranger_s.header.is_signer = 1;

        let grant = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        write_grant_slot(grant, grant_addr, true, 5_000, &hdr);

        // CUST-08: non-owner MUST be rejected and MUST NOT set revoked flag.
        let non_owner_accts = heap_views([stranger_s.view(), grant.view()]);
        assert_eq!(
            revoke_grant_checked(non_owner_accts, |_, _| Ok(())),
            Err(BallistaError::InvalidGrantOwner.into())
        );
        assert!(!GrantAccount::parse(&grant.data[..GRANT_ACCOUNT_HEADER_LEN])
            .unwrap()
            .header()
            .is_revoked());

        // Non-signer owner MUST be rejected.
        let ns_accts = heap_views([owner_ns.view(), grant.view()]);
        assert_eq!(
            revoke_grant_checked(ns_accts, |_, _| Ok(())),
            Err(ProgramError::MissingRequiredSignature)
        );

        // CUST-08: owner revoke succeeds AND sets `is_revoked() == true`.
        let ok_accts = heap_views([owner_s.view(), grant.view()]);
        assert_eq!(revoke_grant_checked(ok_accts, |_, _| Ok(())), Ok(()));
        let post_data = ok_accts[1].try_borrow().unwrap();
        assert!(
            GrantAccount::parse(&post_data)
                .unwrap()
                .header()
                .is_revoked(),
            "revoke_grant_checked MUST set GRANT_FLAG_REVOKED"
        );
    }

    #[test]
    fn close_grant_checked_blocks_self_alias_rent_theft_and_conserves_lamports() {
        let owner = [0x11; 32];
        let keeper = [0x77; 32];
        let grant_addr = Address::new_from_array([0x22; 32]);
        let hdr = sample_grant_header(owner, 1_000);

        let owner_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        owner_slot.header.address = Address::new_from_array(owner);
        owner_slot.header.is_signer = 1;
        owner_slot.header.is_writable = 1;
        owner_slot.header.lamports = 3_000;

        let keeper_slot = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        keeper_slot.header.address = Address::new_from_array(keeper);
        keeper_slot.header.is_signer = 1;
        keeper_slot.header.is_writable = 1;
        keeper_slot.header.lamports = 1_000;

        let grant = AccountSlot::<GRANT_SLOT_DATA>::nondet();
        write_grant_slot(grant, grant_addr, true, 5_000, &hdr);

        // CUST-07: self-aliased `rent_recipient == grant_pda` MUST fail and keep lamports intact.
        let self_alias = heap_views([owner_slot.view(), grant.view(), grant.view()]);
        assert_eq!(
            close_grant_checked(self_alias, |_, _| Ok(()), || Ok(0)),
            Err(BallistaError::InvalidRentRecipient.into())
        );
        assert_eq!(grant.header.lamports, 5_000);

        // Non-owner before expiry MUST fail with GrantNotExpired.
        let early = heap_views([keeper_slot.view(), grant.view(), owner_slot.view()]);
        assert_eq!(
            close_grant_checked(early, |_, _| Ok(()), || Ok(1_000)),
            Err(BallistaError::GrantNotExpired.into())
        );

        // Non-owner after expiry redirecting rent to keeper MUST fail with InvalidRentRecipient.
        let steal = heap_views([keeper_slot.view(), grant.view(), keeper_slot.view()]);
        assert_eq!(
            close_grant_checked(steal, |_, _| Ok(()), || Ok(1_001)),
            Err(BallistaError::InvalidRentRecipient.into())
        );

        // Non-owner after expiry sweeping rent to owner succeeds with exact lamport conservation.
        let sweep = heap_views([keeper_slot.view(), grant.view(), owner_slot.view()]);
        assert_eq!(close_grant_checked(sweep, |_, _| Ok(()), || Ok(1_001)), Ok(()));
        assert_eq!(sweep[1].lamports(), 0);
        assert_eq!(sweep[1].data_len(), 0);
        assert_eq!(sweep[1].owner().as_array(), &SYSTEM_PROGRAM_ADDRESS);
        assert_eq!(sweep[2].lamports(), 8_000);
    }

    #[test]
    fn vault_owner_invoke_checked_blocks_self_reentry_ballista_vault_and_escalation() {
        let owner_addr = Address::new_from_array([0x11; 32]);
        let vault_addr = Address::new_from_array([0x22; 32]);
        let target_addr = Address::new_from_array([0x33; 32]);
        let extra_addr = Address::new_from_array([0x44; 32]);

        let owner = AccountSlot::<0>::nondet();
        owner.header.address = owner_addr;
        owner.header.is_signer = 1;

        let vault_ok = AccountSlot::<0>::nondet();
        vault_ok.header.address = vault_addr;
        vault_ok.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        vault_ok.header.is_writable = 1;

        let vault_ballista = AccountSlot::<0>::nondet();
        vault_ballista.header.address = vault_addr;
        vault_ballista.header.owner = ballista::ID;

        let target_ok = AccountSlot::<0>::nondet();
        target_ok.header.address = target_addr;
        target_ok.header.executable = 1;

        let target_self = AccountSlot::<0>::nondet();
        target_self.header.address = ballista::ID;
        target_self.header.executable = 1;

        let extra_ro = AccountSlot::<0>::nondet();
        extra_ro.header.address = extra_addr;
        extra_ro.header.is_signer = 0;
        extra_ro.header.is_writable = 0;

        // CUST-03: target == ballista::ID MUST fail with SelfReentryForbidden.
        let self_reentry = heap_views([owner.view(), vault_ok.view(), target_self.view()]);
        assert_eq!(
            validate_vault_owner_invoke_checked(
                self_reentry,
                &vault_addr,
                None,
                &[],
                |_, _, _, _| {},
            ),
            Err(BallistaError::SelfReentryForbidden.into())
        );

        // CUST-04: vault owned by ballista::ID MUST fail with InvalidVaultAccount.
        let ballista_vault = heap_views([owner.view(), vault_ballista.view(), target_ok.view()]);
        assert_eq!(
            validate_vault_owner_invoke_checked(
                ballista_vault,
                &vault_addr,
                None,
                &[],
                |_, _, _, _| {},
            ),
            Err(BallistaError::InvalidVaultAccount.into())
        );

        // Valid invoke with vault_pda aliased as CPI account 0 and readonly extra as CPI account 1.
        let valid = heap_views([
            owner.view(),
            vault_ok.view(),
            target_ok.view(),
            vault_ok.view(),
            extra_ro.view(),
        ]);
        let mut emitted = [(false, false); 2];
        assert_eq!(
            validate_vault_owner_invoke_checked(
                valid,
                &vault_addr,
                None,
                &[1, 2, 3],
                |i, _, w, s| emitted[i] = (w, s),
            ),
            Ok(())
        );
        assert_eq!(emitted[0], (true, true)); // vault_pda signed + writable
        assert_eq!(emitted[1], (false, false));

        // Explicit mask requesting writable or signer on readonly non-signer extra MUST fail.
        assert_eq!(
            validate_vault_owner_invoke_checked(
                valid,
                &vault_addr,
                Some((0b10, 0)),
                &[],
                |_, _, _, _| {},
            ),
            Err(BallistaError::AccountNotWritable.into())
        );
        assert_eq!(
            validate_vault_owner_invoke_checked(
                valid,
                &vault_addr,
                Some((0, 0b10)),
                &[],
                |_, _, _, _| {},
            ),
            Err(ProgramError::MissingRequiredSignature)
        );
    }
}
