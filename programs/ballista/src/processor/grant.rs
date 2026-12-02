//! Phase 2 Capability instructions (`9..=13`):
//! - `9: CreateGrant`
//! - `10: RevokeGrant`
//! - `11: CloseGrant`
//! - `12: RunAsGrant`
//! - `13: VaultOwnerInvoke`
//!
//! All security authorization decisions delegate to the isolated zero-`unsafe` reference monitor
//! in `ballista_common::kernel`. Each instruction handler is `#[inline(never)]` so its stack frame
//! stays isolated from `process_instruction` and non-grant `Run` paths pay 0 B extra stack.

use ballista_common::{
    instruction::RunFlags,
    kernel::{
        authorize_create_grant, authorize_grant_close, authorize_grant_revoke, authorize_grant_run,
        authorize_owner_invoke_account, authorize_vault_owner_invoke, CpiAuthError, FeeKind,
        GrantAuthError, GrantCloseError, GrantCreateError, GrantRunAuthParams, GrantRunError,
        VaultInvokeError,
    },
    template::{
        split_grant_account_mut, GrantAccount, GrantAccountHeader, TemplateAccount,
        EMPTY_BOUND_PARAMS_HASH, GRANT_ACCOUNT_HEADER_LEN, GRANT_SEED, MAX_CPI_DATA_LEN,
        MAX_GRANT_STATE_LEN, MAX_RUNTIME_ACCOUNTS, PROGRAM_FLAG_EMIT_EVENT, VAULT_SEED,
    },
};
use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    instruction::{InstructionAccount, InstructionView},
    sysvars::{rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};
use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer};

use super::execute::{
    self, dispatch_invoke_signed, emit_run_event, encode_event, read_clock, GrantExecContext,
    GrantOrigin, RunOrigin,
};
use crate::{
    error::BallistaError,
    utils::{
        hash::{pubkey_eq, sha256},
        pda,
    },
};

/// `9: CreateGrant` — `[owner(s), payer(s,w), template(ro), grant_pda(w), system(ro,exec),
/// fee_config(ro), treasury?(w)]`.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn create_grant(
    accounts: &mut [AccountView],
    salt: u16,
    grant_id: u16,
    flags: u8,
    state_len: u8,
    max_runs: u32,
    expiry_ts: i64,
    ready_slot: u64,
    delegate: &[u8; 32],
    bound_params_hash: &[u8; 32],
    initial_state: &[u8],
) -> ProgramResult {
    let (owner, payer, template, grant_pda, system_program, fee_config, treasury) = match accounts
    {
        [owner, payer, template, grant_pda, system_program, fee_config] => (
            owner,
            payer,
            template,
            grant_pda,
            system_program,
            fee_config,
            None,
        ),
        [owner, payer, template, grant_pda, system_program, fee_config, treasury] => (
            owner,
            payer,
            template,
            grant_pda,
            system_program,
            fee_config,
            Some(&*treasury),
        ),
        _ if accounts.len() < 6 => return Err(ProgramError::NotEnoughAccountKeys),
        _ => return Err(BallistaError::InvalidAccountRange.into()),
    };
    if !owner.is_signer() || !payer.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !payer.is_writable() || !grant_pda.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if system_program.address() != &pinocchio_system::ID || !system_program.executable() {
        return Err(ProgramError::IncorrectProgramId);
    }
    if !initial_state.is_empty() && initial_state.len() != state_len as usize {
        return Err(BallistaError::InvalidInstructionData.into());
    }
    if !template.owned_by(&crate::ID) || template.is_data_empty() {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }

    let (tpl_state, tpl_cap_flags, tpl_payload_hash) = {
        let data = template.try_borrow()?;
        let parsed =
            TemplateAccount::parse(&data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
        let header = parsed.header();
        (
            header.state(),
            header.manifest().cap_flags(),
            *header.payload_hash(),
        )
    };

    authorize_create_grant(
        tpl_state,
        tpl_cap_flags,
        flags,
        state_len,
        max_runs,
        expiry_ts,
        delegate,
    )
    .map_err(grant_create_error)?;

    let (vault_pda, vault_bump) =
        pda::get_vault_address(owner.address().as_array(), template.address().as_array(), salt)
            .ok_or(BallistaError::InvalidGrantAccount)?;
    let (expected_grant, grant_bump) = pda::get_grant_address(vault_pda.as_array(), grant_id)
        .ok_or(BallistaError::InvalidGrantAccount)?;

    if grant_pda.address() != &expected_grant
        || !grant_pda.owned_by(&pinocchio_system::ID)
        || !grant_pda.is_data_empty()
        || grant_pda.address() == payer.address()
    {
        return Err(BallistaError::InvalidGrantAccount.into());
    }

    let fee_decision = super::fee::prepare_creation_fee(
        fee_config,
        treasury,
        FeeKind::Grant,
        payer,
        &[
            template.address().as_array(),
            grant_pda.address().as_array(),
            vault_pda.as_array(),
        ],
    )?;

    let header = GrantAccountHeader::new(
        grant_bump,
        vault_bump,
        flags,
        state_len,
        salt,
        grant_id,
        owner.address().to_bytes(),
        template.address().to_bytes(),
        tpl_payload_hash,
        *delegate,
        *bound_params_hash,
        max_runs,
        expiry_ts,
        ready_slot,
    )
    .map_err(|_| BallistaError::InvalidInstructionData)?;

    create_grant_account(
        payer,
        grant_pda,
        &vault_pda,
        grant_id,
        grant_bump,
        state_len,
        &header,
        initial_state,
    )?;
    super::fee::collect_creation_fee(fee_decision, payer, treasury)
}

/// Dust-tolerant `GrantAccount` PDA creation (`CreateAccount` or `Transfer` + `Allocate` + `Assign`).
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn create_grant_account(
    payer: &AccountView,
    grant_pda: &mut AccountView,
    vault_pda: &Address,
    grant_id: u16,
    grant_bump: u8,
    state_len: u8,
    header: &GrantAccountHeader,
    initial_state: &[u8],
) -> ProgramResult {
    let grant_id_bytes = grant_id.to_le_bytes();
    let bump_bytes = [grant_bump];
    let seeds = [
        Seed::from(GRANT_SEED),
        Seed::from(vault_pda.as_ref()),
        Seed::from(grant_id_bytes.as_ref()),
        Seed::from(bump_bytes.as_ref()),
    ];
    let signer = Signer::from(seeds.as_slice());
    let space = GrantAccountHeader::account_len(state_len as usize);

    if grant_pda.lamports() == 0 {
        CreateAccount::with_minimum_balance(payer, grant_pda, space as u64, &crate::ID, None)?
            .invoke_signed(&[signer])?;
    } else {
        let required = Rent::get()?.try_minimum_balance(space)?;
        let shortfall = required.saturating_sub(grant_pda.lamports());
        if shortfall > 0 {
            Transfer {
                from: payer,
                to: grant_pda,
                lamports: shortfall,
            }
            .invoke()?;
        }
        Allocate {
            account: grant_pda,
            space: space as u64,
        }
        .invoke_signed(&[signer.clone()])?;
        Assign {
            account: grant_pda,
            owner: &crate::ID,
        }
        .invoke_signed(&[signer])?;
    }

    let mut data = grant_pda.try_borrow_mut()?;
    data[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
    if !initial_state.is_empty() {
        data[GRANT_ACCOUNT_HEADER_LEN..space].copy_from_slice(initial_state);
    }
    Ok(())
}

/// Executes the full body of `10: RevokeGrant` with an injectable PDA verifier.
#[inline(always)]
pub fn revoke_grant_checked<F>(accounts: &mut [AccountView], verify_pda: F) -> ProgramResult
where
    F: FnOnce(&Address, &GrantAccountHeader) -> ProgramResult,
{
    let [owner, grant_pda] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !owner.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !grant_pda.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if !grant_pda.owned_by(&crate::ID) || grant_pda.is_data_empty() {
        return Err(BallistaError::InvalidGrantAccount.into());
    }

    let grant_addr = *grant_pda.address();
    let mut data = grant_pda.try_borrow_mut()?;
    let (header, _) =
        split_grant_account_mut(&mut data).map_err(|_| BallistaError::InvalidGrantAccount)?;
    authorize_grant_revoke(true, owner.address().as_array(), header.owner())
        .map_err(grant_auth_error)?;
    verify_pda(&grant_addr, header)?;
    header.revoke();
    Ok(())
}

/// `10: RevokeGrant` — `[owner(s), grant_pda(w)]`.
#[inline(never)]
pub fn revoke_grant(accounts: &mut [AccountView]) -> ProgramResult {
    revoke_grant_checked(accounts, verify_grant_pda)
}

/// Executes the full body of `11: CloseGrant` with injectable PDA verifier and clock reader.
#[inline(always)]
pub fn close_grant_checked<F, C>(
    accounts: &mut [AccountView],
    verify_pda: F,
    read_now_ts: C,
) -> ProgramResult
where
    F: FnOnce(&Address, &GrantAccountHeader) -> ProgramResult,
    C: FnOnce() -> Result<i64, ProgramError>,
{
    let [authority, grant_pda, rent_recipient] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !authority.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !grant_pda.is_writable() || !rent_recipient.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if !grant_pda.owned_by(&crate::ID) || grant_pda.is_data_empty() {
        return Err(BallistaError::InvalidGrantAccount.into());
    }

    {
        let data = grant_pda.try_borrow()?;
        let parsed = GrantAccount::parse(&data).map_err(|_| BallistaError::InvalidGrantAccount)?;
        let header = parsed.header();
        verify_pda(grant_pda.address(), header)?;

        let is_owner = pubkey_eq(authority.address().as_array(), header.owner());
        let now_ts = if !is_owner && header.expiry_ts() > 0 {
            read_now_ts()?
        } else {
            0
        };
        authorize_grant_close(
            true,
            authority.address().as_array(),
            header.owner(),
            grant_pda.address().as_array(),
            rent_recipient.address().as_array(),
            true,
            header.expiry_ts(),
            now_ts,
        )
        .map_err(grant_close_error)?;
    }

    zero_and_close_grant(rent_recipient, grant_pda)
}

/// `11: CloseGrant` — `[authority(s), grant_pda(w), rent_recipient(w)]`.
#[inline(never)]
pub fn close_grant(accounts: &mut [AccountView]) -> ProgramResult {
    close_grant_checked(accounts, verify_grant_pda, || Ok(read_clock()?.unix_timestamp))
}

/// `12: RunAsGrant` — `[template(ro), grant_pda(w), vault_pda(ro/w), caller(s if !PUBLIC),
/// [rent_recipient(w) iff AUTO_CLOSE], ...runtime_accounts]`.
#[inline(never)]
pub fn run_as_grant<'data>(
    accounts: &mut [AccountView],
    run_flags: RunFlags,
    bound_params: &'data [u8],
    run_data: &'data [u8],
) -> ProgramResult {
    let [template, grant_pda, vault_pda, caller, rest @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };

    if !pubkey_eq(template.owner().as_array(), crate::ID.as_array()) || template.is_data_empty() {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    // Held shared for the entire instruction to block mutable re-borrows of `template`.
    let tpl_data = template.try_borrow()?;
    let (tpl_header, program) = match TemplateAccount::finalized_unchecked(&tpl_data) {
        Some(pair) => pair,
        None => crate::load_template_fallback(&tpl_data)?,
    };

    if !grant_pda.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if !pubkey_eq(grant_pda.owner().as_array(), crate::ID.as_array()) || grant_pda.is_data_empty()
    {
        return Err(BallistaError::InvalidGrantAccount.into());
    }

    let grant_addr = *grant_pda.address();
    let vault_addr = *vault_pda.address();
    let template_addr = *template.address();
    let template_writable = template.is_writable();

    let (decision, mut grant_ctx, rent_recipient, runtime_accounts) = {
        let mut grant_data = grant_pda.try_borrow_mut()?;
        let (header, grant_state) =
            split_grant_account_mut(&mut grant_data).map_err(|_| BallistaError::InvalidGrantAccount)?;

        // Verify vault_pda and grant_pda derivations against header fields.
        let expected_vault = pda::create_vault_address(
            header.owner(),
            header.policy_template(),
            header.salt(),
            header.vault_bump(),
        )
        .ok_or(BallistaError::InvalidVaultAccount)?;
        if !pubkey_eq(vault_addr.as_array(), expected_vault.as_array())
            || pubkey_eq(vault_pda.owner().as_array(), crate::ID.as_array())
        {
            return Err(BallistaError::InvalidVaultAccount.into());
        }
        let expected_grant = pda::create_grant_address(
            expected_vault.as_array(),
            header.grant_id(),
            header.bump(),
        )
        .ok_or(BallistaError::InvalidGrantAccount)?;
        if !pubkey_eq(grant_addr.as_array(), expected_grant.as_array()) {
            return Err(BallistaError::InvalidGrantAccount.into());
        }

        let (rent_recipient, runtime_accounts): (Option<&mut AccountView>, &[AccountView]) =
            if header.auto_close_on_exhaust() {
                let [rr, rt @ ..] = rest else {
                    return Err(ProgramError::NotEnoughAccountKeys);
                };
                (Some(rr), rt)
            } else {
                (None, rest)
            };

        let actual_bound_params_hash = if bound_params.is_empty() {
            EMPTY_BOUND_PARAMS_HASH
        } else {
            sha256(bound_params)
        };

        let (current_unix_ts, current_slot) =
            if header.expiry_ts() != 0 || header.ready_slot() != 0 {
                let clock = read_clock()?;
                (clock.unix_timestamp, clock.slot)
            } else {
                (0, 0)
            };

        let decision = authorize_grant_run(&GrantRunAuthParams {
            template_addr: template_addr.as_array(),
            grant_policy_template: header.policy_template(),
            template_payload_hash: tpl_header.payload_hash(),
            grant_template_payload_hash: header.template_payload_hash(),
            template_cap_flags: tpl_header.manifest().cap_flags(),
            grant_flags: header.flags(),
            grant_owner: header.owner(),
            grant_addr: grant_addr.as_array(),
            grant_delegate: header.delegate(),
            caller_addr: caller.address().as_array(),
            caller_is_signer: caller.is_signer(),
            expiry_ts: header.expiry_ts(),
            current_unix_ts,
            ready_slot: header.ready_slot(),
            current_slot,
            max_runs: header.max_runs(),
            runs_used: header.runs_used(),
            expected_bound_params_hash: header.bound_params_hash(),
            actual_bound_params_hash: &actual_bound_params_hash,
            rent_recipient_addr: rent_recipient.as_deref().map(|rr| rr.address().as_array()),
            rent_recipient_is_writable: rent_recipient.as_deref().is_some_and(|rr| rr.is_writable()),
        })
        .map_err(grant_run_error)?;

        let mut state_buf = [0u8; MAX_GRANT_STATE_LEN];
        let state_len = grant_state.len();
        state_buf[..state_len].copy_from_slice(grant_state);
        let grant_ctx = GrantExecContext {
            owner: *header.owner(),
            policy_template: *header.policy_template(),
            delegate: *header.delegate(),
            caller: caller.address().to_bytes(),
            vault_addr: vault_addr.to_bytes(),
            salt_le: header.salt().to_le_bytes(),
            vault_bump: [header.vault_bump()],
            max_runs: header.max_runs(),
            runs_used_before: header.runs_used(),
            expiry_ts: header.expiry_ts(),
            ready_slot: header.ready_slot(),
            state_len: state_len as u8,
            state_dirty: false,
            bound_params,
            state_buf,
        };

        // Persist incremented `runs_used` before dropping mutable borrow.
        header.set_runs_used(decision.new_runs_used);
        (decision, grant_ctx, rent_recipient, runtime_accounts)
    };

    crate::profile::mark(crate::profile::TAG_TEMPLATE_LOADED);
    let grant_origin = GrantOrigin {
        template: &template_addr,
        template_writable,
        grant: &grant_addr,
        vault: &vault_addr,
    };
    let origin = RunOrigin::Grant(&grant_origin);
    let (iterations, expanded, executed) = execute::run_grant(
        &program,
        run_flags,
        run_data,
        runtime_accounts,
        origin,
        grant_pda,
        &mut grant_ctx,
    )?;

    if decision.will_auto_close {
        let rr = rent_recipient.ok_or(BallistaError::InvalidRentRecipient)?;
        zero_and_close_grant(rr, grant_pda)?;
    }

    if (program.header.flags() & PROGRAM_FLAG_EMIT_EVENT) != 0 {
        emit_run_event(&encode_event(iterations, expanded, executed, origin));
    }

    crate::profile::report();
    Ok(())
}

/// Validates all `13: VaultOwnerInvoke` accounts, target program, pre-derived `expected_vault`,
/// explicit masks, and forwarded CPI account privileges without allocating, invoking
/// `on_cpi_account(i, acct, is_writable, is_signer)` for each authorized CPI account.
#[inline(always)]
pub fn validate_vault_owner_invoke_checked<'a, F>(
    accounts: &'a [AccountView],
    expected_vault: &Address,
    explicit_masks: Option<(u64, u64)>,
    cpi_data: &[u8],
    mut on_cpi_account: F,
) -> ProgramResult
where
    F: FnMut(usize, &'a AccountView, bool, bool),
{
    if accounts.len() > MAX_RUNTIME_ACCOUNTS {
        return Err(BallistaError::InvalidAccountRange.into());
    }
    let [owner, vault_pda, target_program, cpi_accounts @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if cpi_data.len() > MAX_CPI_DATA_LEN {
        return Err(BallistaError::InvalidInstructionData.into());
    }

    authorize_vault_owner_invoke(
        owner.is_signer(),
        target_program.address().as_array(),
        crate::ID.as_array(),
        target_program.executable(),
        pubkey_eq(vault_pda.owner().as_array(), crate::ID.as_array()),
    )
    .map_err(vault_invoke_error)?;

    if !pubkey_eq(vault_pda.address().as_array(), expected_vault.as_array()) {
        return Err(BallistaError::InvalidVaultAccount.into());
    }

    let cpi_len = cpi_accounts.len();
    if let Some((writable_mask, signer_mask)) = explicit_masks {
        let valid_mask = if cpi_len >= 64 {
            u64::MAX
        } else {
            (1u64 << cpi_len) - 1
        };
        if ((writable_mask | signer_mask) & !valid_mask) != 0 {
            return Err(BallistaError::InvalidInstructionData.into());
        }
    }

    let vault_addr = vault_pda.address().as_array();
    for (i, acct) in cpi_accounts.iter().enumerate() {
        let req_masks = explicit_masks.map(|(w_mask, s_mask)| {
            (((w_mask >> i) & 1) != 0, ((s_mask >> i) & 1) != 0)
        });
        let auth = authorize_owner_invoke_account(
            acct.address().as_array(),
            acct.is_signer(),
            acct.is_writable(),
            vault_addr,
            req_masks,
        )
        .map_err(|e| match e {
            CpiAuthError::AccountNotWritable => BallistaError::AccountNotWritable.into(),
            CpiAuthError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
            _ => BallistaError::InvalidInstructionData.into(),
        })?;
        on_cpi_account(i, acct, auth.is_writable, auth.is_signer);
    }
    Ok(())
}

/// `13: VaultOwnerInvoke` — `[owner(s), vault_pda(ro/w), target_program(exec), ...cpi_accounts]`.
#[inline(never)]
pub fn vault_owner_invoke(
    accounts: &mut [AccountView],
    policy_template: &[u8; 32],
    salt: u16,
    vault_bump: u8,
    explicit_masks: Option<(u64, u64)>,
    cpi_data: &[u8],
) -> ProgramResult {
    let accounts: &[AccountView] = accounts;
    if accounts.len() > MAX_RUNTIME_ACCOUNTS {
        return Err(BallistaError::InvalidAccountRange.into());
    }
    let [owner, _vault_pda, target_program, cpi_accounts @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };

    let expected_vault =
        pda::create_vault_address(owner.address().as_array(), policy_template, salt, vault_bump)
            .ok_or(BallistaError::InvalidVaultAccount)?;

    let mut metas = Vec::with_capacity(cpi_accounts.len());
    let mut views = Vec::with_capacity(cpi_accounts.len());
    validate_vault_owner_invoke_checked(
        accounts,
        &expected_vault,
        explicit_masks,
        cpi_data,
        |_i, acct, is_writable, is_signer| {
            metas.push(InstructionAccount::new(
                acct.address(),
                is_writable,
                is_signer,
            ));
            views.push(acct);
        },
    )?;

    let salt_le = salt.to_le_bytes();
    let bump_bytes = [vault_bump];
    let seeds = [
        Seed::from(VAULT_SEED),
        Seed::from(owner.address().as_ref()),
        Seed::from(policy_template.as_ref()),
        Seed::from(salt_le.as_ref()),
        Seed::from(bump_bytes.as_ref()),
    ];
    let signer = Signer::from(seeds.as_slice());
    let instruction = InstructionView {
        program_id: target_program.address(),
        accounts: metas.as_slice(),
        data: cpi_data,
    };
    dispatch_invoke_signed(&instruction, views.as_slice(), &[signer])
}

#[inline(always)]
fn verify_grant_pda(grant_addr: &Address, header: &GrantAccountHeader) -> ProgramResult {
    let expected_vault = pda::create_vault_address(
        header.owner(),
        header.policy_template(),
        header.salt(),
        header.vault_bump(),
    )
    .ok_or(BallistaError::InvalidGrantAccount)?;
    let expected_grant =
        pda::create_grant_address(expected_vault.as_array(), header.grant_id(), header.bump())
            .ok_or(BallistaError::InvalidGrantAccount)?;
    if !pubkey_eq(grant_addr.as_array(), expected_grant.as_array()) {
        return Err(BallistaError::InvalidGrantAccount.into());
    }
    Ok(())
}

fn zero_and_close_grant(
    rent_recipient: &mut AccountView,
    grant_pda: &mut AccountView,
) -> ProgramResult {
    {
        let mut data = grant_pda.try_borrow_mut()?;
        data.fill(0);
    }
    let recovered = rent_recipient
        .lamports()
        .checked_add(grant_pda.lamports())
        .ok_or(ProgramError::ArithmeticOverflow)?;
    rent_recipient.set_lamports(recovered);
    grant_pda.set_lamports(0);
    grant_pda.close()
}

fn grant_create_error(error: GrantCreateError) -> ProgramError {
    match error {
        GrantCreateError::TemplateNotFinalized => BallistaError::TemplateNotFinalized.into(),
        GrantCreateError::TemplateNotVaultEligible => {
            BallistaError::TemplateNotVaultEligible.into()
        }
        GrantCreateError::InvalidFlags
        | GrantCreateError::InvalidStateLen
        | GrantCreateError::InvalidExpiryTs
        | GrantCreateError::InvalidAutoClose
        | GrantCreateError::InvalidDelegateConfig => BallistaError::InvalidInstructionData.into(),
    }
}

fn grant_auth_error(error: GrantAuthError) -> ProgramError {
    match error {
        GrantAuthError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
        GrantAuthError::InvalidGrantOwner => BallistaError::InvalidGrantOwner.into(),
    }
}

fn grant_close_error(error: GrantCloseError) -> ProgramError {
    match error {
        GrantCloseError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
        GrantCloseError::AccountNotWritable => BallistaError::AccountNotWritable.into(),
        GrantCloseError::InvalidRentRecipient => BallistaError::InvalidRentRecipient.into(),
        GrantCloseError::InvalidGrantOwner => BallistaError::InvalidGrantOwner.into(),
        GrantCloseError::GrantNotExpired => BallistaError::GrantNotExpired.into(),
    }
}

fn grant_run_error(error: GrantRunError) -> ProgramError {
    match error {
        GrantRunError::GrantTemplateMismatch => BallistaError::GrantTemplateMismatch.into(),
        GrantRunError::HashMismatch => BallistaError::HashMismatch.into(),
        GrantRunError::TemplateNotVaultEligible => BallistaError::TemplateNotVaultEligible.into(),
        GrantRunError::GrantRevoked => BallistaError::GrantRevoked.into(),
        GrantRunError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
        GrantRunError::InvalidGrantDelegate => BallistaError::InvalidGrantDelegate.into(),
        GrantRunError::GrantExpired => BallistaError::GrantExpired.into(),
        GrantRunError::GrantNotReady => BallistaError::GrantNotReady.into(),
        GrantRunError::GrantExhausted => BallistaError::GrantExhausted.into(),
        GrantRunError::BoundParamsHashMismatch => BallistaError::BoundParamsHashMismatch.into(),
        GrantRunError::AccountNotWritable => BallistaError::AccountNotWritable.into(),
        GrantRunError::InvalidRentRecipient => BallistaError::InvalidRentRecipient.into(),
    }
}

fn vault_invoke_error(error: VaultInvokeError) -> ProgramError {
    match error {
        VaultInvokeError::MissingRequiredSignature => ProgramError::MissingRequiredSignature,
        VaultInvokeError::SelfReentryForbidden => BallistaError::SelfReentryForbidden.into(),
        VaultInvokeError::IncorrectProgramId => ProgramError::IncorrectProgramId,
        VaultInvokeError::InvalidVaultAccount => BallistaError::InvalidVaultAccount.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        error::vm_error,
        process_instruction,
        processor::{execute::test_clock, tests_support::TestAccount},
        utils::hash::sha256_slice_list,
    };
    use ballista_common::{
        instruction::{
            encode_close_grant, encode_create_grant, encode_revoke_grant, encode_run,
            encode_run_as_grant, encode_run_checked, encode_run_inline, encode_vault_owner_invoke,
        },
        template::*,
    };

    fn make_template_account(
        creator_key: [u8; 32],
        template_id: u16,
        flags: u8,
        finalized: bool,
        payload: &[u8],
    ) -> (Address, Vec<u8>, [u8; 32]) {
        let creator_addr = Address::new_from_array(creator_key);
        let (tpl_addr, bump) = pda::get_template_address(&creator_addr, template_id).expect("pda");
        let payload_hash = sha256(payload);
        let program = ProgramView::parse(payload).expect("parse");
        let manifest = program
            .verify(crate::ID.as_array(), flags, Some(&sha256_slice_list))
            .expect("verify");
        let header = if finalized {
            TemplateAccountHeader::new_finalized(
                creator_key,
                template_id,
                bump,
                flags,
                payload.len(),
                payload_hash,
                manifest,
            )
            .unwrap()
        } else {
            TemplateAccountHeader::new_uploading(
                creator_key,
                template_id,
                bump,
                flags,
                payload.len(),
                payload_hash,
            )
            .unwrap()
        };
        let mut data = vec![0u8; TEMPLATE_ACCOUNT_HEADER_LEN + payload.len()];
        data[..TEMPLATE_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
        if finalized {
            data[TEMPLATE_ACCOUNT_HEADER_LEN..].copy_from_slice(payload);
        }
        (tpl_addr, data, payload_hash)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_grant_account(
        owner: [u8; 32],
        policy_template: [u8; 32],
        template_payload_hash: [u8; 32],
        salt: u16,
        grant_id: u16,
        flags: u8,
        delegate: [u8; 32],
        bound_params_hash: [u8; 32],
        max_runs: u32,
        expiry_ts: i64,
        ready_slot: u64,
        initial_state: &[u8],
    ) -> (Address, u8, Address, Vec<u8>) {
        let (vault_pda, vault_bump) =
            pda::get_vault_address(&owner, &policy_template, salt).expect("vault pda");
        let (grant_pda, grant_bump) =
            pda::get_grant_address(vault_pda.as_array(), grant_id).expect("grant pda");
        let header = GrantAccountHeader::new(
            grant_bump,
            vault_bump,
            flags,
            initial_state.len() as u8,
            salt,
            grant_id,
            owner,
            policy_template,
            template_payload_hash,
            delegate,
            bound_params_hash,
            max_runs,
            expiry_ts,
            ready_slot,
        )
        .expect("valid grant header");
        let mut data = vec![0u8; GrantAccountHeader::account_len(initial_state.len())];
        data[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
        data[GRANT_ACCOUNT_HEADER_LEN..].copy_from_slice(initial_state);
        (vault_pda, vault_bump, grant_pda, data)
    }

    fn ai_agent_daily_spend_policy() -> Vec<u8> {
        let mut b = ProgramBuilder::new();
        b.flags(PROGRAM_FLAG_EMIT_EVENT);
        // Runtime account 0: PolicyVault PDA (`ACCOUNT_VAULT_SIGNER`), 1: grant_pda (read-only/strict-ro for post-condition inspection).
        let _vault = b.account(ACCOUNT_VAULT_SIGNER, None, None, 0);
        let _grant_slot = b.account(ACCOUNT_STRICT_READONLY, None, None, 0);

        let in_spend = b.input(INPUT_U64, 0);
        let in_expected_runs = b.input(INPUT_U64, 0);
        let spend = b.load_input(in_spend);
        let expected_runs = b.load_input(in_expected_runs);

        // Verify all 7 META_GRANT_* sub-ops and bound params (daily_limit: u64 @ 0, tag: bytes[4] @ 8).
        let g_owner = b.grant_owner();
        let g_delegate = b.grant_delegate();
        let g_caller = b.grant_caller();
        let g_ready = b.grant_ready_slot();
        let g_expiry = b.grant_expiry_ts();
        let g_runs = b.grant_runs_used();
        let g_max = b.grant_max_runs();

        let caller_ok = b.eq_fixed(false, false, g_caller, g_delegate);
        b.require(caller_ok);
        let owner_ne_del = b.eq_fixed(false, true, g_owner, g_delegate);
        b.require(owner_ne_del);
        let runs_ok = b.cmp64(CMP_EQ, g_runs, expected_runs);
        b.require(runs_ok);
        let ready_ok = b.cmp64_imm(CMP_GTE, g_ready, 0);
        b.require(ready_ok);
        let exp_ok = b.cmp64_imm(CMP_GTE | CMP_FLAG_SIGNED, g_expiry, 0);
        b.require(exp_ok);
        let max_ok = b.cmp64_imm(CMP_GTE, g_max, 0);
        b.require(max_ok);

        let daily_limit = b.read_bound_param_scalar(READ_U64, 0);
        let tag = b.read_bound_param_bytes(8, 4);
        let expected_tag = b.const_bytes(b"AGNT");
        let tag_ok = b.eq_fixed(true, false, tag, expected_tag);
        b.require(tag_ok);

        // Branchless daily window reset using OP_CLOCK + OP_SELECT + OP_READ/WRITE_GRANT_STATE.
        let now = b.clock(CLOCK_UNIX_TIMESTAMP);
        let window_start = b.read_grant_state(READ_I64, 0);
        let spent = b.read_grant_state(READ_U64, 8);
        let elapsed = b.alu64(ALU64_SUB_I64, now, window_start);
        let is_new_window = b.cmp64_imm(CMP_GTE | CMP_FLAG_SIGNED, elapsed, 86_400);
        let zero = b.const_u64(0);
        let eff_spent = b.select(BANK_W64, is_new_window, zero, spent);
        let next_spent = b.alu64(ALU64_ADD_U64, eff_spent, spend);
        let next_window = b.select(BANK_W64, is_new_window, now, window_start);
        let within_cap = b.cmp64(CMP_LTE, next_spent, daily_limit);
        b.require(within_cap);
        b.write_grant_state(READ_I64, 0, next_window);
        b.write_grant_state(READ_U64, 8, next_spent);

        // Also exercise OP_DUTCH_BOUNTY using grant.ready_slot (`flags = 0`).
        let b_min = b.const_u64(10);
        let b_max = b.const_u64(110);
        let b_dur = b.const_u64(100);
        let bounty = b.dutch_bounty(b_min, b_max, b_dur, None);
        let b_ok = b.cmp64_imm(CMP_GTE, bounty, 10);
        b.require(b_ok);

        b.build().expect("build ai agent policy")
    }

    #[test]
    fn create_grant_enforces_vault_eligibility_and_account_validation() {
        let creator = [0x11; 32];
        let owner = [0x22; 32];
        let payer = [0x33; 32];
        let delegate = [0x44; 32];

        // Simple pure program (vault-eligible when finalized with IMMUTABLE, NOT eligible without).
        let mut b = ProgramBuilder::new();
        let ok = b.const_bool(true);
        b.require(ok);
        let simple = b.build().expect("build");

        let (mut_tpl_addr, mut_tpl_data, _) = make_template_account(creator, 1, 0, true, &simple);
        let (up_tpl_addr, up_tpl_data, _) =
            make_template_account(creator, 2, TEMPLATE_FLAG_IMMUTABLE, false, &simple);
        let (elig_tpl_addr, elig_tpl_data, _) =
            make_template_account(creator, 3, TEMPLATE_FLAG_IMMUTABLE, true, &simple);

        let (vault_pda, _) =
            pda::get_vault_address(&owner, elig_tpl_addr.as_array(), 7).expect("vault");
        let (grant_pda, _) = pda::get_grant_address(vault_pda.as_array(), 1).expect("grant");

        let valid_ix = encode_create_grant(
            7,
            1,
            0,
            16,
            5,
            0,
            0,
            &delegate,
            &EMPTY_BOUND_PARAMS_HASH,
            &[],
        );

        let (fee_config_pda, fee_bump) = pda::get_fee_config_address().expect("fee_config");
        let mut owner_a = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut payer_a = TestAccount::new(payer, SYSTEM_PROGRAM_ADDRESS, true, true, 10_000, &[]);
        let mut sys_a = TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, true, 0, &[]);
        let mut grant_a = TestAccount::new(grant_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut fee_cfg_uninit =
            TestAccount::new(fee_config_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        // 0. Too few accounts (5) -> NotEnoughAccountKeys; too many (8) -> InvalidAccountRange.
        let mut elig_tpl = TestAccount::new(elig_tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &elig_tpl_data);
        let mut too_few = [owner_a.view(), payer_a.view(), elig_tpl.view(), grant_a.view(), sys_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_few, &valid_ix),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        let mut extra_a = TestAccount::new([0x77; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut too_many = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
            extra_a.view(),
            extra_a.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_many, &valid_ix),
            Err(BallistaError::InvalidAccountRange.into())
        );

        // 1. Mutable (non-immutable) template -> TemplateNotVaultEligible.
        let mut mut_tpl = TestAccount::new(mut_tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &mut_tpl_data);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            mut_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::TemplateNotVaultEligible.into())
        );

        // 2. Uploading template -> TemplateNotFinalized.
        let mut up_tpl = TestAccount::new(up_tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &up_tpl_data);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            up_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::TemplateNotFinalized.into())
        );

        // 3. Invalid AUTO_CLOSE_ON_EXHAUST with max_runs = 0 -> InvalidInstructionData.
        let bad_auto = encode_create_grant(
            7,
            1,
            GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            0,
            0,
            0,
            0,
            &delegate,
            &EMPTY_BOUND_PARAMS_HASH,
            &[],
        );
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &bad_auto),
            Err(BallistaError::InvalidInstructionData.into())
        );

        // 4. PUBLIC_DELEGATE with non-zero delegate -> InvalidInstructionData.
        let bad_pub = encode_create_grant(
            7,
            1,
            GRANT_FLAG_PUBLIC_DELEGATE,
            0,
            0,
            0,
            0,
            &delegate,
            &EMPTY_BOUND_PARAMS_HASH,
            &[],
        );
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &bad_pub),
            Err(BallistaError::InvalidInstructionData.into())
        );

        // 5. Wrong grant PDA address -> InvalidGrantAccount.
        let mut wrong_grant = TestAccount::new([0x99; 32], SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            wrong_grant.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidGrantAccount.into())
        );

        // 6. Missing owner signature -> MissingRequiredSignature.
        let mut unsig_owner = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut accts = [
            unsig_owner.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(ProgramError::MissingRequiredSignature)
        );

        // 7. Non-writable payer -> AccountNotWritable.
        let mut ro_payer = TestAccount::new(payer, SYSTEM_PROGRAM_ADDRESS, true, false, 10_000, &[]);
        let mut accts = [
            owner_a.view(),
            ro_payer.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fee_cfg_uninit.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::AccountNotWritable.into())
        );

        // 8. Wrong fee_config PDA -> InvalidFeeConfig.
        let mut wrong_fc = TestAccount::new([0xEE; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            wrong_fc.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // 9. Active grant fee requires matching writable non-aliased treasury.
        let treasury = [0x66; 32];
        let fc_header = FeeConfigHeader::new(
            fee_bump,
            [0x11; 32],
            treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let mut fc_live = TestAccount::new(
            fee_config_pda.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            10_000,
            fc_header.as_bytes(),
        );
        // Missing treasury -> InvalidFeeTreasury.
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fc_live.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        // Readonly treasury -> AccountNotWritable.
        let mut tr_ro = TestAccount::new(treasury, SYSTEM_PROGRAM_ADDRESS, false, false, 100, &[]);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fc_live.view(),
            tr_ro.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::AccountNotWritable.into())
        );
        // Treasury aliasing vault_pda -> InvalidFeeTreasury.
        let fc_alias_vault = FeeConfigHeader::new(
            fee_bump,
            [0x11; 32],
            vault_pda.to_bytes(),
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let mut fc_vault_tr = TestAccount::new(
            fee_config_pda.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            10_000,
            fc_alias_vault.as_bytes(),
        );
        let mut vault_tr =
            TestAccount::new(vault_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, true, 100, &[]);
        let mut accts = [
            owner_a.view(),
            payer_a.view(),
            elig_tpl.view(),
            grant_a.view(),
            sys_a.view(),
            fc_vault_tr.view(),
            vault_tr.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &valid_ix),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
    }

    #[test]
    fn revoke_grant_and_close_grant_enforce_owner_expiry_and_anti_rent_theft() {
        let owner = [0x22; 32];
        let stranger = [0x88; 32];
        let tpl = [0x33; 32];
        let hash = [0x44; 32];
        let delegate = [0x55; 32];

        // 1. RevokeGrant: rejects wrong owner, succeeds idempotently for owner.
        let (_, _, grant_pda, grant_data) = make_grant_account(
            owner,
            tpl,
            hash,
            0,
            1,
            0,
            delegate,
            EMPTY_BOUND_PARAMS_HASH,
            10,
            1_000,
            0,
            &[0xAA; 16],
        );
        let mut owner_a = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, true, false, 100, &[]);
        let mut stranger_a = TestAccount::new(stranger, SYSTEM_PROGRAM_ADDRESS, true, true, 50, &[]);
        let mut grant_a = TestAccount::new(grant_pda.to_bytes(), crate::ID.to_bytes(), false, true, 2_000, &grant_data);

        let mut bad_rev = [stranger_a.view(), grant_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut bad_rev, &encode_revoke_grant()),
            Err(BallistaError::InvalidGrantOwner.into())
        );

        let mut ok_rev = [owner_a.view(), grant_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut ok_rev, &encode_revoke_grant()),
            Ok(())
        );
        assert!(GrantAccount::parse(&ok_rev[1].try_borrow().unwrap())
            .unwrap()
            .header()
            .is_revoked());
        // Idempotent second revoke.
        assert_eq!(
            process_instruction(&crate::ID, &mut ok_rev, &encode_revoke_grant()),
            Ok(())
        );

        // 2. CloseGrant: self-alias rent_recipient == grant_pda forbidden even for owner.
        let mut self_alias = [owner_a.view(), grant_a.view(), grant_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut self_alias, &encode_close_grant()),
            Err(BallistaError::InvalidRentRecipient.into())
        );

        // 3. Permissionless CloseGrant: rejected before/at expiry, rejected for wrong recipient,
        // succeeds after expiry to owner, zeroes all data & transfers all lamports!
        let mut owner_rr = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, false, true, 100, &[]);
        test_clock::set(10, 1_000, 1); // now == expiry_ts -> NOT expired yet!
        let mut not_exp = [stranger_a.view(), grant_a.view(), owner_rr.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut not_exp, &encode_close_grant()),
            Err(BallistaError::GrantNotExpired.into())
        );

        test_clock::set(11, 1_001, 1); // now > expiry_ts -> expired!
        // Stranger trying to steal rent -> InvalidRentRecipient!
        let mut theft = [stranger_a.view(), grant_a.view(), stranger_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut theft, &encode_close_grant()),
            Err(BallistaError::InvalidRentRecipient.into())
        );
        // Stranger sweeping rent to owner -> succeeds!
        let mut sweep = [stranger_a.view(), grant_a.view(), owner_rr.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut sweep, &encode_close_grant()),
            Ok(())
        );
        assert_eq!(sweep[2].lamports(), 2_100);
        assert_eq!(sweep[1].lamports(), 0);
        assert_eq!(sweep[1].data_len(), 0);

        // 4. Non-expiring grant: non-owner -> InvalidGrantOwner; owner closes anytime to any writable recipient!
        let (_, _, g2_pda, g2_data) = make_grant_account(
            owner,
            tpl,
            hash,
            0,
            2,
            0,
            delegate,
            EMPTY_BOUND_PARAMS_HASH,
            0,
            0,
            0,
            &[0xBB; 8],
        );
        let mut g2 = TestAccount::new(g2_pda.to_bytes(), crate::ID.to_bytes(), false, true, 3_000, &g2_data);
        let mut non_exp_stranger = [stranger_a.view(), g2.view(), owner_rr.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut non_exp_stranger, &encode_close_grant()),
            Err(BallistaError::InvalidGrantOwner.into())
        );
        let mut owner_close_any = [owner_a.view(), g2.view(), stranger_a.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut owner_close_any, &encode_close_grant()),
            Ok(())
        );
        assert_eq!(owner_close_any[2].lamports(), 3_050);
        assert_eq!(owner_close_any[1].lamports(), 0);
        assert_eq!(owner_close_any[1].data_len(), 0);
    }

    #[test]
    fn run_as_grant_ai_agent_state_post_condition_auto_close_and_rejections() {
        let creator = [0x11; 32];
        let owner = [0x22; 32];
        let delegate = [0x44; 32];
        let other_caller = [0x55; 32];

        let payload = ai_agent_daily_spend_policy();
        let (tpl_addr, tpl_data, tpl_hash) =
            make_template_account(creator, 10, TEMPLATE_FLAG_IMMUTABLE, true, &payload);

        // Running a vault/grant template via Run, RunChecked, or RunInline MUST fail with GrantRequired!
        let mut tpl_view_ro = TestAccount::new(tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &tpl_data);
        let mut dummy_a0 = TestAccount::new([0x71; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut dummy_a1 = TestAccount::new([0x72; 32], crate::ID.to_bytes(), false, false, 0, &[]);
        let mut run_accts = [tpl_view_ro.view(), dummy_a0.view(), dummy_a1.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut run_accts, &encode_run(RunFlags::NONE, &[0u8; 16])),
            Err(BallistaError::GrantRequired.into())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut run_accts,
                &encode_run_checked(RunFlags::NONE, &tpl_hash, CAP_VAULT_ELIGIBLE, &[0u8; 16])
            ),
            Err(BallistaError::GrantRequired.into())
        );
        let mut inline_accts = [dummy_a0.view(), dummy_a1.view()];
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut inline_accts,
                &encode_run_inline(RunFlags::NONE, &payload, &[0u8; 16])
            ),
            Err(BallistaError::GrantRequired.into())
        );

        // Build bound_params: daily_limit = 1000u64 || b"AGNT"
        let mut bound_params = Vec::with_capacity(12);
        bound_params.extend_from_slice(&1_000u64.to_le_bytes());
        bound_params.extend_from_slice(b"AGNT");
        let bp_hash = sha256(&bound_params);

        // Grant with max_runs = 2, AUTO_CLOSE_ON_EXHAUST, ready_slot = 500, expiry_ts = 2_000_000,
        // initial state = [window_start = 1_000_000i64, spent = 0u64] (16 B).
        let mut init_state = [0u8; 16];
        init_state[0..8].copy_from_slice(&1_000_000i64.to_le_bytes());
        let (vault_pda, _, grant_pda, grant_data) = make_grant_account(
            owner,
            tpl_addr.to_bytes(),
            tpl_hash,
            3,
            9,
            GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            delegate,
            bp_hash,
            2,
            2_000_000,
            500,
            &init_state,
        );

        let mut tpl_a = TestAccount::new(tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &tpl_data);
        let mut grant_a = TestAccount::new(grant_pda.to_bytes(), crate::ID.to_bytes(), false, true, 5_000, &grant_data);
        let mut vault_a = TestAccount::new(vault_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut caller_a = TestAccount::new(delegate, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut owner_rr = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, false, true, 1_000, &[]);

        let make_run_data = |spend: u64, exp_runs: u64, trailer: Option<&[u8]>| -> Vec<u8> {
            let mut d = Vec::new();
            d.extend_from_slice(&spend.to_le_bytes());
            d.extend_from_slice(&exp_runs.to_le_bytes());
            if let Some(t) = trailer {
                d.extend_from_slice(t);
            }
            d
        };

        // Rejection: before ready_slot -> GrantNotReady.
        test_clock::set(499, 1_000_100, 1);
        let ix_early = encode_run_as_grant(RunFlags::NONE, &bound_params, &make_run_data(600, 0, None));
        let mut accts = [
            tpl_a.view(),
            grant_a.view(),
            vault_a.view(),
            caller_a.view(),
            owner_rr.view(),
            vault_a.view(),
            grant_a.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_early),
            Err(BallistaError::GrantNotReady.into())
        );

        // Rejection: after expiry_ts -> GrantExpired.
        test_clock::set(500, 2_000_001, 1);
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_early),
            Err(BallistaError::GrantExpired.into())
        );

        // Rejection: wrong bound_params -> BoundParamsHashMismatch.
        test_clock::set(500, 1_000_100, 1);
        let ix_bad_bp = encode_run_as_grant(RunFlags::NONE, b"wrong", &make_run_data(600, 0, None));
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_bad_bp),
            Err(BallistaError::BoundParamsHashMismatch.into())
        );

        // Rejection: wrong delegate -> InvalidGrantDelegate.
        let mut wrong_caller = TestAccount::new(other_caller, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut bad_del_accts = [
            tpl_a.view(),
            grant_a.view(),
            vault_a.view(),
            wrong_caller.view(),
            owner_rr.view(),
            vault_a.view(),
            grant_a.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut bad_del_accts, &ix_early),
            Err(BallistaError::InvalidGrantDelegate.into())
        );

        // Rejection: Ballista-owned vault_pda -> InvalidVaultAccount.
        let mut bad_vault = TestAccount::new(vault_pda.to_bytes(), crate::ID.to_bytes(), false, false, 0, &[]);
        let mut bad_v_accts = [
            tpl_a.view(),
            grant_a.view(),
            bad_vault.view(),
            caller_a.view(),
            owner_rr.view(),
            bad_vault.view(),
            grant_a.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut bad_v_accts, &ix_early),
            Err(BallistaError::InvalidVaultAccount.into())
        );

        // Run 1: spend 600 within cap 1000, with Lighthouse AccountDataEq post-condition verifying
        // flushed `grant.state` == [1_000_000i64, 600u64] at offset 200!
        let mut exp_state1 = [0u8; 16];
        exp_state1[0..8].copy_from_slice(&1_000_000i64.to_le_bytes());
        exp_state1[8..16].copy_from_slice(&600u64.to_le_bytes());
        let trailer1 = encode_post_conditions(&[PostCondition::AccountDataEq {
            account_index: 1,
            offset: GRANT_ACCOUNT_HEADER_LEN as u16,
            expected: &exp_state1,
        }])
        .unwrap();
        let ix1 = encode_run_as_grant(
            RunFlags::HAS_TRAILER,
            &bound_params,
            &make_run_data(600, 0, Some(&trailer1)),
        );
        assert_eq!(process_instruction(&crate::ID, &mut accts, &ix1), Ok(()));
        {
            let d = accts[1].try_borrow().unwrap();
            let parsed = GrantAccount::parse(&d).unwrap();
            assert_eq!(parsed.header().runs_used(), 1);
            assert_eq!(parsed.state(), &exp_state1);
        }
        // Not exhausted yet -> grant_pda still open.
        assert_eq!(accts[1].lamports(), 5_000);
        assert_eq!(accts[4].lamports(), 1_000);

        // Over-cap attempt on same day (600 + 401 > 1000) -> RequirementFailed (and state/runs rolled back by host?
        // Note: on host tests without SVM tx rollback, `runs_used` was incremented before VM, so test over-cap
        // on a fresh grant copy!).
        {
            let mut g_copy = TestAccount::new(
                grant_pda.to_bytes(),
                crate::ID.to_bytes(),
                false,
                true,
                5_000,
                &accts[1].try_borrow().unwrap(),
            );
            let mut over_accts = [
                tpl_a.view(),
                g_copy.view(),
                vault_a.view(),
                caller_a.view(),
                owner_rr.view(),
                vault_a.view(),
                g_copy.view(),
            ];
            let ix_over = encode_run_as_grant(
                RunFlags::NONE,
                &bound_params,
                &make_run_data(401, 1, None),
            );
            let err = process_instruction(&crate::ID, &mut over_accts, &ix_over).unwrap_err();
            let ProgramError::Custom(code) = err else {
                panic!("{err:?}")
            };
            assert_eq!(
                decode_error(code).0,
                BallistaError::RequirementFailed.code()
            );
        }

        // Run 2 (next day: window resets branchlessly, spend 900 <= 1000):
        // Flushes state BEFORE post-condition verifies `[1_100_000i64, 900u64]`,
        // THEN auto-closes `grant_pda` (`new_runs == max_runs == 2`) and refunds 5_000 lamports to owner!
        test_clock::set(550, 1_100_000, 1);
        let mut exp_state2 = [0u8; 16];
        exp_state2[0..8].copy_from_slice(&1_100_000i64.to_le_bytes());
        exp_state2[8..16].copy_from_slice(&900u64.to_le_bytes());
        let trailer2 = encode_post_conditions(&[PostCondition::AccountDataEq {
            account_index: 1,
            offset: GRANT_ACCOUNT_HEADER_LEN as u16,
            expected: &exp_state2,
        }])
        .unwrap();
        let ix2 = encode_run_as_grant(
            RunFlags::HAS_TRAILER,
            &bound_params,
            &make_run_data(900, 1, Some(&trailer2)),
        );
        assert_eq!(process_instruction(&crate::ID, &mut accts, &ix2), Ok(()));
        assert_eq!(accts[1].lamports(), 0);
        assert_eq!(accts[1].data_len(), 0);
        assert_eq!(accts[4].lamports(), 6_000);
    }

    #[test]
    fn read_bound_param_and_grant_state_all_types_and_bounds_errors() {
        let creator = [0x11; 32];
        let owner = [0x22; 32];

        // Program exercising dyn bound_param read/bytes + all scalar grant state types.
        let mut b = ProgramBuilder::new();
        let off_in = b.input(INPUT_U64, 0);
        let len_in = b.input(INPUT_U64, 0);
        let off = b.load_input(off_in);
        let len = b.load_input(len_in);
        let dyn_bytes = b.read_bound_param_bytes_dyn(off, Ok(len));
        let blen = b.bytes_len(dyn_bytes);
        let ok_len = b.cmp64(CMP_EQ, blen, len);
        b.require(ok_len);

        let v_bool = b.const_bool(true);
        let v_u8 = b.const_u64(0xAB);
        let v_u16 = b.const_u64(0x1234);
        let v_u32 = b.const_u64(0xDEAD_BEEF);
        let v_i32 = b.const_i64(-12345);
        let v_u128 = b.const_u128(0x0102_0304_0506_0708_090A_0B0C_0D0E_0F10);
        let v_pk = b.const_pubkey([0xCC; 32]);

        b.write_grant_state(READ_BOOL, 0, v_bool);
        b.write_grant_state(READ_U8, 1, v_u8);
        b.write_grant_state(READ_U16, 2, v_u16);
        b.write_grant_state(READ_U32, 4, v_u32);
        b.write_grant_state(READ_I32, 8, v_i32);
        b.write_grant_state(READ_U128, 16, v_u128);
        b.write_grant_state(READ_PUBKEY, 32, v_pk);

        let r_bool = b.read_grant_state(READ_BOOL, 0);
        b.require(r_bool);
        let r_u8 = b.read_grant_state(READ_U8, 1);
        let c1 = b.cmp64_imm(CMP_EQ, r_u8, 0xAB);
        b.require(c1);
        let r_u16 = b.read_grant_state(READ_U16, 2);
        let c2 = b.cmp64_imm(CMP_EQ, r_u16, 0x1234);
        b.require(c2);
        let r_u32 = b.read_grant_state(READ_U32, 4);
        let c3 = b.cmp64_imm(CMP_EQ, r_u32, 0xDEAD_BEEF);
        b.require(c3);
        let r_i32 = b.read_grant_state(READ_I32, 8);
        let c4 = b.cmp64_imm(CMP_EQ | CMP_FLAG_SIGNED, r_i32, (-12345i32) as u32);
        b.require(c4);
        let r_u128 = b.read_grant_state(READ_U128, 16);
        let c5 = b.cmp128(CMP_EQ, r_u128, v_u128);
        b.require(c5);
        let r_pk = b.read_grant_state(READ_PUBKEY, 32);
        let c6 = b.eq_fixed(false, false, r_pk, v_pk);
        b.require(c6);

        let payload = b.build().expect("build");
        let (tpl_addr, tpl_data, tpl_hash) =
            make_template_account(creator, 11, TEMPLATE_FLAG_IMMUTABLE, true, &payload);
        let bp = b"0123456789ABCDEF";
        let bp_hash = sha256(bp);

        // 1. Happy path with 64 B grant state and public delegate (non-signer caller!).
        let (vault_pda, _, grant_pda, grant_data) = make_grant_account(
            owner,
            tpl_addr.to_bytes(),
            tpl_hash,
            0,
            1,
            GRANT_FLAG_PUBLIC_DELEGATE,
            [0u8; 32],
            bp_hash,
            0,
            0,
            0,
            &[0u8; 64],
        );
        let mut tpl_a = TestAccount::new(tpl_addr.to_bytes(), crate::ID.to_bytes(), false, false, 100, &tpl_data);
        let mut grant_a = TestAccount::new(grant_pda.to_bytes(), crate::ID.to_bytes(), false, true, 1000, &grant_data);
        let mut vault_a = TestAccount::new(vault_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut caller_a = TestAccount::new([0x99; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        let mut run_in = Vec::with_capacity(16);
        run_in.extend_from_slice(&4u64.to_le_bytes());
        run_in.extend_from_slice(&6u64.to_le_bytes());
        let ix = encode_run_as_grant(RunFlags::NONE, bp, &run_in);
        let mut accts = [tpl_a.view(), grant_a.view(), vault_a.view(), caller_a.view()];
        assert_eq!(process_instruction(&crate::ID, &mut accts, &ix), Ok(()));

        // 2. BoundParamsOutOfRange when dyn offset + len > bp.len().
        let mut bad_in = Vec::with_capacity(16);
        bad_in.extend_from_slice(&12u64.to_le_bytes());
        bad_in.extend_from_slice(&6u64.to_le_bytes());
        let ix_oob = encode_run_as_grant(RunFlags::NONE, bp, &bad_in);
        let err = process_instruction(&crate::ID, &mut accts, &ix_oob).unwrap_err();
        let ProgramError::Custom(code) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            decode_error(code).0,
            BallistaError::BoundParamsOutOfRange.code()
        );

        // 3. GrantStateOutOfBounds when grant has only 16 B state (< 64 B written).
        let (_, _, short_grant_pda, short_grant_data) = make_grant_account(
            owner,
            tpl_addr.to_bytes(),
            tpl_hash,
            0,
            2,
            GRANT_FLAG_PUBLIC_DELEGATE,
            [0u8; 32],
            bp_hash,
            0,
            0,
            0,
            &[0u8; 16],
        );
        let mut short_g = TestAccount::new(short_grant_pda.to_bytes(), crate::ID.to_bytes(), false, true, 1000, &short_grant_data);
        let mut short_accts = [tpl_a.view(), short_g.view(), vault_a.view(), caller_a.view()];
        let err_st = process_instruction(&crate::ID, &mut short_accts, &ix).unwrap_err();
        let ProgramError::Custom(code_st) = err_st else {
            panic!("{err_st:?}")
        };
        assert_eq!(
            decode_error(code_st).0,
            BallistaError::GrantStateOutOfBounds.code()
        );
    }

    #[test]
    fn vault_owner_invoke_enforces_owner_self_reentry_vault_pda_and_masks() {
        let owner = [0x22; 32];
        let policy_tpl = [0x33; 32];
        let salt = 5u16;
        let (vault_pda, vault_bump) =
            pda::get_vault_address(&owner, &policy_tpl, salt).expect("vault");

        let mut owner_s = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, true, false, 0, &[]);
        let mut owner_ns = TestAccount::new(owner, SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut vault_sys = TestAccount::new(vault_pda.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, true, 100, &[]);
        let mut vault_ballista = TestAccount::new(vault_pda.to_bytes(), crate::ID.to_bytes(), false, true, 100, &[]);
        let mut target_self = TestAccount::new_full(crate::ID.to_bytes(), [0; 32], false, false, true, 0, &[]);
        let mut target_non_exec = TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, false, 0, &[]);
        let mut target_ok = TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, true, 0, &[]);
        let mut extra_ro = TestAccount::new([0x77; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        let ix_pass = encode_vault_owner_invoke(&policy_tpl, salt, vault_bump, None, &[1, 2, 3]);

        // 1. Missing owner signer -> MissingRequiredSignature.
        let mut accts = [owner_ns.view(), vault_sys.view(), target_ok.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_pass),
            Err(ProgramError::MissingRequiredSignature)
        );

        // 2. Target == crate::ID -> SelfReentryForbidden (6047).
        let mut accts = [owner_s.view(), vault_sys.view(), target_self.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_pass),
            Err(BallistaError::SelfReentryForbidden.into())
        );

        // 3. Target not executable -> IncorrectProgramId.
        let mut accts = [owner_s.view(), vault_sys.view(), target_non_exec.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_pass),
            Err(ProgramError::IncorrectProgramId)
        );

        // 4. Vault owned by Ballista -> InvalidVaultAccount.
        let mut accts = [owner_s.view(), vault_ballista.view(), target_ok.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_pass),
            Err(BallistaError::InvalidVaultAccount.into())
        );

        // 5. Wrong vault bump -> InvalidVaultAccount.
        let bad_bump = vault_bump.wrapping_sub(1);
        let ix_bad_bump = encode_vault_owner_invoke(&policy_tpl, salt, bad_bump, None, &[1, 2, 3]);
        let mut accts = [owner_s.view(), vault_sys.view(), target_ok.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_bad_bump),
            Err(BallistaError::InvalidVaultAccount.into())
        );

        // 6. Explicit masks with out-of-range bit -> InvalidInstructionData.
        let ix_bad_mask = encode_vault_owner_invoke(&policy_tpl, salt, vault_bump, Some((1 << 1, 0)), &[]);
        let mut accts = [owner_s.view(), vault_sys.view(), target_ok.view(), extra_ro.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_bad_mask),
            Err(BallistaError::InvalidInstructionData.into())
        );

        // 7. Explicit masks requesting writable on read-only account -> AccountNotWritable.
        let ix_bad_w = encode_vault_owner_invoke(&policy_tpl, salt, vault_bump, Some((1 << 0, 0)), &[]);
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_bad_w),
            Err(BallistaError::AccountNotWritable.into())
        );

        // 8. Explicit masks requesting signer on non-signer non-vault account -> MissingRequiredSignature.
        let ix_bad_s = encode_vault_owner_invoke(&policy_tpl, salt, vault_bump, Some((0, 1 << 0)), &[]);
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &ix_bad_s),
            Err(ProgramError::MissingRequiredSignature)
        );
        let _ = vm_error(BallistaError::InvalidVaultAccount, 0);
    }
}
