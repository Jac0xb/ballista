//! Pinocchio handler CVLR specifications for `ballista::processor::fee` (`INV-FEE-01..06`,
//! `INV-CUSTODY-08`):
//! - `validate_init_fee_config_checked`
//! - `update_fee_config_checked`
//! - `prepare_creation_fee_checked`
//!
//! Exercises true SVM duplicate-account pointer aliasing via `cvlr_pinocchio::{maybe_alias_slot,
//! maybe_alias_any_2}`.

use ballista::{
    error::BallistaError,
    processor::fee::{
        prepare_creation_fee_checked, update_fee_config_checked, validate_init_fee_config_checked,
    },
};
use ballista_common::{
    instruction::{FEE_UPDATE_FLAGS_MASK, FEE_UPDATE_FLAG_FREEZE_AUTHORITY},
    kernel::{FeeKind, FeePaymentDecision},
    template::{
        FeeConfigAccount, FeeConfigHeader, BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
        DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS, FEE_CONFIG_ACCOUNT_LEN,
        MAX_GRANT_FEE_LAMPORTS, MAX_TEMPLATE_FEE_LAMPORTS, PROGRAM_DATA_HEADER_LEN,
        SYSTEM_PROGRAM_ADDRESS, UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
    },
};
use cvlr::prelude::*;
use cvlr_pinocchio::{
    heap_views, maybe_alias_any_2, maybe_alias_slot, nondet_address, AccountSlot,
};
use pinocchio::{AccountView, Address};

use super::util::{is_zero_pubkey, nondet_pubkey, pubkey_eq, slice32_eq_pubkey};

/// Uniform heap slot capacity (`>= FEE_CONFIG_ACCOUNT_LEN = 88` and `>= PROGRAM_DATA_HEADER_LEN = 45`).
const FEE_SLOT_DATA: usize = 96;

#[inline(always)]
fn program_data_matches(bytes: &[u8], authority: &[u8; 32]) -> bool {
    bytes.len() >= PROGRAM_DATA_HEADER_LEN
        && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            == UPGRADEABLE_LOADER_STATE_PROGRAM_DATA
        && bytes[12] == 1
        && slice32_eq_pubkey(bytes, 13, authority)
}

#[inline(always)]
fn write_program_data_slot(slot: &mut AccountSlot<FEE_SLOT_DATA>, authority: &[u8; 32]) {
    slot.header.owner = Address::new_from_array(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS);
    slot.header.data_len = PROGRAM_DATA_HEADER_LEN as u64;
    let disc = UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes();
    slot.data[0] = disc[0];
    slot.data[1] = disc[1];
    slot.data[2] = disc[2];
    slot.data[3] = disc[3];
    slot.data[12] = 1;
    slot.data[13..45].copy_from_slice(authority);
}

#[inline(always)]
fn write_fee_config_slot(
    slot: &mut AccountSlot<FEE_SLOT_DATA>,
    addr: Address,
    writable: bool,
    header: &FeeConfigHeader,
) {
    slot.header.address = addr;
    slot.header.owner = ballista::ID;
    slot.header.is_writable = u8::from(writable);
    slot.header.data_len = FEE_CONFIG_ACCOUNT_LEN as u64;
    slot.data[..FEE_CONFIG_ACCOUNT_LEN].copy_from_slice(header.as_bytes());
}

/// Proves `validate_init_fee_config_checked` enforces System Program address + executable flag,
/// BPF Loader Upgradeable v3 `ProgramData` upgrade authority match, `payer` signer + writable +
/// anti-alias with `fee_config`, uninitialized writable `fee_config` PDA, hard fee caps,
/// non-bricking authority, valid treasury, and the `FREEZE_AUTHORITY <=> authority == [0; 32]`
/// biconditional under duplicate-account aliasing (`payer` may alias `upgrade_authority` or
/// `fee_config`).
#[rule]
pub fn rule_pinocchio_init_fee_config_safety() {
    let upgrade_authority_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let fee_config_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let payer_view = maybe_alias_any_2(upgrade_authority_slot, fee_config_slot);
    let program_data_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let system_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();

    let accounts = heap_views([
        upgrade_authority_slot.view(),
        payer_view,
        program_data_slot.view(),
        fee_config_slot.view(),
        system_slot.view(),
    ]);

    let expected_program_data = nondet_address();
    let expected_fee_config = nondet_address();
    let fee_bump: u8 = nondet();
    let flags: u8 = nondet();
    let authority = nondet_pubkey();
    let treasury = nondet_pubkey();
    let template_fee_lamports: u64 = nondet();
    let grant_fee_lamports: u64 = nondet();

    let res = validate_init_fee_config_checked(
        accounts,
        &expected_program_data,
        &expected_fee_config,
        fee_bump,
        flags,
        &authority,
        &treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );

    if let Ok(header) = res {
        let ua = &accounts[0];
        let payer = &accounts[1];
        let pd = &accounts[2];
        let fc = &accounts[3];
        let sys = &accounts[4];

        cvlr_assert!(pubkey_eq(sys.address().as_array(), &SYSTEM_PROGRAM_ADDRESS));
        cvlr_assert!(sys.executable());

        cvlr_assert!(ua.is_signer());
        cvlr_assert!(payer.is_signer());
        cvlr_assert!(payer.is_writable());
        cvlr_assert!(!pubkey_eq(payer.address().as_array(), fc.address().as_array()));

        cvlr_assert!(pubkey_eq(
            pd.address().as_array(),
            expected_program_data.as_array()
        ));
        cvlr_assert!(pubkey_eq(
            pd.owner().as_array(),
            &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
        ));
        let pd_ok = match pd.try_borrow() {
            Ok(bytes) => program_data_matches(&bytes, ua.address().as_array()),
            Err(_) => false,
        };
        cvlr_assert!(pd_ok);

        cvlr_assert!(pubkey_eq(
            fc.address().as_array(),
            expected_fee_config.as_array()
        ));
        cvlr_assert!(fc.is_writable());
        cvlr_assert!(pubkey_eq(fc.owner().as_array(), &SYSTEM_PROGRAM_ADDRESS));
        cvlr_assert!(fc.data_len() == 0);

        cvlr_assert!((flags & !FEE_UPDATE_FLAGS_MASK) == 0);
        let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
        let zero_auth = is_zero_pubkey(&authority);
        cvlr_assert!(freeze == zero_auth);
        if !zero_auth {
            cvlr_assert!(!pubkey_eq(&authority, fc.address().as_array()));
            cvlr_assert!(!pubkey_eq(&authority, ballista::ID.as_array()));
        }

        cvlr_assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
        cvlr_assert!(!is_zero_pubkey(&treasury));
        cvlr_assert!(!pubkey_eq(&treasury, fc.address().as_array()));
        cvlr_assert!(!pubkey_eq(&treasury, ballista::ID.as_array()));

        cvlr_assert!(header.bump() == fee_bump);
        cvlr_assert!(pubkey_eq(header.authority(), &authority));
        cvlr_assert!(pubkey_eq(header.treasury(), &treasury));
        cvlr_assert!(header.template_fee_lamports() == template_fee_lamports);
        cvlr_assert!(header.grant_fee_lamports() == grant_fee_lamports);
        cvlr_assert!(header.is_frozen() == freeze);
    }
}

/// Non-vacuity reachability check for `validate_init_fee_config_checked`.
#[rule]
pub fn rule_pinocchio_init_fee_config_reaches_ok() {
    let ua_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    ua_slot.header.is_signer = 1;
    let ua_addr = *ua_slot.header.address.as_array();

    let payer_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    payer_slot.header.is_signer = 1;
    payer_slot.header.is_writable = 1;

    let pd_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let expected_pd = pd_slot.header.address;
    write_program_data_slot(pd_slot, &ua_addr);

    let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let expected_fc = fc_slot.header.address;
    fc_slot.header.is_writable = 1;
    fc_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    fc_slot.header.data_len = 0;

    let sys_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    sys_slot.header.address = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    sys_slot.header.executable = 1;
    sys_slot.header.data_len = 0;

    let accounts = heap_views([
        ua_slot.view(),
        payer_slot.view(),
        pd_slot.view(),
        fc_slot.view(),
        sys_slot.view(),
    ]);

    let fee_bump: u8 = nondet();
    let authority = nondet_pubkey();
    let treasury = nondet_pubkey();
    let template_fee_lamports: u64 = nondet();
    let grant_fee_lamports: u64 = nondet();

    let res = validate_init_fee_config_checked(
        accounts,
        &expected_pd,
        &expected_fc,
        fee_bump,
        0,
        &authority,
        &treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );
    cvlr_satisfy!(res.is_ok());
}

/// Proves `update_fee_config_checked` enforces authority signature + stored authority match,
/// canonical PDA + bump, caps, non-bricking authority, valid treasury, exact in-place header
/// mutation, AND 2-step freeze irreversibility (a second call after `FREEZE_AUTHORITY` ALWAYS
/// fails with `FeeConfigFrozen`), allowing `authority` to alias `fee_config`.
#[rule]
pub fn rule_pinocchio_update_fee_config_safety() {
    let fee_config_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let authority_view = maybe_alias_slot(fee_config_slot);
    let accounts = heap_views([authority_view, fee_config_slot.view()]);

    let expected_fee_config = nondet_address();
    let expected_bump: u8 = nondet();
    let flags: u8 = nondet();
    let new_authority = nondet_pubkey();
    let new_treasury = nondet_pubkey();
    let template_fee_lamports: u64 = nondet();
    let grant_fee_lamports: u64 = nondet();

    let pre_auth_is_signer = accounts[0].is_signer();
    let pre_auth_addr = *accounts[0].address().as_array();
    let pre_fc_writable = accounts[1].is_writable();
    let pre_fc_addr = *accounts[1].address().as_array();
    let pre_fc_owner = *accounts[1].owner().as_array();
    let (pre_valid_hdr, pre_bump, pre_hdr_auth) = match accounts[1].try_borrow() {
        Ok(d) => match FeeConfigAccount::parse(&d) {
            Ok(parsed) => (true, parsed.header().bump(), *parsed.header().authority()),
            Err(_) => (false, 0u8, [0u8; 32]),
        },
        Err(_) => (false, 0u8, [0u8; 32]),
    };

    let res1 = update_fee_config_checked(
        accounts,
        &expected_fee_config,
        expected_bump,
        flags,
        &new_authority,
        &new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );

    if res1.is_ok() {
        cvlr_assert!(pre_auth_is_signer);
        cvlr_assert!(pre_fc_writable);
        cvlr_assert!(pubkey_eq(&pre_fc_addr, expected_fee_config.as_array()));
        cvlr_assert!(pubkey_eq(&pre_fc_owner, ballista::ID.as_array()));
        cvlr_assert!(pre_valid_hdr);
        cvlr_assert!(pre_bump == expected_bump);
        cvlr_assert!(!is_zero_pubkey(&pre_hdr_auth));
        cvlr_assert!(pubkey_eq(&pre_auth_addr, &pre_hdr_auth));

        cvlr_assert!((flags & !FEE_UPDATE_FLAGS_MASK) == 0);
        let freeze = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) != 0;
        let zero_new = is_zero_pubkey(&new_authority);
        cvlr_assert!(freeze == zero_new);
        if !zero_new {
            cvlr_assert!(!pubkey_eq(&new_authority, &pre_fc_addr));
            cvlr_assert!(!pubkey_eq(&new_authority, ballista::ID.as_array()));
        }
        cvlr_assert!(template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS);
        cvlr_assert!(!is_zero_pubkey(&new_treasury));
        cvlr_assert!(!pubkey_eq(&new_treasury, &pre_fc_addr));
        cvlr_assert!(!pubkey_eq(&new_treasury, ballista::ID.as_array()));

        // Verify exact in-place header update.
        {
            let post_data = accounts[1].try_borrow();
            cvlr_assert!(post_data.is_ok());
            if let Ok(d) = post_data {
                let parsed = FeeConfigAccount::parse(&d);
                cvlr_assert!(parsed.is_ok());
                if let Ok(fc) = parsed {
                    let h = fc.header();
                    cvlr_assert!(h.bump() == expected_bump);
                    cvlr_assert!(pubkey_eq(h.authority(), &new_authority));
                    cvlr_assert!(pubkey_eq(h.treasury(), &new_treasury));
                    cvlr_assert!(h.template_fee_lamports() == template_fee_lamports);
                    cvlr_assert!(h.grant_fee_lamports() == grant_fee_lamports);
                    cvlr_assert!(h.is_frozen() == freeze);
                }
            }
        }

        // 2-step freeze irreversibility: after freezing, any subsequent update MUST fail.
        if freeze {
            let auth2_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
            let auth2_is_signer = auth2_slot.header.is_signer != 0;
            let accounts2 = heap_views([auth2_slot.view(), fee_config_slot.view()]);
            let flags2: u8 = nondet();
            let new_auth2 = nondet_pubkey();
            let new_tr2 = nondet_pubkey();
            let tpl2: u64 = nondet();
            let gr2: u64 = nondet();
            let res2 = update_fee_config_checked(
                accounts2,
                &expected_fee_config,
                expected_bump,
                flags2,
                &new_auth2,
                &new_tr2,
                tpl2,
                gr2,
            );
            cvlr_assert!(res2.is_err());
            if auth2_is_signer {
                cvlr_assert!(res2 == Err(BallistaError::FeeConfigFrozen.into()));
            }
        }
    }
}

#[inline(never)]
fn eval_prepare_creation_fee(
    fc_view: &AccountView,
    treasury_view: Option<&AccountView>,
    expected_fee_config: &Address,
    expected_bump: u8,
    kind: FeeKind,
    payer_view: &AccountView,
    forbidden: &[&[u8; 32]],
) -> (bool, u64, bool) {
    match prepare_creation_fee_checked(
        fc_view,
        treasury_view,
        expected_fee_config,
        expected_bump,
        kind,
        payer_view,
        forbidden,
    ) {
        Ok(dec) => (true, dec.lamports, dec.should_transfer),
        Err(_) => (false, 0, false),
    }
}

/// Proves `prepare_creation_fee_checked` fails closed on corrupt/wrong-PDA/wrong-owner/wrong-bump
/// `fee_config`, never yields `lamports == 0` on an initialized `FeeConfig` with `fee > 0`,
/// rejects aliased/readonly/Ballista-owned `treasury`, requires writable `payer` when transferring,
/// and sets `should_transfer == false` on self-payment (`payer == treasury`).
#[rule]
pub fn rule_pinocchio_prepare_creation_fee_zero_bypass_and_aliasing() {
    let fee_config_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let payer_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let has_treasury: bool = nondet();
    let treasury_view: AccountView = maybe_alias_any_2(fee_config_slot, payer_slot);

    let fc_view = fee_config_slot.view();
    let payer_view = payer_slot.view();

    let expected_fee_config = nondet_address();
    let expected_bump: u8 = nondet();
    let kind = if nondet::<bool>() {
        FeeKind::Template
    } else {
        FeeKind::Grant
    };
    let forbidden0 = nondet_pubkey();
    let forbidden1 = nondet_pubkey();

    let fc_addr = *fc_view.address().as_array();
    let fc_owner = *fc_view.owner().as_array();
    let fc_addr_matches = pubkey_eq(&fc_addr, expected_fee_config.as_array());
    let fc_is_sys_empty = pubkey_eq(&fc_owner, &SYSTEM_PROGRAM_ADDRESS) && fc_view.data_len() == 0;
    let (fc_is_init_valid, hdr_treasury, hdr_tpl_fee, hdr_grant_fee) =
        if pubkey_eq(&fc_owner, ballista::ID.as_array()) {
            match fc_view.try_borrow() {
                Ok(d) => match FeeConfigAccount::parse(&d) {
                    Ok(parsed) => {
                        let h = parsed.header();
                        let tr = *h.treasury();
                        let ok = h.bump() == expected_bump
                            && !pubkey_eq(&tr, &fc_addr)
                            && !pubkey_eq(&tr, ballista::ID.as_array());
                        (ok, tr, h.template_fee_lamports(), h.grant_fee_lamports())
                    }
                    Err(_) => (false, [0u8; 32], 0, 0),
                },
                Err(_) => (false, [0u8; 32], 0, 0),
            }
        } else {
            (false, [0u8; 32], 0, 0)
        };

    let treasury_opt = if has_treasury {
        Some(&treasury_view)
    } else {
        None
    };
    let (ok, lamports, should_transfer) = eval_prepare_creation_fee(
        &fc_view,
        treasury_opt,
        &expected_fee_config,
        expected_bump,
        kind,
        &payer_view,
        &[&forbidden0, &forbidden1],
    );

    if ok {
        cvlr_assert!(fc_addr_matches);
        cvlr_assert!(fc_is_sys_empty || fc_is_init_valid);
        if fc_is_sys_empty {
            cvlr_assert!(lamports == 0);
            cvlr_assert!(!should_transfer);
        } else {
            let (expected_fee, cap) = match kind {
                FeeKind::Template => (hdr_tpl_fee, MAX_TEMPLATE_FEE_LAMPORTS),
                FeeKind::Grant => (hdr_grant_fee, MAX_GRANT_FEE_LAMPORTS),
            };
            cvlr_assert!(lamports == expected_fee);
            cvlr_assert!(lamports <= cap);
            if expected_fee == 0 {
                cvlr_assert!(!should_transfer);
            } else {
                cvlr_assert!(has_treasury);
                let tr = &treasury_view;
                let tr_addr = tr.address().as_array();
                cvlr_assert!(pubkey_eq(tr_addr, &hdr_treasury));
                cvlr_assert!(tr.is_writable());
                cvlr_assert!(!pubkey_eq(tr.owner().as_array(), ballista::ID.as_array()));
                cvlr_assert!(!pubkey_eq(tr_addr, &fc_addr));
                cvlr_assert!(!pubkey_eq(tr_addr, ballista::ID.as_array()));
                cvlr_assert!(!pubkey_eq(tr_addr, &forbidden0));
                cvlr_assert!(!pubkey_eq(tr_addr, &forbidden1));
                let self_pay = pubkey_eq(payer_view.address().as_array(), tr_addr);
                cvlr_assert!(should_transfer == !self_pay);
                if should_transfer {
                    cvlr_assert!(payer_view.is_writable());
                }
            }
        }
    }
}

/// Twin (MUST FAIL): claims `validate_init_fee_config_checked` accepts a `program_data` account
/// not owned by BPF Loader Upgradeable v3.
#[rule]
pub fn rule_twin_pinocchio_init_fee_config_accepts_wrong_program_data() {
    let ua_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    ua_slot.header.is_signer = 1;
    let ua_addr = *ua_slot.header.address.as_array();

    let payer_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    payer_slot.header.is_signer = 1;
    payer_slot.header.is_writable = 1;

    let pd_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let expected_pd = pd_slot.header.address;
    write_program_data_slot(pd_slot, &ua_addr);
    let bad_owner = nondet_address();
    cvlr_assume!(!pubkey_eq(
        bad_owner.as_array(),
        &BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
    ));
    pd_slot.header.owner = bad_owner;

    let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    let expected_fc = fc_slot.header.address;
    fc_slot.header.is_writable = 1;
    fc_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    fc_slot.header.data_len = 0;

    let sys_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    sys_slot.header.address = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
    sys_slot.header.executable = 1;
    sys_slot.header.data_len = 0;

    let accounts = heap_views([
        ua_slot.view(),
        payer_slot.view(),
        pd_slot.view(),
        fc_slot.view(),
        sys_slot.view(),
    ]);

    let authority = nondet_pubkey();
    let treasury = nondet_pubkey();
    let res = validate_init_fee_config_checked(
        accounts,
        &expected_pd,
        &expected_fc,
        255,
        0,
        &authority,
        &treasury,
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    );
    cvlr_assert!(res.is_ok());
}

/// Twin (MUST FAIL): claims a second `update_fee_config_checked` succeeds after freezing.
#[rule]
pub fn rule_twin_pinocchio_update_fee_config_allows_frozen_mutation() {
    let auth1_addr = [0x11u8; 32];
    let tr1_addr = [0x22u8; 32];
    let fc_addr = Address::new_from_array([0x33u8; 32]);
    let bump = 250u8;

    let hdr = FeeConfigHeader::new(
        bump,
        auth1_addr,
        tr1_addr,
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    )
    .unwrap();

    let auth1_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    auth1_slot.header.address = Address::new_from_array(auth1_addr);
    auth1_slot.header.is_signer = 1;

    let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    write_fee_config_slot(fc_slot, fc_addr, true, &hdr);

    let accounts1 = heap_views([auth1_slot.view(), fc_slot.view()]);
    let step1 = update_fee_config_checked(
        accounts1,
        &fc_addr,
        bump,
        FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
        &[0u8; 32],
        &tr1_addr,
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    );
    cvlr_assume!(step1.is_ok());

    let auth2_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    auth2_slot.header.is_signer = 1;
    let accounts2 = heap_views([auth2_slot.view(), fc_slot.view()]);
    let new_auth2 = nondet_pubkey();
    let new_tr2 = nondet_pubkey();
    let step2 = update_fee_config_checked(
        accounts2,
        &fc_addr,
        bump,
        0,
        &new_auth2,
        &new_tr2,
        0,
        0,
    );
    cvlr_assert!(step2.is_ok());
}

/// Twin (MUST FAIL): claims `prepare_creation_fee_checked` authorizes a transfer when `treasury`
/// aliases `fee_config`.
#[rule]
pub fn rule_twin_pinocchio_prepare_creation_fee_allows_aliased_treasury() {
    let auth_addr = [0x11u8; 32];
    let fc_addr = Address::new_from_array([0x33u8; 32]);
    let bump = 250u8;
    let hdr = FeeConfigHeader::new(
        bump,
        auth_addr,
        fc_addr.to_bytes(),
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    )
    .unwrap();

    let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    write_fee_config_slot(fc_slot, fc_addr, true, &hdr);

    let payer_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
    payer_slot.header.address = Address::new_from_array([0x44u8; 32]);
    payer_slot.header.is_writable = 1;

    let fc_view = fc_slot.view();
    let tr_alias_view = fc_slot.view();
    let payer_view = payer_slot.view();

    let res = prepare_creation_fee_checked(
        &fc_view,
        Some(&tr_alias_view),
        &fc_addr,
        bump,
        FeeKind::Template,
        &payer_view,
        &[],
    );
    cvlr_assert!(matches!(
        res,
        Ok(FeePaymentDecision {
            should_transfer: true,
            ..
        })
    ));
}

#[cfg(all(test, feature = "rt"))]
mod tests {
    use super::*;
    use pinocchio::error::ProgramError;

    fn mk_init_accounts(
        ua_addr: [u8; 32],
        payer_addr: [u8; 32],
        pd_addr: [u8; 32],
        fc_addr: [u8; 32],
        pd_owner: [u8; 32],
        sys_exec: bool,
    ) -> &'static mut [AccountView; 5] {
        let ua = AccountSlot::<FEE_SLOT_DATA>::nondet();
        ua.header.address = Address::new_from_array(ua_addr);
        ua.header.is_signer = 1;

        let payer = AccountSlot::<FEE_SLOT_DATA>::nondet();
        payer.header.address = Address::new_from_array(payer_addr);
        payer.header.is_signer = 1;
        payer.header.is_writable = 1;

        let pd = AccountSlot::<FEE_SLOT_DATA>::nondet();
        pd.header.address = Address::new_from_array(pd_addr);
        write_program_data_slot(pd, &ua_addr);
        pd.header.owner = Address::new_from_array(pd_owner);

        let fc = AccountSlot::<FEE_SLOT_DATA>::nondet();
        fc.header.address = Address::new_from_array(fc_addr);
        fc.header.is_writable = 1;
        fc.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        fc.header.data_len = 0;

        let sys = AccountSlot::<FEE_SLOT_DATA>::nondet();
        sys.header.address = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        sys.header.executable = u8::from(sys_exec);
        sys.header.data_len = 0;

        heap_views([ua.view(), payer.view(), pd.view(), fc.view(), sys.view()])
    }

    #[test]
    fn rt_sound_fee_rules_run_without_panic() {
        rule_pinocchio_init_fee_config_safety();
        rule_pinocchio_update_fee_config_safety();
        rule_pinocchio_prepare_creation_fee_zero_bypass_and_aliasing();
    }

    #[test]
    fn init_fee_config_checked_enforces_system_executable_program_data_caps_and_aliasing() {
        let ua = [0x11; 32];
        let payer = [0x22; 32];
        let pd = [0x33; 32];
        let fc = [0x44; 32];
        let tr = [0x55; 32];
        let pd_addr = Address::new_from_array(pd);
        let fc_addr = Address::new_from_array(fc);

        // Happy path.
        let ok_accts = mk_init_accounts(ua, payer, pd, fc, BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, true);
        let hdr = validate_init_fee_config_checked(
            ok_accts,
            &pd_addr,
            &fc_addr,
            254,
            0,
            &ua,
            &tr,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .expect("valid init");
        assert_eq!(hdr.bump(), 254);
        assert_eq!(hdr.authority(), &ua);
        assert_eq!(hdr.treasury(), &tr);

        // FEE-08: non-executable system_program MUST fail with IncorrectProgramId.
        let non_exec_sys = mk_init_accounts(ua, payer, pd, fc, BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, false);
        assert_eq!(
            validate_init_fee_config_checked(
                non_exec_sys,
                &pd_addr,
                &fc_addr,
                254,
                0,
                &ua,
                &tr,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Err(ProgramError::IncorrectProgramId)
        );

        // FEE-05: wrong program_data owner MUST fail with InvalidFeeAuthority.
        let bad_pd_owner = mk_init_accounts(ua, payer, pd, fc, SYSTEM_PROGRAM_ADDRESS, true);
        assert_eq!(
            validate_init_fee_config_checked(
                bad_pd_owner,
                &pd_addr,
                &fc_addr,
                254,
                0,
                &ua,
                &tr,
                DEFAULT_TEMPLATE_FEE_LAMPORTS,
                DEFAULT_GRANT_FEE_LAMPORTS,
            ),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        // FEE-03 & FEE-04: exact cap + 1 rejections.
        assert_eq!(
            validate_init_fee_config_checked(
                ok_accts,
                &pd_addr,
                &fc_addr,
                254,
                0,
                &ua,
                &tr,
                MAX_TEMPLATE_FEE_LAMPORTS + 1,
                0,
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );
        assert_eq!(
            validate_init_fee_config_checked(
                ok_accts,
                &pd_addr,
                &fc_addr,
                254,
                0,
                &ua,
                &tr,
                0,
                MAX_GRANT_FEE_LAMPORTS + 1,
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );

        // True pointer alias: payer == fee_config MUST fail with InvalidFeeConfig.
        let ua_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        ua_slot.header.address = Address::new_from_array(ua);
        ua_slot.header.is_signer = 1;
        let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        fc_slot.header.address = fc_addr;
        fc_slot.header.is_signer = 1;
        fc_slot.header.is_writable = 1;
        fc_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        fc_slot.header.data_len = 0;
        let pd_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        pd_slot.header.address = pd_addr;
        write_program_data_slot(pd_slot, &ua);
        let sys_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        sys_slot.header.address = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        sys_slot.header.executable = 1;
        let aliased = heap_views([
            ua_slot.view(),
            fc_slot.view(),
            pd_slot.view(),
            fc_slot.view(),
            sys_slot.view(),
        ]);
        assert_eq!(
            validate_init_fee_config_checked(
                aliased,
                &pd_addr,
                &fc_addr,
                254,
                0,
                &ua,
                &tr,
                0,
                0,
            ),
            Err(BallistaError::InvalidFeeConfig.into())
        );
    }

    #[test]
    fn update_fee_config_checked_enforces_bump_caps_and_irreversible_freeze() {
        let auth1 = [0x11; 32];
        let auth2 = [0x22; 32];
        let tr1 = [0x33; 32];
        let tr2 = [0x44; 32];
        let fc_addr = Address::new_from_array([0x55; 32]);
        let bump = 251u8;

        let hdr = FeeConfigHeader::new(
            bump,
            auth1,
            tr1,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();

        let auth1_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        auth1_slot.header.address = Address::new_from_array(auth1);
        auth1_slot.header.is_signer = 1;
        let fc_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        write_fee_config_slot(fc_slot, fc_addr, true, &hdr);

        let accts = heap_views([auth1_slot.view(), fc_slot.view()]);

        // FEE-09: wrong expected_bump MUST fail with InvalidFeeConfig.
        assert_eq!(
            update_fee_config_checked(
                accts,
                &fc_addr,
                bump.wrapping_sub(1),
                0,
                &auth2,
                &tr2,
                0,
                0,
            ),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // FEE-03 & FEE-04: cap + 1 rejected.
        assert_eq!(
            update_fee_config_checked(
                accts,
                &fc_addr,
                bump,
                0,
                &auth2,
                &tr2,
                MAX_TEMPLATE_FEE_LAMPORTS + 1,
                0,
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );
        assert_eq!(
            update_fee_config_checked(
                accts,
                &fc_addr,
                bump,
                0,
                &auth2,
                &tr2,
                0,
                MAX_GRANT_FEE_LAMPORTS + 1,
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );

        // Freeze authority in-place.
        assert_eq!(
            update_fee_config_checked(
                accts,
                &fc_addr,
                bump,
                FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                &[0u8; 32],
                &tr2,
                MAX_TEMPLATE_FEE_LAMPORTS,
                MAX_GRANT_FEE_LAMPORTS,
            ),
            Ok(())
        );
        {
            let d = accts[1].try_borrow().unwrap();
            let parsed = FeeConfigAccount::parse(&d).unwrap();
            assert!(parsed.header().is_frozen());
            assert_eq!(parsed.header().treasury(), &tr2);
            assert_eq!(parsed.header().template_fee_lamports(), MAX_TEMPLATE_FEE_LAMPORTS);
            assert_eq!(parsed.header().grant_fee_lamports(), MAX_GRANT_FEE_LAMPORTS);
        }

        // FEE-06: once frozen, even a zero-address signer MUST fail with FeeConfigFrozen!
        let zero_signer = AccountSlot::<FEE_SLOT_DATA>::nondet();
        zero_signer.header.address = Address::new_from_array([0u8; 32]);
        zero_signer.header.is_signer = 1;
        let frozen_accts = heap_views([zero_signer.view(), fc_slot.view()]);
        assert_eq!(
            update_fee_config_checked(frozen_accts, &fc_addr, bump, 0, &auth2, &tr2, 0, 0),
            Err(BallistaError::FeeConfigFrozen.into())
        );
    }

    #[test]
    fn prepare_creation_fee_checked_enforces_zero_bypass_fail_closed_and_aliasing() {
        let auth = [0x11; 32];
        let tr = [0x22; 32];
        let payer = [0x33; 32];
        let template = [0x44; 32];
        let fc_addr = Address::new_from_array([0x55; 32]);
        let bump = 252u8;

        // Uninitialized System-owned empty fee_config -> 0 fee.
        let fc_empty = AccountSlot::<FEE_SLOT_DATA>::nondet();
        fc_empty.header.address = fc_addr;
        fc_empty.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        fc_empty.header.data_len = 0;

        let payer_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        payer_slot.header.address = Address::new_from_array(payer);
        payer_slot.header.is_writable = 1;

        assert_eq!(
            prepare_creation_fee_checked(
                &fc_empty.view(),
                None,
                &fc_addr,
                bump,
                FeeKind::Template,
                &payer_slot.view(),
                &[&template],
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );

        // FEE-02: corrupted Ballista-owned fee_config MUST fail closed, never return 0!
        let fc_corrupt = AccountSlot::<FEE_SLOT_DATA>::nondet();
        fc_corrupt.header.address = fc_addr;
        fc_corrupt.header.owner = ballista::ID;
        fc_corrupt.header.data_len = FEE_CONFIG_ACCOUNT_LEN as u64;
        fc_corrupt.data[0] = 0xFF; // bad discriminator
        assert_eq!(
            prepare_creation_fee_checked(
                &fc_corrupt.view(),
                None,
                &fc_addr,
                bump,
                FeeKind::Template,
                &payer_slot.view(),
                &[&template],
            ),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // Valid initialized fee_config -> FEE-01 non-zero transfer decision.
        let hdr = FeeConfigHeader::new(
            bump,
            auth,
            tr,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let fc_init = AccountSlot::<FEE_SLOT_DATA>::nondet();
        write_fee_config_slot(fc_init, fc_addr, false, &hdr);

        let tr_slot = AccountSlot::<FEE_SLOT_DATA>::nondet();
        tr_slot.header.address = Address::new_from_array(tr);
        tr_slot.header.owner = Address::new_from_array(SYSTEM_PROGRAM_ADDRESS);
        tr_slot.header.is_writable = 1;

        let fc_v = fc_init.view();
        let tr_v = tr_slot.view();
        let payer_v = payer_slot.view();
        assert_eq!(
            prepare_creation_fee_checked(
                &fc_v,
                Some(&tr_v),
                &fc_addr,
                bump,
                FeeKind::Template,
                &payer_v,
                &[&template],
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: true,
            })
        );

        // Self-pay (`payer == treasury` via true pointer alias): should_transfer == false!
        let self_pay_payer = tr_slot.view();
        assert_eq!(
            prepare_creation_fee_checked(
                &fc_v,
                Some(&tr_v),
                &fc_addr,
                bump,
                FeeKind::Grant,
                &self_pay_payer,
                &[&template],
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_GRANT_FEE_LAMPORTS,
                should_transfer: false,
            })
        );

        // FEE-07: treasury matching forbidden_aliases MUST be rejected!
        assert_eq!(
            prepare_creation_fee_checked(
                &fc_v,
                Some(&tr_v),
                &fc_addr,
                bump,
                FeeKind::Template,
                &payer_v,
                &[&tr],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );

        // Direct alias `treasury == fee_config` MUST be rejected!
        let fc_alias = fc_init.view();
        assert_eq!(
            prepare_creation_fee_checked(
                &fc_v,
                Some(&fc_alias),
                &fc_addr,
                bump,
                FeeKind::Template,
                &payer_v,
                &[],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
    }
}
