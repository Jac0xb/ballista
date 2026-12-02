//! Phase 3 SOL-only protocol creation fee instructions (`14..=15`) and shared fee helpers:
//! - `14: InitFeeConfig`
//! - `15: UpdateFeeConfig`
//! - `prepare_creation_fee` / `collect_creation_fee` used by `CreateTemplate`, `FinalizeTemplate`,
//!   and `CreateGrant`.
//!
//! Zero `unsafe` code: all security authorization, cap checks, freeze irreversibility,
//! `ProgramData` parsing, fail-closed `FeeConfig` state resolution, and treasury anti-aliasing
//! delegate to the isolated `#![forbid(unsafe_code)]` kernel in `ballista_common::kernel`.

use ballista_common::{
    kernel::{
        authorize_creation_fee, authorize_init_fee_config, authorize_update_fee_config,
        resolve_fee_config_state, FeeConfigError, FeeKind, FeePaymentDecision,
        InitFeeConfigAuthParams, TreasuryAccountInfo,
    },
    template::{
        fee_config_header_mut, FeeConfigHeader, FEE_CONFIG_ACCOUNT_LEN, FEE_CONFIG_SEED,
    },
};
use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};
use pinocchio_system::instructions::{Allocate, Assign, Transfer};

use crate::{error::BallistaError, utils::pda};

/// Validates all accounts, BPF `ProgramData` upgrade authority, parameters, and constructs the
/// canonical [`FeeConfigHeader`] for `14: InitFeeConfig` against pre-resolved PDAs.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub fn validate_init_fee_config_checked(
    accounts: &[AccountView],
    expected_program_data: &Address,
    expected_fee_config: &Address,
    fee_bump: u8,
    flags: u8,
    authority: &[u8; 32],
    treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> Result<FeeConfigHeader, ProgramError> {
    if accounts.len() < 5 {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    if accounts.len() > 5 {
        return Err(BallistaError::InvalidAccountRange.into());
    }
    let [upgrade_authority, payer, program_data, fee_config, system_program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if system_program.address() != &pinocchio_system::ID || !system_program.executable() {
        return Err(ProgramError::IncorrectProgramId);
    }

    // Scoped shared borrow of `program_data` dropped strictly before any System Program CPI.
    {
        let program_data_bytes = program_data.try_borrow()?;
        authorize_init_fee_config(&InitFeeConfigAuthParams {
            upgrade_authority_is_signer: upgrade_authority.is_signer(),
            upgrade_authority_addr: upgrade_authority.address().as_array(),
            payer_is_signer: payer.is_signer(),
            payer_is_writable: payer.is_writable(),
            payer_addr: payer.address().as_array(),
            program_data_addr: program_data.address().as_array(),
            expected_program_data_addr: expected_program_data.as_array(),
            program_data_owner: program_data.owner().as_array(),
            program_data_bytes: &program_data_bytes,
            fee_config_addr: fee_config.address().as_array(),
            expected_fee_config_addr: expected_fee_config.as_array(),
            fee_config_is_writable: fee_config.is_writable(),
            fee_config_owner: fee_config.owner().as_array(),
            fee_config_data_len: fee_config.data_len(),
            self_program_id: crate::ID.as_array(),
            flags,
            new_authority: authority,
            new_treasury: treasury,
            template_fee_lamports,
            grant_fee_lamports,
        })
        .map_err(fee_config_error)?;
    }

    FeeConfigHeader::new(
        fee_bump,
        *authority,
        *treasury,
        template_fee_lamports,
        grant_fee_lamports,
    )
    .map_err(|_| BallistaError::InvalidFeeConfig.into())
}

/// `14: InitFeeConfig` — `[upgrade_authority(s), payer(s,w), program_data(ro), fee_config(w),
/// system_program(ro,exec)]`.
#[inline(never)]
pub fn init_fee_config(
    accounts: &mut [AccountView],
    flags: u8,
    authority: &[u8; 32],
    treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> ProgramResult {
    let (expected_program_data, _) =
        pda::get_program_data_address().ok_or(BallistaError::InvalidFeeAuthority)?;
    let (expected_fee_config, fee_bump) =
        pda::get_fee_config_address().ok_or(BallistaError::InvalidFeeConfig)?;

    let header = validate_init_fee_config_checked(
        accounts,
        &expected_program_data,
        &expected_fee_config,
        fee_bump,
        flags,
        authority,
        treasury,
        template_fee_lamports,
        grant_fee_lamports,
    )?;

    let [_, payer, _, fee_config, _] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };

    // Pre-funded-tolerant PDA initialization (never calls `CreateAccount`).
    let bump_bytes = [fee_bump];
    let seeds = [Seed::from(FEE_CONFIG_SEED), Seed::from(bump_bytes.as_ref())];
    let signer = Signer::from(seeds.as_slice());
    let required = Rent::get()?.try_minimum_balance(FEE_CONFIG_ACCOUNT_LEN)?;
    let shortfall = required.saturating_sub(fee_config.lamports());
    if shortfall > 0 {
        Transfer {
            from: payer,
            to: fee_config,
            lamports: shortfall,
        }
        .invoke()?;
    }
    Allocate {
        account: fee_config,
        space: FEE_CONFIG_ACCOUNT_LEN as u64,
    }
    .invoke_signed(core::slice::from_ref(&signer))?;
    Assign {
        account: fee_config,
        owner: &crate::ID,
    }
    .invoke_signed(core::slice::from_ref(&signer))?;

    let mut data = fee_config.try_borrow_mut()?;
    let Some(dst) = data.get_mut(..FEE_CONFIG_ACCOUNT_LEN) else {
        return Err(BallistaError::InvalidFeeConfig.into());
    };
    dst.copy_from_slice(header.as_bytes());
    Ok(())
}

/// Executes the full authorization and in-place mutation of `15: UpdateFeeConfig` against a
/// pre-resolved canonical `(expected_fee_config, expected_bump)` PDA.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub fn update_fee_config_checked(
    accounts: &mut [AccountView],
    expected_fee_config: &Address,
    expected_bump: u8,
    flags: u8,
    new_authority: &[u8; 32],
    new_treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> ProgramResult {
    if accounts.len() < 2 {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    if accounts.len() > 2 {
        return Err(BallistaError::InvalidAccountRange.into());
    }
    let [authority, fee_config] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !authority.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !fee_config.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }

    if fee_config.address() != expected_fee_config
        || !fee_config.owned_by(&crate::ID)
        || fee_config.is_data_empty()
    {
        return Err(BallistaError::InvalidFeeConfig.into());
    }

    let fee_config_addr = *fee_config.address();
    let fee_config_writable = fee_config.is_writable();
    let mut data = fee_config.try_borrow_mut()?;
    let header = fee_config_header_mut(&mut data).map_err(|_| BallistaError::InvalidFeeConfig)?;
    if header.bump() != expected_bump {
        return Err(BallistaError::InvalidFeeConfig.into());
    }

    authorize_update_fee_config(
        authority.is_signer(),
        authority.address().as_array(),
        fee_config_writable,
        header.authority(),
        fee_config_addr.as_array(),
        crate::ID.as_array(),
        flags,
        new_authority,
        new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    )
    .map_err(fee_config_error)?;

    header.update(
        *new_authority,
        *new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    );
    Ok(())
}

/// `15: UpdateFeeConfig` — `[authority(s), fee_config(w)]`.
#[inline(never)]
pub fn update_fee_config(
    accounts: &mut [AccountView],
    flags: u8,
    new_authority: &[u8; 32],
    new_treasury: &[u8; 32],
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
) -> ProgramResult {
    let (expected_fee_config, expected_bump) =
        pda::get_fee_config_address().ok_or(BallistaError::InvalidFeeConfig)?;
    update_fee_config_checked(
        accounts,
        &expected_fee_config,
        expected_bump,
        flags,
        new_authority,
        new_treasury,
        template_fee_lamports,
        grant_fee_lamports,
    )
}

/// Resolves `fee_config` against a pre-derived `(expected_fee_config, expected_bump)` PDA and
/// authorizes creation fee collection via [`authorize_creation_fee`].
#[allow(clippy::too_many_arguments)]
#[inline(always)]
pub fn prepare_creation_fee_checked(
    fee_config: &AccountView,
    treasury: Option<&AccountView>,
    expected_fee_config: &Address,
    expected_bump: u8,
    kind: FeeKind,
    payer: &AccountView,
    forbidden_aliases: &[&[u8; 32]],
) -> Result<FeePaymentDecision, ProgramError> {
    let state = {
        let fee_config_data = fee_config.try_borrow()?;
        resolve_fee_config_state(
            fee_config.address().as_array(),
            expected_fee_config.as_array(),
            expected_bump,
            fee_config.owner().as_array(),
            crate::ID.as_array(),
            &fee_config_data,
        )
        .map_err(fee_config_error)?
    };
    let treasury_info = treasury.map(|tr| TreasuryAccountInfo {
        addr: tr.address().as_array(),
        owner: tr.owner().as_array(),
        is_writable: tr.is_writable(),
    });
    authorize_creation_fee(
        state,
        kind,
        payer.address().as_array(),
        payer.is_writable(),
        fee_config.address().as_array(),
        crate::ID.as_array(),
        forbidden_aliases,
        treasury_info,
    )
    .map_err(fee_config_error)
}

/// Resolves the singleton `FeeConfig` PDA (dropping its borrow immediately) and authorizes
/// creation fee collection via [`authorize_creation_fee`].
#[inline(never)]
pub fn prepare_creation_fee(
    fee_config: &AccountView,
    treasury: Option<&AccountView>,
    kind: FeeKind,
    payer: &AccountView,
    forbidden_aliases: &[&[u8; 32]],
) -> Result<FeePaymentDecision, ProgramError> {
    let (expected_fee_config, expected_bump) =
        pda::get_fee_config_address().ok_or(BallistaError::InvalidFeeConfig)?;
    prepare_creation_fee_checked(
        fee_config,
        treasury,
        &expected_fee_config,
        expected_bump,
        kind,
        payer,
        forbidden_aliases,
    )
}

/// Transfers `decision.lamports` from `payer` to `treasury` via `SystemProgram::Transfer` iff
/// `decision.should_transfer` is true.
#[inline(never)]
pub fn collect_creation_fee(
    decision: FeePaymentDecision,
    payer: &AccountView,
    treasury: Option<&AccountView>,
) -> ProgramResult {
    if !decision.should_transfer || decision.lamports == 0 {
        return Ok(());
    }
    let treasury = treasury.ok_or(BallistaError::InvalidFeeTreasury)?;
    Transfer {
        from: payer,
        to: treasury,
        lamports: decision.lamports,
    }
    .invoke()
}

fn fee_config_error(error: FeeConfigError) -> ProgramError {
    match error {
        FeeConfigError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
        FeeConfigError::AccountNotWritable => BallistaError::AccountNotWritable.into(),
        FeeConfigError::InvalidFlags | FeeConfigError::InvalidFreezeConfig => {
            BallistaError::InvalidInstructionData.into()
        }
        FeeConfigError::InvalidFeeConfig => BallistaError::InvalidFeeConfig.into(),
        FeeConfigError::FeeConfigAlreadyInitialized => {
            BallistaError::FeeConfigAlreadyInitialized.into()
        }
        FeeConfigError::InvalidFeeAuthority => BallistaError::InvalidFeeAuthority.into(),
        FeeConfigError::FeeConfigFrozen => BallistaError::FeeConfigFrozen.into(),
        FeeConfigError::FeeExceedsCap => BallistaError::FeeExceedsCap.into(),
        FeeConfigError::InvalidFeeTreasury => BallistaError::InvalidFeeTreasury.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{process_instruction, processor::tests_support::TestAccount};
    use ballista_common::{
        instruction::{
            encode_cancel_template, encode_close_grant, encode_close_template,
            encode_init_fee_config, encode_revoke_grant, encode_update_fee_config,
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
        },
        template::{
            FeeConfigAccount, BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, DEFAULT_GRANT_FEE_LAMPORTS,
            DEFAULT_TEMPLATE_FEE_LAMPORTS, MAX_GRANT_FEE_LAMPORTS, MAX_TEMPLATE_FEE_LAMPORTS,
            PROGRAM_DATA_HEADER_LEN, SYSTEM_PROGRAM_ADDRESS,
            UPGRADEABLE_LOADER_STATE_PROGRAM_DATA,
        },
    };

    fn make_program_data_bytes(upgrade_authority: Option<[u8; 32]>) -> Vec<u8> {
        let mut bytes = vec![0u8; PROGRAM_DATA_HEADER_LEN + 16];
        bytes[0..4].copy_from_slice(&UPGRADEABLE_LOADER_STATE_PROGRAM_DATA.to_le_bytes());
        bytes[4..12].copy_from_slice(&42u64.to_le_bytes());
        if let Some(auth) = upgrade_authority {
            bytes[12] = 1;
            bytes[13..45].copy_from_slice(&auth);
        }
        bytes
    }

    fn make_fee_config_account(
        authority: [u8; 32],
        treasury: [u8; 32],
        template_fee: u64,
        grant_fee: u64,
    ) -> ([u8; 32], u8, Vec<u8>) {
        let (addr, bump) = pda::get_fee_config_address().expect("fee_config pda");
        let header =
            FeeConfigHeader::new(bump, authority, treasury, template_fee, grant_fee).unwrap();
        (addr.to_bytes(), bump, header.as_bytes().to_vec())
    }

    #[test]
    fn update_fee_config_enforces_authority_caps_treasury_and_irreversible_freeze() {
        let auth1 = [0x11; 32];
        let auth2 = [0x22; 32];
        let stranger = [0x99; 32];
        let tr1 = [0x33; 32];
        let tr2 = [0x44; 32];
        let tr3 = [0x55; 32];

        let (fc_addr, bump, fc_data) = make_fee_config_account(
            auth1,
            tr1,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );

        let mut auth1_a = TestAccount::new(auth1, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut auth1_ns = TestAccount::new(auth1, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut auth2_a = TestAccount::new(auth2, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut stranger_a =
            TestAccount::new(stranger, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut fc_a =
            TestAccount::new(fc_addr, crate::ID.to_bytes(), false, true, 10_000, &fc_data);
        let mut fc_ro =
            TestAccount::new(fc_addr, crate::ID.to_bytes(), false, false, 10_000, &fc_data);
        let mut extra_a = TestAccount::new([0x77; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        let valid_ix = encode_update_fee_config(
            0,
            &auth2,
            &tr2,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        );

        // Account count checks.
        let mut too_few = [auth1_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_few, &valid_ix),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        let mut too_many = [auth1_a.view(), fc_a.view(), extra_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_many, &valid_ix),
            Err(BallistaError::InvalidAccountRange.into())
        );

        // Missing signer & non-writable fee_config.
        let mut ns_accts = [auth1_ns.view(), fc_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut ns_accts, &valid_ix),
            Err(ProgramError::MissingRequiredSignature)
        );
        let mut ro_accts = [auth1_a.view(), fc_ro.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut ro_accts, &valid_ix),
            Err(BallistaError::AccountNotWritable.into())
        );

        // Wrong PDA, wrong owner, wrong bump.
        let mut wrong_pda =
            TestAccount::new([0x88; 32], crate::ID.to_bytes(), false, true, 10_000, &fc_data);
        let mut accts = [auth1_a.view(), wrong_pda.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );
        let mut wrong_owner =
            TestAccount::new(fc_addr, SYSTEM_PROGRAM_ADDRESS, false, true, 10_000, &fc_data);
        let mut accts = [auth1_a.view(), wrong_owner.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );
        let mut bad_bump_data = fc_data.clone();
        bad_bump_data[2] = bump.wrapping_sub(1);
        let mut bad_bump =
            TestAccount::new(fc_addr, crate::ID.to_bytes(), false, true, 10_000, &bad_bump_data);
        let mut accts = [auth1_a.view(), bad_bump.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // Wrong authority.
        let mut accts = [stranger_a.view(), fc_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        // Parameter rejections: caps, treasury, Refinement B authority aliasing, freeze flag mismatch.
        let mut accts = [auth1_a.view(), fc_a.view()];
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_update_fee_config(0, &auth2, &tr2, MAX_TEMPLATE_FEE_LAMPORTS + 1, 0),
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_update_fee_config(0, &auth2, &tr2, 0, MAX_GRANT_FEE_LAMPORTS + 1),
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );
        for bad_tr in [[0u8; 32], fc_addr, crate::ID.to_bytes()] {
            assert_eq!(
                process_instruction(
                    &crate::ID,
                    &mut accts,
                    &encode_update_fee_config(0, &auth2, &bad_tr, 0, 0),
                ),
                Err(BallistaError::InvalidFeeTreasury.into())
            );
        }
        for bad_auth in [fc_addr, crate::ID.to_bytes()] {
            assert_eq!(
                process_instruction(
                    &crate::ID,
                    &mut accts,
                    &encode_update_fee_config(0, &bad_auth, &tr2, 0, 0),
                ),
                Err(BallistaError::InvalidFeeAuthority.into())
            );
        }
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_update_fee_config(0, &[0u8; 32], &tr2, 0, 0),
            ),
            Err(BallistaError::InvalidInstructionData.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_update_fee_config(FEE_UPDATE_FLAG_FREEZE_AUTHORITY, &auth2, &tr2, 0, 0),
            ),
            Err(BallistaError::InvalidInstructionData.into())
        );

        // Valid update rotates authority, treasury, and sets exact max caps.
        assert_eq!(process_instruction(&crate::ID, &mut accts, &valid_ix), Ok(()));
        {
            let data = accts[1].try_borrow().unwrap();
            let parsed = FeeConfigAccount::parse(&data).unwrap();
            assert_eq!(parsed.header().authority(), &auth2);
            assert_eq!(parsed.header().treasury(), &tr2);
            assert_eq!(parsed.header().template_fee_lamports(), MAX_TEMPLATE_FEE_LAMPORTS);
            assert_eq!(parsed.header().grant_fee_lamports(), MAX_GRANT_FEE_LAMPORTS);
            assert!(!parsed.header().is_frozen());
        }

        // Old authority is now rejected.
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        // New authority atomically commits final config and permanently freezes authority.
        let freeze_ix = encode_update_fee_config(
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            &[0u8; 32],
            &tr3,
            5_000_000,
            1_000_000,
        );
        let mut accts2 = [auth2_a.view(), fc_a.view()];
        assert_eq!(process_instruction(&crate::ID, &mut accts2, &freeze_ix), Ok(()));
        {
            let data = accts2[1].try_borrow().unwrap();
            let parsed = FeeConfigAccount::parse(&data).unwrap();
            assert!(parsed.header().is_frozen());
            assert_eq!(parsed.header().treasury(), &tr3);
            assert_eq!(parsed.header().template_fee_lamports(), 5_000_000);
            assert_eq!(parsed.header().grant_fee_lamports(), 1_000_000);
        }

        // Once frozen, ANY signer (old authority or stranger) fails with FeeConfigFrozen.
        assert_eq!(
            process_instruction(&crate::ID, &mut accts2, &valid_ix),
            Err(BallistaError::FeeConfigFrozen.into())
        );
        let mut stranger_frozen = [stranger_a.view(), fc_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut stranger_frozen, &valid_ix),
            Err(BallistaError::FeeConfigFrozen.into())
        );
    }

    #[test]
    fn init_fee_config_validation_rejects_bad_program_data_and_params() {
        let upg_auth = [0x11; 32];
        let payer = [0x22; 32];
        let treasury = [0x33; 32];
        let (pd_addr, _) = pda::get_program_data_address().expect("program_data pda");
        let (fc_addr, _) = pda::get_fee_config_address().expect("fee_config pda");
        let pd_bytes = make_program_data_bytes(Some(upg_auth));

        let mut auth_s = TestAccount::new(upg_auth, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut auth_ns = TestAccount::new(upg_auth, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut payer_sw =
            TestAccount::new(payer, SYSTEM_PROGRAM_ADDRESS, true, true, 10_000_000, &[]);
        let mut payer_ro =
            TestAccount::new(payer, SYSTEM_PROGRAM_ADDRESS, true, false, 10_000_000, &[]);
        let mut pd_ok = TestAccount::new(
            pd_addr.to_bytes(),
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            false,
            false,
            1_000,
            &pd_bytes,
        );
        let mut fc_empty =
            TestAccount::new(fc_addr.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut fc_ro =
            TestAccount::new(fc_addr.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut sys_ok =
            TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, true, 0, &[]);
        let mut sys_bad =
            TestAccount::new_full([0xEE; 32], [0; 32], false, false, true, 0, &[]);
        let mut extra = TestAccount::new([0x77; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        let valid_ix = encode_init_fee_config(
            0,
            &upg_auth,
            &treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );

        // Account counts.
        let mut too_few = [auth_s.view(), payer_sw.view(), pd_ok.view(), fc_empty.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_few, &valid_ix),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        let mut too_many = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_empty.view(),
            sys_ok.view(),
            extra.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_many, &valid_ix),
            Err(BallistaError::InvalidAccountRange.into())
        );

        // Bad system program.
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_empty.view(),
            sys_bad.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(ProgramError::IncorrectProgramId)
        );

        // Missing upgrade_authority signer / readonly payer / readonly fee_config.
        let mut accts = [
            auth_ns.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(ProgramError::MissingRequiredSignature)
        );
        let mut accts = [
            auth_s.view(),
            payer_ro.view(),
            pd_ok.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::AccountNotWritable.into())
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_ro.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::AccountNotWritable.into())
        );

        // Invalid program_data cases (wrong PDA, wrong owner, short, wrong disc, Option::None, wrong auth).
        let mut pd_wrong_addr = TestAccount::new(
            [0x55; 32],
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            false,
            false,
            1_000,
            &pd_bytes,
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_wrong_addr.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        let mut pd_wrong_owner = TestAccount::new(
            pd_addr.to_bytes(),
            SYSTEM_PROGRAM_ADDRESS,
            false,
            false,
            1_000,
            &pd_bytes,
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_wrong_owner.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        let mut pd_none = TestAccount::new(
            pd_addr.to_bytes(),
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            false,
            false,
            1_000,
            &make_program_data_bytes(None),
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_none.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        let mut pd_other_auth = TestAccount::new(
            pd_addr.to_bytes(),
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS,
            false,
            false,
            1_000,
            &make_program_data_bytes(Some([0xAA; 32])),
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_other_auth.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeAuthority.into())
        );

        // Already initialized fee_config -> FeeConfigAlreadyInitialized.
        let mut fc_inited = TestAccount::new(
            fc_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            true,
            1_000,
            &[0u8; FEE_CONFIG_ACCOUNT_LEN],
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_inited.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::FeeConfigAlreadyInitialized.into())
        );

        // System-owned non-empty fee_config -> InvalidFeeConfig.
        let mut fc_nonempty = TestAccount::new(
            fc_addr.to_bytes(),
            SYSTEM_PROGRAM_ADDRESS,
            false,
            true,
            1_000,
            &[1u8; 4],
        );
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_nonempty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // Over-cap, invalid treasury, Refinement B authority aliasing, freeze mismatch.
        let mut accts = [
            auth_s.view(),
            payer_sw.view(),
            pd_ok.view(),
            fc_empty.view(),
            sys_ok.view(),
        ];
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_init_fee_config(0, &upg_auth, &treasury, MAX_TEMPLATE_FEE_LAMPORTS + 1, 0),
            ),
            Err(BallistaError::FeeExceedsCap.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_init_fee_config(0, &upg_auth, &fc_addr.to_bytes(), 0, 0),
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_init_fee_config(0, &fc_addr.to_bytes(), &treasury, 0, 0),
            ),
            Err(BallistaError::InvalidFeeAuthority.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_init_fee_config(0, &crate::ID.to_bytes(), &treasury, 0, 0),
            ),
            Err(BallistaError::InvalidFeeAuthority.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_init_fee_config(0, &[0u8; 32], &treasury, 0, 0),
            ),
            Err(BallistaError::InvalidInstructionData.into())
        );
    }

    #[test]
    fn prepare_creation_fee_enforces_states_aliasing_self_pay_and_payer_writability() {
        let auth = [0x11; 32];
        let payer_key = [0x22; 32];
        let treasury_key = [0x33; 32];
        let tpl_key = [0x44; 32];
        let grant_key = [0x55; 32];
        let vault_key = [0x66; 32];

        let (fc_addr, _, fc_live_data) = make_fee_config_account(
            auth,
            treasury_key,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        let (_, _, fc_zero_data) = make_fee_config_account(auth, treasury_key, 0, 0);

        let mut payer_w = TestAccount::new(payer_key, SYSTEM_PROGRAM_ADDRESS, true, true, 100, &[]);
        let mut payer_ro =
            TestAccount::new(payer_key, SYSTEM_PROGRAM_ADDRESS, true, false, 100, &[]);
        let mut tr_w = TestAccount::new(treasury_key, SYSTEM_PROGRAM_ADDRESS, false, true, 100, &[]);
        let mut tr_ro =
            TestAccount::new(treasury_key, SYSTEM_PROGRAM_ADDRESS, false, false, 100, &[]);
        let mut tr_ballista =
            TestAccount::new(treasury_key, crate::ID.to_bytes(), false, true, 100, &[]);
        let mut tr_wrong =
            TestAccount::new([0x99; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 100, &[]);

        // 1. Uninitialized fee_config -> 0 fee, trailing treasury ignored.
        let mut fc_uninit = TestAccount::new(fc_addr, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        assert_eq!(
            prepare_creation_fee(
                &fc_uninit.view(),
                None,
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_uninit.view(),
                Some(&tr_wrong.view()),
                FeeKind::Grant,
                &payer_w.view(),
                &[&tpl_key, &grant_key, &vault_key],
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );

        // 2. Wrong PDA / non-empty system / wrong owner -> InvalidFeeConfig.
        let mut fc_wrong = TestAccount::new([0xAA; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        assert_eq!(
            prepare_creation_fee(
                &fc_wrong.view(),
                None,
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::InvalidFeeConfig.into())
        );
        let mut fc_sys_nonempty =
            TestAccount::new(fc_addr, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[1u8]);
        assert_eq!(
            prepare_creation_fee(
                &fc_sys_nonempty.view(),
                None,
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // 3. Initialized 0-fee -> 0 transfer.
        let mut fc_zero =
            TestAccount::new(fc_addr, crate::ID.to_bytes(), false, false, 10_000, &fc_zero_data);
        assert_eq!(
            prepare_creation_fee(
                &fc_zero.view(),
                None,
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Ok(FeePaymentDecision {
                lamports: 0,
                should_transfer: false,
            })
        );

        // 4. Initialized non-zero fee -> transfer, self-pay skip, and guards.
        let mut fc_live =
            TestAccount::new(fc_addr, crate::ID.to_bytes(), false, false, 10_000, &fc_live_data);
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_w.view()),
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: true,
            })
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_w.view()),
                FeeKind::Grant,
                &payer_w.view(),
                &[&tpl_key, &grant_key, &vault_key],
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_GRANT_FEE_LAMPORTS,
                should_transfer: true,
            })
        );
        // Refinement C: non-writable payer rejected when should_transfer == true.
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_w.view()),
                FeeKind::Template,
                &payer_ro.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::AccountNotWritable.into())
        );
        // Self-pay (`treasury == payer`): allowed and skips transfer.
        let mut self_payer_tr =
            TestAccount::new(treasury_key, SYSTEM_PROGRAM_ADDRESS, true, true, 100, &[]);
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_w.view()),
                FeeKind::Template,
                &self_payer_tr.view(),
                &[&tpl_key],
            ),
            Ok(FeePaymentDecision {
                lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                should_transfer: false,
            })
        );
        // Missing, wrong, readonly, Ballista-owned, and aliased treasury rejected.
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                None,
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_wrong.view()),
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_ro.view()),
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::AccountNotWritable.into())
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_ballista.view()),
                FeeKind::Template,
                &payer_w.view(),
                &[&tpl_key],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        assert_eq!(
            prepare_creation_fee(
                &fc_live.view(),
                Some(&tr_w.view()),
                FeeKind::Grant,
                &payer_w.view(),
                &[&tpl_key, &grant_key, &treasury_key],
            ),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
    }

    #[test]
    fn fee_config_account_is_non_closable_by_template_or_grant_instructions() {
        let auth = [0x11; 32];
        let tr = [0x22; 32];
        let (fc_addr, _, fc_data) = make_fee_config_account(auth, tr, 10_000_000, 2_000_000);
        let mut signer = TestAccount::new(auth, SYSTEM_PROGRAM_ADDRESS, true, true, 1_000, &[]);
        let mut rr = TestAccount::new(tr, SYSTEM_PROGRAM_ADDRESS, false, true, 1_000, &[]);
        let mut fc = TestAccount::new(fc_addr, crate::ID.to_bytes(), false, true, 10_000, &fc_data);

        let mut tpl_accts = [signer.view(), fc.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut tpl_accts, &encode_close_template()),
            Err(BallistaError::InvalidTemplateAccount.into())
        );
        assert_eq!(
            process_instruction(&crate::ID, &mut tpl_accts, &encode_cancel_template()),
            Err(BallistaError::InvalidTemplateAccount.into())
        );
        assert_eq!(
            process_instruction(&crate::ID, &mut tpl_accts, &encode_revoke_grant()),
            Err(BallistaError::InvalidGrantAccount.into())
        );

        let mut grant_close_accts = [signer.view(), fc.view(), rr.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut grant_close_accts, &encode_close_grant()),
            Err(BallistaError::InvalidGrantAccount.into())
        );
    }
}
