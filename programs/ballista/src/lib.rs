//! The Ballista `BVM2` + Lighthouse v2 + Phase 2 Capabilities (`PolicyVault` / `Grant`) on-chain
//! program.
//!
//! Custody & PDA signing boundary: Ballista is NOT a multisig. Every `PolicyVault` has one single
//! `owner` pubkey (EOA, hardware wallet, or Squads Vault PDA) and one immutable `policy_template`,
//! and is unconditionally escapable by its `owner` via `VaultOwnerInvoke` (`disc = 13`). PDA
//! signing is strictly restricted to:
//! 1. `TemplateAccount` PDA creation in `CreateTemplate` and `BeginTemplate`
//!    (`["template", creator, template_id_le, bump]`);
//! 2. `GrantAccount` PDA creation in `CreateGrant`
//!    (`["grant", vault_pda, grant_id_le, grant_bump]`);
//! 3. `PolicyVault` PDA signing (`["vault", owner, policy_template, salt_le, vault_bump]`) solely
//!    in `RunAsGrant` via `OP_INVOKE_VAULT_SIGNED` (gated by `CAP_VAULT_ELIGIBLE`) and in
//!    `VaultOwnerInvoke` (signed by `owner`, refusing `target_program == crate::ID`);
//! 4. `FeeConfig` PDA creation in `InitFeeConfig` (`disc = 14`, `["fee_config", bump]`),
//!    authorized solely by the program's BPF Loader Upgradeable v3 `ProgramData` upgrade
//!    authority.
//!
//! Standard `Run` / `RunChecked` / `RunInline` and `OP_INVOKE` NEVER pass PDA signer seeds (`&[]`).
//!
//! Memory: a run sizes its register banks and CPI buffers once from the program header (allocating
//! zero bytes for CPI buffers when `program.cpis.is_empty()`), and reuses them across all loops
//! and invocations without any loop snapshot buffer.
//!
//! Complete `unsafe` inventory (release build, excluding `cu-profile`):
//! 1. `utils/hash.rs`: `sol_sha256` syscall invocations (`sha256`, `sha256_pair`, `sha256_slices3`,
//!    `sha256_slice_list`).
//! 2. `utils/pda.rs`: `Preimage::push_seed` / `seal` writing into a bounds-checked `MaybeUninit`
//!    seed buffer; `HashInput::off_curve` calling `sol_sha256` and `sol_curve_validate_point`.
//! 3. `processor/introspect.rs`: `Instructions::new_unchecked` and `AccountView::borrow_unchecked`
//!    on the address-verified read-only Instructions sysvar.
//! 4. `processor/execute.rs`:
//!    - `sol_log_64_`, `sol_log_data`, and `sol_get_return_data` syscalls;
//!    - `AccountView::borrow_unchecked` in `OP_READ_ACCOUNT(BYTES)` strictly on accounts verified
//!      as `ACCOUNT_STRICT_READONLY` (where `invoke_cpi_build`/`rebind_row_accounts` block all
//!      writable CPI aliases) or non-writable accounts in zero-CPI templates;
//!    - `Vec::set_len` after filling `spare_capacity_mut` with initialized CPI metas/views;
//!    - `invoke_signed_unchecked` with `MaybeUninit<CpiAccount>` initialized for `0..count` inside
//!      `invoke_bounded::<N>` (`&[]` for `OP_INVOKE`) and `invoke_bounded_signed::<N>`
//!      (`&[vault_signer]` for `OP_INVOKE_VAULT_SIGNED` / `VaultOwnerInvoke`) after
//!      `check_borrow_mut()` on every writable meta.
//!
//! Keep this inventory current whenever adding or removing `unsafe`.

use ballista_common::{
    instruction::{
        BallistaInstruction, RunFlags, IX_RUN, IX_RUN_CHECKED, RUN_CHECKED_HEADER_LEN,
    },
    kernel::{
        authorize_lifecycle_transition, authorize_run_checked, FeeKind, LifecycleError,
        LifecycleOp, RunCheckedError,
    },
    template::{
        split_template_account_mut, ProgramView, TemplateAccount, TemplateAccountError,
        TemplateAccountHeader, CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING,
        TEMPLATE_ACCOUNT_HEADER_LEN, TEMPLATE_FLAG_IMMUTABLE,
    },
};
use error::{verifier_error, BallistaError};
use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};
use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer};
use processor::RunOrigin;
use solana_address::declare_id;
use utils::{
    hash::{pubkey_eq, sha256, sha256_slice_list},
    pda::{get_template_address, TEMPLATE_SEED},
};

pub mod error;
pub mod processor;
mod profile;
pub mod utils;

declare_id!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");

#[cfg(not(feature = "no-entrypoint"))]
mod init {
    use crate::process_instruction;
    use pinocchio::entrypoint;
    // Aligned with Solana mainnet's 64-account lock limit (`MAX_RUNTIME_ACCOUNTS = 64`).
    entrypoint!(process_instruction, 64);
}

pub fn process_instruction(
    _program_id: &Address,
    accounts: &mut [AccountView],
    instruction_data: &[u8],
) -> ProgramResult {
    // Back-to-back so the decoder can price the counter read itself.
    profile::mark(profile::TAG_CALIBRATE_A);
    profile::mark(profile::TAG_CALIBRATE_B);
    // Fast-path `Run` (6) and `RunChecked` (7) without materializing the 16-variant
    // `BallistaInstruction` enum (which carries `CreateGrant`'s 10 fields) on the hot stack.
    match instruction_data.first().copied() {
        Some(IX_RUN) => {
            let Some(&flags_raw) = instruction_data.get(1) else {
                return Err(BallistaError::InvalidInstructionData.into());
            };
            let run_flags =
                RunFlags::from_raw(flags_raw).map_err(|_| BallistaError::InvalidInstructionData)?;
            let run_data = &instruction_data[2..];
            if run_data.len() > run_flags.max_run_data_len() {
                return Err(BallistaError::InvalidInstructionData.into());
            }
            profile::mark(profile::TAG_DISPATCHED);
            run_stored_plain(accounts, run_flags, run_data)
        }
        Some(IX_RUN_CHECKED) => {
            let Some((hdr, run_data)) = instruction_data[1..].split_at_checked(RUN_CHECKED_HEADER_LEN)
            else {
                return Err(BallistaError::InvalidInstructionData.into());
            };
            let run_flags =
                RunFlags::from_raw(hdr[0]).map_err(|_| BallistaError::InvalidInstructionData)?;
            if run_data.len() > run_flags.max_run_data_len() {
                return Err(BallistaError::InvalidInstructionData.into());
            }
            let expected_payload_hash: &[u8; 32] = hdr[1..33]
                .try_into()
                .map_err(|_| BallistaError::InvalidInstructionData)?;
            let required_cap_flags = u32::from_le_bytes([hdr[33], hdr[34], hdr[35], hdr[36]]);
            profile::mark(profile::TAG_DISPATCHED);
            run_stored_checked(
                accounts,
                run_flags,
                expected_payload_hash,
                required_cap_flags,
                run_data,
            )
        }
        _ => dispatch_other_instruction(accounts, instruction_data),
    }
}

#[inline(never)]
fn dispatch_other_instruction(
    accounts: &mut [AccountView],
    instruction_data: &[u8],
) -> ProgramResult {
    let instruction = BallistaInstruction::parse(instruction_data)
        .map_err(|_| BallistaError::InvalidInstructionData)?;
    profile::mark(profile::TAG_DISPATCHED);

    match instruction {
        BallistaInstruction::CreateTemplate {
            template_id,
            flags,
            payload_hash,
            payload,
        } => create_template(accounts, template_id, flags, payload_hash, payload),
        BallistaInstruction::BeginTemplate {
            template_id,
            flags,
            payload_len,
            payload_hash,
        } => begin_template(accounts, template_id, flags, payload_len, payload_hash),
        BallistaInstruction::WriteTemplateChunk { offset, bytes } => {
            write_template_chunk(accounts, offset, bytes)
        }
        BallistaInstruction::FinalizeTemplate => finalize_template(accounts),
        BallistaInstruction::CancelTemplate => cancel_template(accounts),
        BallistaInstruction::CloseTemplate => close_template(accounts),
        BallistaInstruction::Run { .. } | BallistaInstruction::RunChecked { .. } => {
            Err(BallistaError::InvalidInstructionData.into())
        }
        BallistaInstruction::RunInline {
            run_flags,
            program_bytes,
            run_data,
        } => run_inline(accounts, run_flags, program_bytes, run_data),
        BallistaInstruction::CreateGrant {
            salt,
            grant_id,
            flags,
            state_len,
            max_runs,
            expiry_ts,
            ready_slot,
            delegate,
            bound_params_hash,
            initial_state,
        } => processor::grant::create_grant(
            accounts,
            salt,
            grant_id,
            flags,
            state_len,
            max_runs,
            expiry_ts,
            ready_slot,
            delegate,
            bound_params_hash,
            initial_state,
        ),
        BallistaInstruction::RevokeGrant => processor::grant::revoke_grant(accounts),
        BallistaInstruction::CloseGrant => processor::grant::close_grant(accounts),
        BallistaInstruction::RunAsGrant {
            run_flags,
            bound_params,
            run_data,
        } => processor::grant::run_as_grant(accounts, run_flags, bound_params, run_data),
        BallistaInstruction::VaultOwnerInvoke {
            policy_template,
            salt,
            vault_bump,
            flags: _,
            explicit_masks,
            cpi_data,
        } => processor::grant::vault_owner_invoke(
            accounts,
            policy_template,
            salt,
            vault_bump,
            explicit_masks,
            cpi_data,
        ),
        BallistaInstruction::InitFeeConfig {
            flags,
            authority,
            treasury,
            template_fee_lamports,
            grant_fee_lamports,
        } => processor::fee::init_fee_config(
            accounts,
            flags,
            authority,
            treasury,
            template_fee_lamports,
            grant_fee_lamports,
        ),
        BallistaInstruction::UpdateFeeConfig {
            flags,
            new_authority,
            new_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        } => processor::fee::update_fee_config(
            accounts,
            flags,
            new_authority,
            new_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        ),
    }
}

fn lifecycle_error(error: LifecycleError) -> ProgramError {
    match error {
        LifecycleError::NotUploading => BallistaError::TemplateNotUploading.into(),
        LifecycleError::NotFinalized => BallistaError::TemplateNotFinalized.into(),
        LifecycleError::Immutable => BallistaError::TemplateImmutable.into(),
    }
}

fn run_checked_error(error: RunCheckedError) -> ProgramError {
    match error {
        RunCheckedError::HashMismatch => BallistaError::HashMismatch.into(),
        RunCheckedError::CapabilityMismatch => BallistaError::CapabilityMismatch.into(),
    }
}

#[inline(never)]
fn create_template(
    accounts: &mut [AccountView],
    template_id: u16,
    flags: u8,
    payload_hash: &[u8; 32],
    payload: &[u8],
) -> ProgramResult {
    let program = ProgramView::parse(payload).map_err(verifier_error)?;
    let manifest = program
        .verify(crate::ID.as_array(), flags, Some(&sha256_slice_list))
        .map_err(verifier_error)?;
    if sha256(payload) != *payload_hash {
        return Err(BallistaError::HashMismatch.into());
    }

    let (creator, template, system_program, fee_config, treasury) = match accounts {
        [creator, template, system_program, fee_config] => {
            (creator, template, system_program, fee_config, None)
        }
        [creator, template, system_program, fee_config, treasury] => {
            (creator, template, system_program, fee_config, Some(&*treasury))
        }
        _ if accounts.len() < 4 => return Err(ProgramError::NotEnoughAccountKeys),
        _ => return Err(BallistaError::InvalidAccountRange.into()),
    };
    let bump = validate_create_accounts(creator, template, system_program, template_id)?;
    let fee_decision = processor::fee::prepare_creation_fee(
        fee_config,
        treasury,
        FeeKind::Template,
        creator,
        &[template.address().as_array()],
    )?;
    let header = TemplateAccountHeader::new_finalized(
        creator.address().to_bytes(),
        template_id,
        bump,
        flags,
        payload.len(),
        *payload_hash,
        manifest,
    )
    .map_err(|_| BallistaError::InvalidTemplateProgram)?;
    create_template_account(
        creator,
        template,
        template_id,
        bump,
        payload.len(),
        &header,
        Some(payload),
    )?;
    processor::fee::collect_creation_fee(fee_decision, creator, treasury)
}

fn begin_template(
    accounts: &mut [AccountView],
    template_id: u16,
    flags: u8,
    payload_len: usize,
    payload_hash: &[u8; 32],
) -> ProgramResult {
    let [creator, template, system_program] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let bump = validate_create_accounts(creator, template, system_program, template_id)?;
    let header = TemplateAccountHeader::new_uploading(
        creator.address().to_bytes(),
        template_id,
        bump,
        flags,
        payload_len,
        *payload_hash,
    )
    .map_err(|_| BallistaError::InvalidTemplateProgram)?;
    create_template_account(
        creator,
        template,
        template_id,
        bump,
        payload_len,
        &header,
        None,
    )
}

fn write_template_chunk(
    accounts: &mut [AccountView],
    offset: usize,
    bytes: &[u8],
) -> ProgramResult {
    let [creator, template] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    validate_owned_writable_template(creator, template)?;
    let template_address = *template.address();

    let mut data = template.try_borrow_mut()?;
    let (header, payload) =
        split_template_account_mut(&mut data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
    validate_creator_and_pda(creator, &template_address, header)?;
    authorize_lifecycle_transition(header.state(), header.flags(), LifecycleOp::WriteChunk)
        .map_err(lifecycle_error)?;
    if header.written_len() != offset {
        return Err(BallistaError::InvalidChunkOffset.into());
    }
    let end = offset
        .checked_add(bytes.len())
        .filter(|end| *end <= payload.len())
        .ok_or(BallistaError::InvalidChunkOffset)?;
    payload[offset..end].copy_from_slice(bytes);
    header
        .set_written_len(end)
        .map_err(|_| BallistaError::InvalidChunkOffset)?;
    Ok(())
}

#[inline(never)]
fn finalize_template(accounts: &mut [AccountView]) -> ProgramResult {
    let (creator, template, system_program, fee_config, treasury) = match accounts {
        [creator, template, system_program, fee_config] => {
            (creator, template, system_program, fee_config, None)
        }
        [creator, template, system_program, fee_config, treasury] => {
            (creator, template, system_program, fee_config, Some(&*treasury))
        }
        _ if accounts.len() < 4 => return Err(ProgramError::NotEnoughAccountKeys),
        _ => return Err(BallistaError::InvalidAccountRange.into()),
    };
    validate_owned_writable_template(creator, template)?;
    if system_program.address() != &pinocchio_system::ID || !system_program.executable() {
        return Err(ProgramError::IncorrectProgramId);
    }

    let manifest = {
        let data = template.try_borrow()?;
        let account =
            TemplateAccount::parse(&data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
        let header = account.header();
        validate_creator_and_pda(creator, template.address(), header)?;
        authorize_lifecycle_transition(header.state(), header.flags(), LifecycleOp::Finalize)
            .map_err(lifecycle_error)?;
        if header.written_len() != header.payload_len() {
            return Err(BallistaError::InvalidChunkOffset.into());
        }
        if sha256(account.payload()) != *header.payload_hash() {
            return Err(BallistaError::HashMismatch.into());
        }
        let program = ProgramView::parse(account.payload()).map_err(verifier_error)?;
        program
            .verify(
                crate::ID.as_array(),
                header.flags(),
                Some(&sha256_slice_list),
            )
            .map_err(verifier_error)?
    };

    let fee_decision = processor::fee::prepare_creation_fee(
        fee_config,
        treasury,
        FeeKind::Template,
        creator,
        &[template.address().as_array()],
    )?;
    processor::fee::collect_creation_fee(fee_decision, creator, treasury)?;

    let mut data = template.try_borrow_mut()?;
    let (header, _) =
        split_template_account_mut(&mut data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
    header
        .finalize(manifest)
        .map_err(|_| BallistaError::InvalidTemplateAccount)?;
    Ok(())
}

fn cancel_template(accounts: &mut [AccountView]) -> ProgramResult {
    let [creator, template] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    validate_owned_writable_template(creator, template)?;
    {
        let data = template.try_borrow()?;
        let account =
            TemplateAccount::parse(&data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
        let header = account.header();
        validate_creator_and_pda(creator, template.address(), header)?;
        authorize_lifecycle_transition(header.state(), header.flags(), LifecycleOp::Cancel)
            .map_err(lifecycle_error)?;
    }

    zero_and_close_template(creator, template)
}

fn close_template(accounts: &mut [AccountView]) -> ProgramResult {
    let [creator, template] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    validate_owned_writable_template(creator, template)?;
    {
        let data = template.try_borrow()?;
        let account =
            TemplateAccount::parse(&data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
        let header = account.header();
        validate_creator_and_pda(creator, template.address(), header)?;
        authorize_lifecycle_transition(header.state(), header.flags(), LifecycleOp::Close)
            .map_err(lifecycle_error)?;
    }

    zero_and_close_template(creator, template)
}

fn zero_and_close_template(creator: &mut AccountView, template: &mut AccountView) -> ProgramResult {
    {
        let mut data = template.try_borrow_mut()?;
        data.fill(0);
    }
    let recovered = creator
        .lamports()
        .checked_add(template.lamports())
        .ok_or(ProgramError::ArithmeticOverflow)?;
    creator.set_lamports(recovered);
    template.set_lamports(0);
    template.close()
}

const GRANT_ONLY_CAPS: u32 = CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE;

#[cold]
#[inline(never)]
pub(crate) fn load_template_fallback<'a>(
    data: &'a [u8],
) -> Result<(&'a TemplateAccountHeader, ProgramView<'a>), ProgramError> {
    let parsed = TemplateAccount::parse(data).map_err(|_| BallistaError::InvalidTemplateAccount)?;
    let program = parsed.finalized_program().map_err(|e| match e {
        TemplateAccountError::NotFinalized => BallistaError::TemplateNotFinalized,
        TemplateAccountError::InvalidProgram(_) => BallistaError::InvalidTemplateProgram,
        _ => BallistaError::InvalidTemplateAccount,
    })?;
    Ok((parsed.header(), program))
}

#[inline(always)]
fn run_stored_plain(
    accounts: &mut [AccountView],
    run_flags: RunFlags,
    run_data: &[u8],
) -> ProgramResult {
    let accounts: &[AccountView] = accounts;
    let [template, runtime_accounts @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !pubkey_eq(template.owner().as_array(), crate::ID.as_array()) || template.is_data_empty() {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    let data = template.try_borrow()?;
    let (header, program) = match TemplateAccount::finalized_unchecked(&data) {
        Some(pair) => pair,
        None => load_template_fallback(&data)?,
    };
    if (header.manifest().cap_flags() & GRANT_ONLY_CAPS) != 0 {
        return Err(BallistaError::GrantRequired.into());
    }
    profile::mark(profile::TAG_TEMPLATE_LOADED);
    let result = processor::run(
        &program,
        run_flags,
        run_data,
        runtime_accounts,
        RunOrigin::Stored {
            address: template.address(),
            writable: template.is_writable(),
        },
    );
    profile::report();
    result
}

#[inline(never)]
fn run_stored_checked(
    accounts: &mut [AccountView],
    run_flags: RunFlags,
    expected_payload_hash: &[u8; 32],
    required_cap_flags: u32,
    run_data: &[u8],
) -> ProgramResult {
    let accounts: &[AccountView] = accounts;
    let [template, runtime_accounts @ ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !pubkey_eq(template.owner().as_array(), crate::ID.as_array()) || template.is_data_empty() {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    let data = template.try_borrow()?;
    let (header, program) = match TemplateAccount::finalized_unchecked(&data) {
        Some(pair) => pair,
        None => load_template_fallback(&data)?,
    };
    let cap_flags = header.manifest().cap_flags();
    authorize_run_checked(
        header.payload_hash(),
        cap_flags,
        expected_payload_hash,
        required_cap_flags,
    )
    .map_err(run_checked_error)?;
    if (cap_flags & GRANT_ONLY_CAPS) != 0 {
        return Err(BallistaError::GrantRequired.into());
    }
    profile::mark(profile::TAG_TEMPLATE_LOADED);
    let result = processor::run(
        &program,
        run_flags,
        run_data,
        runtime_accounts,
        RunOrigin::Stored {
            address: template.address(),
            writable: template.is_writable(),
        },
    );
    profile::report();
    result
}

fn run_inline(
    accounts: &mut [AccountView],
    run_flags: RunFlags,
    program_bytes: &[u8],
    run_data: &[u8],
) -> ProgramResult {
    let runtime_accounts: &[AccountView] = accounts;
    let program = ProgramView::parse(program_bytes).map_err(verifier_error)?;
    // Skip callee-set SHA-256 hashing since no TemplateAccountHeader is stored.
    let manifest = program
        .verify(crate::ID.as_array(), TEMPLATE_FLAG_IMMUTABLE, None)
        .map_err(verifier_error)?;
    if (manifest.cap_flags() & GRANT_ONLY_CAPS) != 0 {
        return Err(BallistaError::GrantRequired.into());
    }
    profile::mark(profile::TAG_TEMPLATE_LOADED);
    let result = processor::run(
        &program,
        run_flags,
        run_data,
        runtime_accounts,
        RunOrigin::Inline,
    );
    profile::report();
    result
}

/// Checks the accounts an upload needs and returns the template PDA's bump.
fn validate_create_accounts(
    creator: &AccountView,
    template: &AccountView,
    system_program: &AccountView,
    template_id: u16,
) -> Result<u8, ProgramError> {
    if !creator.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !creator.is_writable() || !template.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if system_program.address() != &pinocchio_system::ID || !system_program.executable() {
        return Err(ProgramError::IncorrectProgramId);
    }
    let (expected, bump) =
        get_template_address(creator.address(), template_id).ok_or(BallistaError::InvalidTemplateAccount)?;
    if template.address() != &expected
        || !template.owned_by(&pinocchio_system::ID)
        || !template.is_data_empty()
    {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    Ok(bump)
}

fn validate_owned_writable_template(
    creator: &AccountView,
    template: &AccountView,
) -> ProgramResult {
    if !creator.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !creator.is_writable() || !template.is_writable() {
        return Err(BallistaError::AccountNotWritable.into());
    }
    if !template.owned_by(&crate::ID) || template.is_data_empty() {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    Ok(())
}

fn validate_creator_and_pda(
    creator: &AccountView,
    template_address: &Address,
    header: &TemplateAccountHeader,
) -> ProgramResult {
    if creator.address().as_ref() != header.creator() {
        return Err(BallistaError::InvalidCreator.into());
    }
    let (expected, bump) = get_template_address(creator.address(), header.template_id())
        .ok_or(BallistaError::InvalidTemplateAccount)?;
    if template_address != &expected || header.bump() != bump {
        return Err(BallistaError::InvalidTemplateAccount.into());
    }
    Ok(())
}

fn create_template_account(
    creator: &AccountView,
    template: &mut AccountView,
    template_id: u16,
    bump: u8,
    payload_len: usize,
    header: &TemplateAccountHeader,
    initial_payload: Option<&[u8]>,
) -> ProgramResult {
    let id_bytes = template_id.to_le_bytes();
    let bump_bytes = [bump];
    let seeds = [
        Seed::from(TEMPLATE_SEED),
        Seed::from(creator.address().as_ref()),
        Seed::from(id_bytes.as_ref()),
        Seed::from(bump_bytes.as_ref()),
    ];
    let signer = Signer::from(seeds.as_slice());
    let space = TEMPLATE_ACCOUNT_HEADER_LEN + payload_len;
    if template.lamports() == 0 {
        CreateAccount::with_minimum_balance(creator, template, space as u64, &crate::ID, None)?
            .invoke_signed(&[signer])?;
    } else {
        // Someone already sent lamports to this address. Top up to rent exemption if needed, then
        // allocate and assign under the PDA signature.
        let required = Rent::get()?.try_minimum_balance(space)?;
        let shortfall = required.saturating_sub(template.lamports());
        if shortfall > 0 {
            Transfer {
                from: creator,
                to: template,
                lamports: shortfall,
            }
            .invoke()?;
        }
        Allocate {
            account: template,
            space: space as u64,
        }
        .invoke_signed(&[signer.clone()])?;
        Assign {
            account: template,
            owner: &crate::ID,
        }
        .invoke_signed(&[signer])?;
    }

    let mut data = template.try_borrow_mut()?;
    data[..TEMPLATE_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
    if let Some(payload) = initial_payload {
        data[TEMPLATE_ACCOUNT_HEADER_LEN..space].copy_from_slice(payload);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballista_common::{
        instruction::{
            encode_cancel_template, encode_close_template, encode_finalize_template, encode_run,
            encode_run_checked, encode_run_inline, encode_write_template_chunk,
        },
        template::{
            ProgramBuilder, CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_ZERO_CPI,
            INPUT_U64, TEMPLATE_STATE_FINALIZED, TEMPLATE_STATE_UPLOADING,
        },
    };
    use processor::tests_support::TestAccount;

    fn sample_program() -> Vec<u8> {
        let mut b = ProgramBuilder::new();
        let i0 = b.input(INPUT_U64, 0);
        let r0 = b.load_input(i0);
        let ok = b.cmp64_imm(ballista_common::template::CMP_EQ, r0, 7);
        b.require(ok);
        b.build().expect("build")
    }

    fn make_stored_template(
        creator_key: [u8; 32],
        template_id: u16,
        flags: u8,
        finalized: bool,
        payload: &[u8],
    ) -> (Address, Vec<u8>, [u8; 32]) {
        let creator_addr = Address::new_from_array(creator_key);
        let (tpl_addr, bump) = get_template_address(&creator_addr, template_id).expect("pda");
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
        let mut acct_data = vec![0u8; TEMPLATE_ACCOUNT_HEADER_LEN + payload.len()];
        acct_data[..TEMPLATE_ACCOUNT_HEADER_LEN].copy_from_slice(header.as_bytes());
        if finalized {
            acct_data[TEMPLATE_ACCOUNT_HEADER_LEN..].copy_from_slice(payload);
        }
        (tpl_addr, acct_data, payload_hash)
    }

    #[test]
    fn lifecycle_write_chunk_finalize_cancel_and_close_semantics() {
        let creator_key = [0xAA; 32];
        let payload = sample_program();

        // 1. Uploading template: write chunks + finalize -> stamps v3 header + CapabilityManifest.
        let (tpl_addr, mut acct_data, _hash) =
            make_stored_template(creator_key, 1, 0, false, &payload);
        let mut creator = TestAccount::new(creator_key, [0; 32], true, true, 1_000, &[]);
        let mut template = TestAccount::new(
            tpl_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            true,
            5_000,
            &acct_data,
        );
        let split = payload.len() / 2;
        let mut accts = [creator.view(), template.view()];
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_write_template_chunk(0, &payload[..split])
            ),
            Ok(())
        );
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_write_template_chunk(split as u32, &payload[split..])
            ),
            Ok(())
        );
        // CloseTemplate on uploading template -> TemplateNotFinalized.
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &encode_close_template()),
            Err(BallistaError::TemplateNotFinalized.into())
        );
        // FinalizeTemplate requires [creator, template, system_program, fee_config, treasury?].
        let (fee_config_pda, _) = utils::pda::get_fee_config_address().expect("fee_config pda");
        let mut sys_program = TestAccount::new_full(
            ballista_common::template::SYSTEM_PROGRAM_ADDRESS,
            [0; 32],
            false,
            false,
            true,
            0,
            &[],
        );
        let mut fee_config = TestAccount::new(
            fee_config_pda.to_bytes(),
            ballista_common::template::SYSTEM_PROGRAM_ADDRESS,
            false,
            false,
            0,
            &[],
        );
        let mut bad_fee_config = TestAccount::new(
            [0xEE; 32],
            ballista_common::template::SYSTEM_PROGRAM_ADDRESS,
            false,
            false,
            0,
            &[],
        );
        let mut extra = TestAccount::new([0xDD; 32], [0; 32], false, false, 0, &[]);
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &encode_finalize_template()),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        {
            let mut bad_fin_accts = [
                creator.view(),
                template.view(),
                sys_program.view(),
                bad_fee_config.view(),
            ];
            assert_eq!(
                process_instruction(&crate::ID, &mut bad_fin_accts, &encode_finalize_template()),
                Err(BallistaError::InvalidFeeConfig.into())
            );
            let mut too_many_fin = [
                creator.view(),
                template.view(),
                sys_program.view(),
                fee_config.view(),
                extra.view(),
                extra.view(),
            ];
            assert_eq!(
                process_instruction(&crate::ID, &mut too_many_fin, &encode_finalize_template()),
                Err(BallistaError::InvalidAccountRange.into())
            );
        }
        // FinalizeTemplate with uninitialized fee_config -> succeeds and stamps manifest.
        {
            let mut fin_accts = [
                creator.view(),
                template.view(),
                sys_program.view(),
                fee_config.view(),
            ];
            assert_eq!(
                process_instruction(&crate::ID, &mut fin_accts, &encode_finalize_template()),
                Ok(())
            );
        }
        {
            let data = accts[1].try_borrow().unwrap();
            let parsed = TemplateAccount::parse(&data).unwrap();
            assert_eq!(parsed.header().state(), TEMPLATE_STATE_FINALIZED);
            let caps = parsed.header().manifest().cap_flags();
            assert_ne!(caps & CAP_ZERO_CPI, 0);
            assert_ne!(caps & CAP_NO_CLOCK, 0);
            assert_ne!(caps & CAP_ALL_PROGRAMS_PINNED, 0);
            assert_eq!(caps & CAP_IMMUTABLE, 0);
        }
        // CancelTemplate on finalized template -> TemplateNotUploading.
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &encode_cancel_template()),
            Err(BallistaError::TemplateNotUploading.into())
        );
        // CloseTemplate on finalized non-immutable template -> refunds lamports, zeroes data, closes.
        assert_eq!(
            process_instruction(&crate::ID, &mut accts, &encode_close_template()),
            Ok(())
        );
        assert_eq!(accts[0].lamports(), 6_000);
        assert_eq!(accts[1].lamports(), 0);
        assert_eq!(accts[1].data_len(), 0);

        // 2. Finalized IMMUTABLE template rejects CloseTemplate with TemplateImmutable (6005).
        let (imm_addr, imm_data, _) =
            make_stored_template(creator_key, 2, TEMPLATE_FLAG_IMMUTABLE, true, &payload);
        let mut creator2 = TestAccount::new(creator_key, [0; 32], true, true, 1_000, &[]);
        let mut imm_tpl = TestAccount::new(
            imm_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            true,
            5_000,
            &imm_data,
        );
        let mut imm_accts = [creator2.view(), imm_tpl.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut imm_accts, &encode_close_template()),
            Err(BallistaError::TemplateImmutable.into())
        );

        // 3. Non-writable template returns AccountNotWritable (6033), NOT MissingRequiredSignature.
        let mut ro_tpl = TestAccount::new(
            imm_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            5_000,
            &imm_data,
        );
        let mut ro_accts = [creator2.view(), ro_tpl.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut ro_accts, &encode_close_template()),
            Err(BallistaError::AccountNotWritable.into())
        );

        // 4. CancelTemplate on uploading template refunds creator & zeroes data.
        acct_data[2] = TEMPLATE_STATE_UPLOADING;
        let mut creator3 = TestAccount::new(creator_key, [0; 32], true, true, 100, &[]);
        let mut up_tpl = TestAccount::new(
            tpl_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            true,
            900,
            &acct_data,
        );
        let mut up_accts = [creator3.view(), up_tpl.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut up_accts, &encode_cancel_template()),
            Ok(())
        );
        assert_eq!(up_accts[0].lamports(), 1_000);
        assert_eq!(up_accts[1].lamports(), 0);
    }

    #[test]
    fn run_run_checked_and_run_inline_entrypoint_dispatch() {
        let creator_key = [0xBB; 32];
        let payload = sample_program();
        let (tpl_addr, tpl_data, hash) =
            make_stored_template(creator_key, 9, TEMPLATE_FLAG_IMMUTABLE, true, &payload);
        let mut tpl = TestAccount::new(
            tpl_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            5_000,
            &tpl_data,
        );
        let mut accts = [tpl.view()];

        // Run (6)
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_run(RunFlags::NONE, &7u64.to_le_bytes())
            ),
            Ok(())
        );

        // RunChecked (7) passes with matching hash + satisfied capability bits
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_run_checked(
                    RunFlags::NONE,
                    &hash,
                    CAP_ZERO_CPI | CAP_IMMUTABLE | CAP_NO_CLOCK,
                    &7u64.to_le_bytes()
                )
            ),
            Ok(())
        );

        // RunChecked fails with HashMismatch
        let mut bad_hash = hash;
        bad_hash[0] ^= 1;
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_run_checked(RunFlags::NONE, &bad_hash, CAP_ZERO_CPI, &7u64.to_le_bytes())
            ),
            Err(BallistaError::HashMismatch.into())
        );

        // RunChecked fails with CapabilityMismatch when an unsatisfied cap bit is requested
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut accts,
                &encode_run_checked(
                    RunFlags::NONE,
                    &hash,
                    ballista_common::template::CAP_HAS_BATCH,
                    &7u64.to_le_bytes()
                )
            ),
            Err(BallistaError::CapabilityMismatch.into())
        );

        // RunInline (8) executes with 0 accounts and no template PDA!
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut [],
                &encode_run_inline(RunFlags::NONE, &payload, &7u64.to_le_bytes())
            ),
            Ok(())
        );
    }

    #[test]
    fn create_and_finalize_template_enforce_fee_guards_verify_order_and_self_pay() {
        use ballista_common::{
            instruction::encode_create_template,
            template::{
                FeeConfigHeader, DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS,
                SYSTEM_PROGRAM_ADDRESS,
            },
        };

        let creator_key = [0xCC; 32];
        let payload = sample_program();
        let hash = sha256(&payload);
        let (tpl_addr, _) =
            get_template_address(&Address::new_from_array(creator_key), 77).expect("tpl pda");
        let (fc_addr, fc_bump) = utils::pda::get_fee_config_address().expect("fc pda");

        let mut creator = TestAccount::new(creator_key, SYSTEM_PROGRAM_ADDRESS, true, true, 10_000, &[]);
        let mut tpl_uninit =
            TestAccount::new(tpl_addr.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, true, 0, &[]);
        let mut sys =
            TestAccount::new_full(SYSTEM_PROGRAM_ADDRESS, [0; 32], false, false, true, 0, &[]);
        let mut fc_uninit =
            TestAccount::new(fc_addr.to_bytes(), SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut fc_wrong = TestAccount::new([0xEE; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);
        let mut extra = TestAccount::new([0xDD; 32], SYSTEM_PROGRAM_ADDRESS, false, false, 0, &[]);

        let create_ix = encode_create_template(77, 0, &hash, &payload);
        // CreateTemplate: < 4 -> NotEnoughAccountKeys, > 5 -> InvalidAccountRange.
        let mut too_few = [creator.view(), tpl_uninit.view(), sys.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_few, &create_ix),
            Err(ProgramError::NotEnoughAccountKeys)
        );
        let mut too_many = [
            creator.view(),
            tpl_uninit.view(),
            sys.view(),
            fc_uninit.view(),
            extra.view(),
            extra.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut too_many, &create_ix),
            Err(BallistaError::InvalidAccountRange.into())
        );
        // Wrong fee_config PDA -> InvalidFeeConfig.
        let mut bad_fc = [creator.view(), tpl_uninit.view(), sys.view(), fc_wrong.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut bad_fc, &create_ix),
            Err(BallistaError::InvalidFeeConfig.into())
        );

        // Active fee_config with treasury == creator (self-pay) vs other treasury.
        let other_tr = [0x99; 32];
        let live_hdr = FeeConfigHeader::new(
            fc_bump,
            [0x11; 32],
            other_tr,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let mut fc_live = TestAccount::new(
            fc_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            10_000,
            live_hdr.as_bytes(),
        );
        // CreateTemplate missing treasury when fee > 0 -> InvalidFeeTreasury.
        let mut missing_tr = [creator.view(), tpl_uninit.view(), sys.view(), fc_live.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut missing_tr, &create_ix),
            Err(BallistaError::InvalidFeeTreasury.into())
        );
        // CreateTemplate readonly treasury -> AccountNotWritable.
        let mut tr_ro = TestAccount::new(other_tr, SYSTEM_PROGRAM_ADDRESS, false, false, 1_000, &[]);
        let mut ro_tr = [
            creator.view(),
            tpl_uninit.view(),
            sys.view(),
            fc_live.view(),
            tr_ro.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut ro_tr, &create_ix),
            Err(BallistaError::AccountNotWritable.into())
        );

        // FinalizeTemplate: verification runs BEFORE fee preparation (incomplete upload returns
        // InvalidChunkOffset even with active fee_config and missing treasury!).
        let (up_addr, up_data, _) = make_stored_template(creator_key, 78, 0, false, &payload);
        let mut up_tpl = TestAccount::new(
            up_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            true,
            5_000,
            &up_data,
        );
        let mut fin_unwritten = [creator.view(), up_tpl.view(), sys.view(), fc_live.view()];
        assert_eq!(
            process_instruction(&crate::ID, &mut fin_unwritten, &encode_finalize_template()),
            Err(BallistaError::InvalidChunkOffset.into())
        );

        // Write full payload, then finalize with self-pay (treasury == creator) -> succeeds with 0 CPI!
        let mut write_accts = [creator.view(), up_tpl.view()];
        assert_eq!(
            process_instruction(
                &crate::ID,
                &mut write_accts,
                &encode_write_template_chunk(0, &payload)
            ),
            Ok(())
        );
        let self_hdr = FeeConfigHeader::new(
            fc_bump,
            [0x11; 32],
            creator_key,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let mut fc_self = TestAccount::new(
            fc_addr.to_bytes(),
            crate::ID.to_bytes(),
            false,
            false,
            10_000,
            self_hdr.as_bytes(),
        );
        let mut creator_tr =
            TestAccount::new(creator_key, SYSTEM_PROGRAM_ADDRESS, true, true, 10_000, &[]);
        let mut fin_self = [
            creator.view(),
            up_tpl.view(),
            sys.view(),
            fc_self.view(),
            creator_tr.view(),
        ];
        assert_eq!(
            process_instruction(&crate::ID, &mut fin_self, &encode_finalize_template()),
            Ok(())
        );
        let finalized_data = fin_self[1].try_borrow().unwrap();
        assert_eq!(
            TemplateAccount::parse(&finalized_data)
                .unwrap()
                .header()
                .state(),
            TEMPLATE_STATE_FINALIZED
        );
    }
}
