//! Phase 3 SOL-only protocol creation fee client APIs: deterministic `FeeConfig` & `ProgramData`
//! PDA derivation, zero-copy `FeeConfigAccount` decoding, client-side parameter validation, and
//! instruction builders for `InitFeeConfig` (`14`) and `UpdateFeeConfig` (`15`).
//!
//! Mirrors `clients/js/src/fee.ts`, `clients/js/src/instructions.ts`, and `clients/js/src/kit.ts`
//! one to one.

use core::fmt;

use ballista_common::{
    instruction::{
        encode_init_fee_config, encode_update_fee_config, FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
    },
    kernel::{validate_fee_config_params, FeeConfigError},
    template::{
        FeeConfigAccount, FeeConfigAccountError, DEFAULT_GRANT_FEE_LAMPORTS,
        DEFAULT_TEMPLATE_FEE_LAMPORTS, FEE_CONFIG_SEED, MAX_GRANT_FEE_LAMPORTS,
        MAX_TEMPLATE_FEE_LAMPORTS,
    },
};
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey,
    pubkey::Pubkey,
};

use crate::{ID, SYSTEM_PROGRAM_ID};

/// `BPFLoaderUpgradeab1e11111111111111111111111` (BPF Loader Upgradeable v3).
pub const BPF_LOADER_UPGRADEABLE_PROGRAM_ID: Pubkey =
    pubkey!("BPFLoaderUpgradeab1e11111111111111111111111");

// ------------------------------------------------------------------------------- PDA Derivation

/// Derives the singleton `FeeConfig` PDA (`["fee_config"]`) under `program_id`.
pub fn find_fee_config_address(program_id: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[FEE_CONFIG_SEED], program_id)
}

/// Derives the singleton `FeeConfig` PDA under the default Ballista deployment ([`crate::ID`]).
pub fn find_fee_config_pda() -> (Pubkey, u8) {
    find_fee_config_address(&ID)
}

/// Derives the BPF Loader Upgradeable v3 `ProgramData` PDA (`[program_id]`) under
/// [`BPF_LOADER_UPGRADEABLE_PROGRAM_ID`].
pub fn find_program_data_address(program_id: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[program_id.as_ref()], &BPF_LOADER_UPGRADEABLE_PROGRAM_ID)
}

/// Derives the `ProgramData` PDA for the default Ballista deployment ([`crate::ID`]).
pub fn find_program_data_pda() -> (Pubkey, u8) {
    find_program_data_address(&ID)
}

// ------------------------------------------------------------------------------- Account Decoder

/// Decodes and validates an 88-byte on-chain `FeeConfig` PDA account, enforcing all 7 strict
/// invariants in [`ballista_common::template::FeeConfigAccount`].
pub fn decode_fee_config_account(
    data: &[u8],
) -> Result<FeeConfigAccount<'_>, FeeConfigAccountError> {
    FeeConfigAccount::parse(data)
}

// ------------------------------------------------------------------------------- Errors

/// Errors returned when validating `InitFeeConfig` or `UpdateFeeConfig` parameters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeeError {
    message: String,
}

impl FeeError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for FeeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for FeeError {}

fn validate_params_for_program(
    flags: u8,
    authority: &Pubkey,
    treasury: &Pubkey,
    template_fee_lamports: u64,
    grant_fee_lamports: u64,
    program_id: &Pubkey,
) -> Result<Pubkey, FeeError> {
    let (fee_config, _) = find_fee_config_address(program_id);
    match validate_fee_config_params(
        flags,
        &authority.to_bytes(),
        &treasury.to_bytes(),
        &fee_config.to_bytes(),
        &program_id.to_bytes(),
        template_fee_lamports,
        grant_fee_lamports,
    ) {
        Ok(()) => Ok(fee_config),
        Err(FeeConfigError::InvalidFlags) => Err(FeeError::new(format!(
            "Invalid fee config flags: 0x{flags:02x}"
        ))),
        Err(FeeConfigError::InvalidFreezeConfig) => Err(FeeError::new(
            "authority must be all zeroes if and only if FEE_UPDATE_FLAG_FREEZE_AUTHORITY is set",
        )),
        Err(FeeConfigError::InvalidFeeAuthority) => Err(FeeError::new(
            "authority cannot equal the FeeConfig PDA or Ballista program ID",
        )),
        Err(FeeConfigError::FeeExceedsCap) => Err(FeeError::new(format!(
            "Fees ({template_fee_lamports} template, {grant_fee_lamports} grant) exceed protocol caps ({MAX_TEMPLATE_FEE_LAMPORTS} template, {MAX_GRANT_FEE_LAMPORTS} grant)"
        ))),
        Err(FeeConfigError::InvalidFeeTreasury) => Err(FeeError::new(
            "treasury cannot be all zeroes, the FeeConfig PDA, or the Ballista program ID",
        )),
        Err(other) => Err(FeeError::new(format!(
            "Invalid fee config parameters: {other:?}"
        ))),
    }
}

// ------------------------------------------------------------------------------- InitFeeConfig (14)

/// Parameters for `InitFeeConfig` (`IX_INIT_FEE_CONFIG = 14`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InitFeeConfigParams {
    /// Current BPF Loader Upgradeable v3 program upgrade authority (`signer`).
    pub upgrade_authority: Pubkey,
    /// Optional separate rent payer (`signer, writable`). Defaults to `upgrade_authority`.
    pub payer: Option<Pubkey>,
    /// Whether the `upgrade_authority` account meta at index 0 is writable when
    /// `payer != upgrade_authority`. Defaults to `false` (important when `upgrade_authority` is a
    /// Squads Vault PDA); automatically `true` when `payer == upgrade_authority`.
    pub upgrade_authority_writable: bool,
    /// Initialization flags (`0` or `FEE_UPDATE_FLAG_FREEZE_AUTHORITY`).
    pub flags: u8,
    /// Initial `FeeConfig.authority` (EOA or Squads Vault PDA), or `Pubkey::default()` iff
    /// `FEE_UPDATE_FLAG_FREEZE_AUTHORITY` is set (genesis freeze).
    pub authority: Pubkey,
    /// SOL fee recipient (`!= [0; 32]`, `!= fee_config`, `!= program_id`).
    pub treasury: Pubkey,
    /// Flat template creation fee in lamports (`0..=MAX_TEMPLATE_FEE_LAMPORTS`).
    pub template_fee_lamports: u64,
    /// Flat grant creation fee in lamports (`0..=MAX_GRANT_FEE_LAMPORTS`).
    pub grant_fee_lamports: u64,
}

impl InitFeeConfigParams {
    /// Creates parameters initialized to [`DEFAULT_TEMPLATE_FEE_LAMPORTS`] (`10_000_000`) and
    /// [`DEFAULT_GRANT_FEE_LAMPORTS`] (`2_000_000`).
    pub fn new(upgrade_authority: Pubkey, authority: Pubkey, treasury: Pubkey) -> Self {
        Self {
            upgrade_authority,
            payer: None,
            upgrade_authority_writable: false,
            flags: 0,
            authority,
            treasury,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        }
    }

    /// Creates genesis-frozen parameters (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY` with
    /// `authority = Pubkey::default()`), initialized to the default fee schedule.
    pub fn frozen(upgrade_authority: Pubkey, treasury: Pubkey) -> Self {
        Self {
            upgrade_authority,
            payer: None,
            upgrade_authority_writable: false,
            flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            authority: Pubkey::default(),
            treasury,
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        }
    }

    pub fn payer(mut self, payer: Pubkey) -> Self {
        self.payer = Some(payer);
        self
    }

    pub fn upgrade_authority_writable(mut self, writable: bool) -> Self {
        self.upgrade_authority_writable = writable;
        self
    }

    pub fn flags(mut self, flags: u8) -> Self {
        self.flags = flags;
        self
    }

    /// Sets `FEE_UPDATE_FLAG_FREEZE_AUTHORITY` and clears `authority` to all zeroes (genesis
    /// freeze).
    pub fn freeze_authority(mut self) -> Self {
        self.flags |= FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
        self.authority = Pubkey::default();
        self
    }

    pub fn authority(mut self, authority: Pubkey) -> Self {
        self.authority = authority;
        self
    }

    pub fn treasury(mut self, treasury: Pubkey) -> Self {
        self.treasury = treasury;
        self
    }

    pub fn template_fee_lamports(mut self, lamports: u64) -> Self {
        self.template_fee_lamports = lamports;
        self
    }

    pub fn grant_fee_lamports(mut self, lamports: u64) -> Self {
        self.grant_fee_lamports = lamports;
        self
    }

    pub fn fees(mut self, template_fee_lamports: u64, grant_fee_lamports: u64) -> Self {
        self.template_fee_lamports = template_fee_lamports;
        self.grant_fee_lamports = grant_fee_lamports;
        self
    }

    /// Validates all parameters against the default Ballista deployment ([`crate::ID`]).
    pub fn validate(&self) -> Result<(), FeeError> {
        self.validate_for_program(&ID)
    }

    /// Validates all parameters against a specific Ballista deployment `program_id`.
    pub fn validate_for_program(&self, program_id: &Pubkey) -> Result<(), FeeError> {
        let (fee_config, _) = find_fee_config_address(program_id);
        let payer = self.payer.unwrap_or(self.upgrade_authority);
        if payer == fee_config {
            return Err(FeeError::new("payer cannot equal the FeeConfig PDA"));
        }
        validate_params_for_program(
            self.flags,
            &self.authority,
            &self.treasury,
            self.template_fee_lamports,
            self.grant_fee_lamports,
            program_id,
        )?;
        Ok(())
    }
}

/// Builds an `InitFeeConfig` (`IX_INIT_FEE_CONFIG = 14`) instruction under [`crate::ID`].
pub fn init_fee_config(params: &InitFeeConfigParams) -> Result<Instruction, FeeError> {
    init_fee_config_for_program(params, &ID)
}

/// Alias for [`init_fee_config`].
pub fn init_fee_config_instruction(params: &InitFeeConfigParams) -> Result<Instruction, FeeError> {
    init_fee_config(params)
}

/// Builds an `InitFeeConfig` (`IX_INIT_FEE_CONFIG = 14`) instruction under `program_id`.
pub fn init_fee_config_for_program(
    params: &InitFeeConfigParams,
    program_id: &Pubkey,
) -> Result<Instruction, FeeError> {
    params.validate_for_program(program_id)?;
    let payer = params.payer.unwrap_or(params.upgrade_authority);
    let (program_data, _) = find_program_data_address(program_id);
    let (fee_config, _) = find_fee_config_address(program_id);
    let data = encode_init_fee_config(
        params.flags,
        &params.authority.to_bytes(),
        &params.treasury.to_bytes(),
        params.template_fee_lamports,
        params.grant_fee_lamports,
    );
    Ok(Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta {
                pubkey: params.upgrade_authority,
                is_signer: true,
                is_writable: params.upgrade_authority_writable || payer == params.upgrade_authority,
            },
            AccountMeta::new(payer, true),
            AccountMeta::new_readonly(program_data, false),
            AccountMeta::new(fee_config, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ],
        data,
    })
}

/// Alias for [`init_fee_config_for_program`].
pub fn init_fee_config_instruction_for_program(
    params: &InitFeeConfigParams,
    program_id: &Pubkey,
) -> Result<Instruction, FeeError> {
    init_fee_config_for_program(params, program_id)
}

// ------------------------------------------------------------------------------- UpdateFeeConfig (15)

/// Parameters for `UpdateFeeConfig` (`IX_UPDATE_FEE_CONFIG = 15`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateFeeConfigParams {
    /// Current `FeeConfig.authority` (`signer`).
    pub authority: Pubkey,
    /// Whether the `authority` meta at index 0 is writable (defaults to `false`).
    pub authority_writable: bool,
    /// Update flags (`0` or `FEE_UPDATE_FLAG_FREEZE_AUTHORITY`).
    pub flags: u8,
    /// New `FeeConfig.authority`, or `Pubkey::default()` iff `FEE_UPDATE_FLAG_FREEZE_AUTHORITY` is
    /// set (permanently freezing future updates).
    pub new_authority: Pubkey,
    /// New SOL fee recipient (`!= [0; 32]`, `!= fee_config`, `!= program_id`).
    pub new_treasury: Pubkey,
    /// New flat template creation fee in lamports (`0..=MAX_TEMPLATE_FEE_LAMPORTS`).
    pub template_fee_lamports: u64,
    /// New flat grant creation fee in lamports (`0..=MAX_GRANT_FEE_LAMPORTS`).
    pub grant_fee_lamports: u64,
}

impl UpdateFeeConfigParams {
    /// Creates update parameters keeping `new_authority = authority`.
    pub fn new(
        authority: Pubkey,
        new_treasury: Pubkey,
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    ) -> Self {
        Self {
            authority,
            authority_writable: false,
            flags: 0,
            new_authority: authority,
            new_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        }
    }

    /// Creates a freeze update (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY` + `new_authority = [0; 32]`)
    /// that atomically commits the final treasury/fees and permanently freezes `FeeConfig`.
    pub fn freeze(
        authority: Pubkey,
        new_treasury: Pubkey,
        template_fee_lamports: u64,
        grant_fee_lamports: u64,
    ) -> Self {
        Self {
            authority,
            authority_writable: false,
            flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            new_authority: Pubkey::default(),
            new_treasury,
            template_fee_lamports,
            grant_fee_lamports,
        }
    }

    pub fn authority_writable(mut self, writable: bool) -> Self {
        self.authority_writable = writable;
        self
    }

    pub fn flags(mut self, flags: u8) -> Self {
        self.flags = flags;
        self
    }

    pub fn new_authority(mut self, new_authority: Pubkey) -> Self {
        self.new_authority = new_authority;
        self
    }

    /// Sets `FEE_UPDATE_FLAG_FREEZE_AUTHORITY` and clears `new_authority` to all zeroes.
    pub fn freeze_authority(mut self) -> Self {
        self.flags |= FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
        self.new_authority = Pubkey::default();
        self
    }

    pub fn new_treasury(mut self, new_treasury: Pubkey) -> Self {
        self.new_treasury = new_treasury;
        self
    }

    pub fn template_fee_lamports(mut self, lamports: u64) -> Self {
        self.template_fee_lamports = lamports;
        self
    }

    pub fn grant_fee_lamports(mut self, lamports: u64) -> Self {
        self.grant_fee_lamports = lamports;
        self
    }

    pub fn fees(mut self, template_fee_lamports: u64, grant_fee_lamports: u64) -> Self {
        self.template_fee_lamports = template_fee_lamports;
        self.grant_fee_lamports = grant_fee_lamports;
        self
    }

    /// Validates all parameters against the default Ballista deployment ([`crate::ID`]).
    pub fn validate(&self) -> Result<(), FeeError> {
        self.validate_for_program(&ID)
    }

    /// Validates all parameters against a specific Ballista deployment `program_id`.
    pub fn validate_for_program(&self, program_id: &Pubkey) -> Result<(), FeeError> {
        validate_params_for_program(
            self.flags,
            &self.new_authority,
            &self.new_treasury,
            self.template_fee_lamports,
            self.grant_fee_lamports,
            program_id,
        )?;
        Ok(())
    }
}

/// Builds an `UpdateFeeConfig` (`IX_UPDATE_FEE_CONFIG = 15`) instruction under [`crate::ID`].
pub fn update_fee_config(params: &UpdateFeeConfigParams) -> Result<Instruction, FeeError> {
    update_fee_config_for_program(params, &ID)
}

/// Alias for [`update_fee_config`].
pub fn update_fee_config_instruction(
    params: &UpdateFeeConfigParams,
) -> Result<Instruction, FeeError> {
    update_fee_config(params)
}

/// Builds an `UpdateFeeConfig` (`IX_UPDATE_FEE_CONFIG = 15`) instruction under `program_id`.
pub fn update_fee_config_for_program(
    params: &UpdateFeeConfigParams,
    program_id: &Pubkey,
) -> Result<Instruction, FeeError> {
    params.validate_for_program(program_id)?;
    let (fee_config, _) = find_fee_config_address(program_id);
    let data = encode_update_fee_config(
        params.flags,
        &params.new_authority.to_bytes(),
        &params.new_treasury.to_bytes(),
        params.template_fee_lamports,
        params.grant_fee_lamports,
    );
    Ok(Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta {
                pubkey: params.authority,
                is_signer: true,
                is_writable: params.authority_writable,
            },
            AccountMeta::new(fee_config, false),
        ],
        data,
    })
}

/// Alias for [`update_fee_config_for_program`].
pub fn update_fee_config_instruction_for_program(
    params: &UpdateFeeConfigParams,
    program_id: &Pubkey,
) -> Result<Instruction, FeeError> {
    update_fee_config_for_program(params, program_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballista_common::{
        instruction::{BallistaInstruction, FEE_CONFIG_IX_HEADER_LEN, IX_INIT_FEE_CONFIG, IX_UPDATE_FEE_CONFIG},
        template::{
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
            FEE_CONFIG_ACCOUNT_LEN, FEE_CONFIG_ACCOUNT_VERSION, FeeConfigHeader,
        },
    };

    #[test]
    fn bpf_loader_upgradeable_program_id_matches_common_bytes() {
        assert_eq!(
            BPF_LOADER_UPGRADEABLE_PROGRAM_ID.to_bytes(),
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
        );
    }

    #[test]
    fn pda_helpers_derive_canonical_addresses() {
        let other = Pubkey::new_unique();

        let (fc_a, bump_a) = find_fee_config_pda();
        let (fc_b, bump_b) = find_fee_config_address(&ID);
        assert_eq!((fc_a, bump_a), (fc_b, bump_b));
        assert_eq!(
            (fc_a, bump_a),
            Pubkey::find_program_address(&[FEE_CONFIG_SEED], &ID)
        );
        assert_ne!(fc_a, find_fee_config_address(&other).0);

        let (pd_a, pbump_a) = find_program_data_pda();
        let (pd_b, pbump_b) = find_program_data_address(&ID);
        assert_eq!((pd_a, pbump_a), (pd_b, pbump_b));
        assert_eq!(
            (pd_a, pbump_a),
            Pubkey::find_program_address(&[ID.as_ref()], &BPF_LOADER_UPGRADEABLE_PROGRAM_ID)
        );
        assert_ne!(pd_a, find_program_data_address(&other).0);
    }

    #[test]
    fn decode_fee_config_account_validates_all_invariants() {
        let (_, bump) = find_fee_config_pda();
        let authority = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let header = FeeConfigHeader::new(
            bump,
            authority.to_bytes(),
            treasury.to_bytes(),
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let raw = header.as_bytes().to_vec();
        assert_eq!(raw.len(), FEE_CONFIG_ACCOUNT_LEN);

        let decoded = decode_fee_config_account(&raw).unwrap();
        assert_eq!(decoded.header().discriminator(), FEE_CONFIG_ACCOUNT_DISCRIMINATOR);
        assert_eq!(decoded.header().version(), FEE_CONFIG_ACCOUNT_VERSION);
        assert_eq!(decoded.header().bump(), bump);
        assert_eq!(decoded.header().flags(), 0);
        assert_eq!(decoded.header().authority(), &authority.to_bytes());
        assert!(!decoded.header().is_frozen());
        assert_eq!(decoded.header().treasury(), &treasury.to_bytes());
        assert_eq!(decoded.header().template_fee_lamports(), DEFAULT_TEMPLATE_FEE_LAMPORTS);
        assert_eq!(decoded.header().grant_fee_lamports(), DEFAULT_GRANT_FEE_LAMPORTS);

        // Frozen header decodes cleanly.
        let frozen_hdr = FeeConfigHeader::new(
            bump,
            [0u8; 32],
            treasury.to_bytes(),
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let frozen = decode_fee_config_account(frozen_hdr.as_bytes()).unwrap();
        assert!(frozen.header().is_frozen());

        // Invariant violations
        assert_eq!(
            decode_fee_config_account(&raw[..87]).unwrap_err(),
            FeeConfigAccountError::AccountTooShort(87)
        );
        let mut long = raw.clone();
        long.push(0);
        assert_eq!(
            decode_fee_config_account(&long).unwrap_err(),
            FeeConfigAccountError::AccountLengthMismatch {
                expected: 88,
                actual: 89
            }
        );
        let mut bad_disc = raw.clone();
        bad_disc[0] = 2;
        assert_eq!(
            decode_fee_config_account(&bad_disc).unwrap_err(),
            FeeConfigAccountError::InvalidDiscriminator(2)
        );
        let mut bad_ver = raw.clone();
        bad_ver[1] = 2;
        assert_eq!(
            decode_fee_config_account(&bad_ver).unwrap_err(),
            FeeConfigAccountError::UnsupportedVersion(2)
        );
        let mut bad_flags = raw.clone();
        bad_flags[3] = 1;
        assert_eq!(
            decode_fee_config_account(&bad_flags).unwrap_err(),
            FeeConfigAccountError::InvalidFlags(1)
        );
        let mut bad_reserved = raw.clone();
        bad_reserved[4] = 1;
        assert_eq!(
            decode_fee_config_account(&bad_reserved).unwrap_err(),
            FeeConfigAccountError::InvalidReservedBytes
        );
        let mut zero_treasury = raw.clone();
        zero_treasury[40..72].fill(0);
        assert_eq!(
            decode_fee_config_account(&zero_treasury).unwrap_err(),
            FeeConfigAccountError::InvalidTreasury
        );
        let mut over_cap = raw.clone();
        over_cap[72..80].copy_from_slice(&(MAX_TEMPLATE_FEE_LAMPORTS + 1).to_le_bytes());
        assert_eq!(
            decode_fee_config_account(&over_cap).unwrap_err(),
            FeeConfigAccountError::FeeExceedsCap
        );
    }

    #[test]
    fn init_and_update_fee_config_round_trip_and_account_metas() {
        let upgrade_auth = Pubkey::new_unique();
        let payer = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let next_authority = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let next_treasury = Pubkey::new_unique();
        let alt_program = Pubkey::new_unique();
        let (fee_config, _) = find_fee_config_pda();
        let (program_data, _) = find_program_data_pda();

        // Single-wallet InitFeeConfig: upgrade_authority == payer -> both writable signers.
        let single_params = InitFeeConfigParams::new(upgrade_auth, authority, treasury);
        let single_ix = init_fee_config(&single_params).unwrap();
        assert_eq!(single_ix, init_fee_config_instruction(&single_params).unwrap());
        assert_eq!(single_ix.program_id, ID);
        assert_eq!(single_ix.data.len(), 1 + FEE_CONFIG_IX_HEADER_LEN);
        assert_eq!(single_ix.data[0], IX_INIT_FEE_CONFIG);
        assert_eq!(
            single_ix.accounts,
            vec![
                AccountMeta::new(upgrade_auth, true),
                AccountMeta::new(upgrade_auth, true),
                AccountMeta::new_readonly(program_data, false),
                AccountMeta::new(fee_config, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            ]
        );
        assert_eq!(
            BallistaInstruction::parse(&single_ix.data).unwrap(),
            BallistaInstruction::InitFeeConfig {
                flags: 0,
                authority: &authority.to_bytes(),
                treasury: &treasury.to_bytes(),
                template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
                grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
            }
        );

        // Squads-style InitFeeConfig with separate payer -> upgrade_authority is readonly signer.
        let split_params = InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .payer(payer)
            .fees(MAX_TEMPLATE_FEE_LAMPORTS, MAX_GRANT_FEE_LAMPORTS);
        let split_ix = init_fee_config(&split_params).unwrap();
        assert_eq!(
            split_ix.accounts,
            vec![
                AccountMeta::new_readonly(upgrade_auth, true),
                AccountMeta::new(payer, true),
                AccountMeta::new_readonly(program_data, false),
                AccountMeta::new(fee_config, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            ]
        );

        // Genesis freeze InitFeeConfig under an alternate program ID.
        let alt_init = init_fee_config_for_program(
            &InitFeeConfigParams::frozen(upgrade_auth, treasury).fees(0, 0),
            &alt_program,
        )
        .unwrap();
        assert_eq!(
            alt_init,
            init_fee_config_instruction_for_program(
                &InitFeeConfigParams::frozen(upgrade_auth, treasury).fees(0, 0),
                &alt_program
            )
            .unwrap()
        );
        assert_eq!(alt_init.program_id, alt_program);
        assert_eq!(alt_init.accounts[2].pubkey, find_program_data_address(&alt_program).0);
        assert_eq!(alt_init.accounts[3].pubkey, find_fee_config_address(&alt_program).0);
        assert_eq!(
            BallistaInstruction::parse(&alt_init.data).unwrap(),
            BallistaInstruction::InitFeeConfig {
                flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                authority: &[0u8; 32],
                treasury: &treasury.to_bytes(),
                template_fee_lamports: 0,
                grant_fee_lamports: 0,
            }
        );

        // UpdateFeeConfig: rotate authority + treasury + fees.
        let update_params = UpdateFeeConfigParams::new(authority, next_treasury, 5_000_000, 1_000_000)
            .new_authority(next_authority);
        let update_ix = update_fee_config(&update_params).unwrap();
        assert_eq!(update_ix, update_fee_config_instruction(&update_params).unwrap());
        assert_eq!(update_ix.program_id, ID);
        assert_eq!(update_ix.data.len(), 1 + FEE_CONFIG_IX_HEADER_LEN);
        assert_eq!(update_ix.data[0], IX_UPDATE_FEE_CONFIG);
        assert_eq!(
            update_ix.accounts,
            vec![
                AccountMeta::new_readonly(authority, true),
                AccountMeta::new(fee_config, false),
            ]
        );
        assert_eq!(
            BallistaInstruction::parse(&update_ix.data).unwrap(),
            BallistaInstruction::UpdateFeeConfig {
                flags: 0,
                new_authority: &next_authority.to_bytes(),
                new_treasury: &next_treasury.to_bytes(),
                template_fee_lamports: 5_000_000,
                grant_fee_lamports: 1_000_000,
            }
        );

        // Freeze UpdateFeeConfig under alt_program.
        let freeze_params = UpdateFeeConfigParams::freeze(authority, next_treasury, 0, 0);
        let alt_update = update_fee_config_for_program(&freeze_params, &alt_program).unwrap();
        assert_eq!(
            alt_update,
            update_fee_config_instruction_for_program(&freeze_params, &alt_program).unwrap()
        );
        assert_eq!(alt_update.program_id, alt_program);
        assert_eq!(alt_update.accounts[1].pubkey, find_fee_config_address(&alt_program).0);
        assert_eq!(
            BallistaInstruction::parse(&alt_update.data).unwrap(),
            BallistaInstruction::UpdateFeeConfig {
                flags: FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
                new_authority: &[0u8; 32],
                new_treasury: &next_treasury.to_bytes(),
                template_fee_lamports: 0,
                grant_fee_lamports: 0,
            }
        );
    }

    #[test]
    fn client_side_validate_enforces_caps_freeze_treasury_and_refinement_b() {
        let upgrade_auth = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let (fee_config, _) = find_fee_config_pda();
        let alt_program = Pubkey::new_unique();
        let (alt_fee_config, _) = find_fee_config_address(&alt_program);

        // Unknown flags
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .flags(0x02)
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, 0)
            .flags(0x02)
            .validate()
            .is_err());

        // Freeze-flag biconditional (both directions)
        assert!(InitFeeConfigParams::new(upgrade_auth, Pubkey::default(), treasury)
            .validate()
            .is_err());
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .flags(FEE_UPDATE_FLAG_FREEZE_AUTHORITY)
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, 0)
            .new_authority(Pubkey::default())
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, 0)
            .flags(FEE_UPDATE_FLAG_FREEZE_AUTHORITY)
            .validate()
            .is_err());

        // Refinement B: reject authority == fee_config || authority == program_id
        assert!(InitFeeConfigParams::new(upgrade_auth, fee_config, treasury)
            .validate()
            .is_err());
        assert!(InitFeeConfigParams::new(upgrade_auth, ID, treasury)
            .validate()
            .is_err());
        assert!(InitFeeConfigParams::new(upgrade_auth, alt_fee_config, treasury)
            .validate_for_program(&alt_program)
            .is_err());
        assert!(InitFeeConfigParams::new(upgrade_auth, alt_program, treasury)
            .validate_for_program(&alt_program)
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, 0)
            .new_authority(fee_config)
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, 0)
            .new_authority(ID)
            .validate()
            .is_err());
        assert!(update_fee_config_for_program(
            &UpdateFeeConfigParams::new(authority, treasury, 0, 0).new_authority(alt_fee_config),
            &alt_program
        )
        .is_err());
        assert!(update_fee_config_for_program(
            &UpdateFeeConfigParams::new(authority, treasury, 0, 0).new_authority(alt_program),
            &alt_program
        )
        .is_err());

        // Hard protocol fee caps
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .template_fee_lamports(MAX_TEMPLATE_FEE_LAMPORTS)
            .grant_fee_lamports(MAX_GRANT_FEE_LAMPORTS)
            .validate()
            .is_ok());
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .template_fee_lamports(MAX_TEMPLATE_FEE_LAMPORTS + 1)
            .validate()
            .is_err());
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .grant_fee_lamports(MAX_GRANT_FEE_LAMPORTS + 1)
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, MAX_TEMPLATE_FEE_LAMPORTS + 1, 0)
            .validate()
            .is_err());
        assert!(UpdateFeeConfigParams::new(authority, treasury, 0, MAX_GRANT_FEE_LAMPORTS + 1)
            .validate()
            .is_err());

        // Invalid treasury: zero, fee_config, program_id
        for bad_treasury in [Pubkey::default(), fee_config, ID] {
            assert!(InitFeeConfigParams::new(upgrade_auth, authority, bad_treasury)
                .validate()
                .is_err());
            assert!(UpdateFeeConfigParams::new(authority, bad_treasury, 0, 0)
                .validate()
                .is_err());
        }
        assert!(init_fee_config_for_program(
            &InitFeeConfigParams::new(upgrade_auth, authority, alt_fee_config),
            &alt_program
        )
        .is_err());
        assert!(init_fee_config_for_program(
            &InitFeeConfigParams::new(upgrade_auth, authority, alt_program),
            &alt_program
        )
        .is_err());

        // InitFeeConfig payer == fee_config rejected
        assert!(InitFeeConfigParams::new(upgrade_auth, authority, treasury)
            .payer(fee_config)
            .validate()
            .is_err());
    }
}
