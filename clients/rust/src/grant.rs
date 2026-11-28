//! Phase 2 PolicyVault & Grant client APIs: deterministic PDA derivation, `GrantAccount`
//! decoding, typed `bound_params` encoding & SHA-256 hashing, Strict Vault Gate capability
//! helpers, native Dutch-auction bounty math, and raw instruction builders for instructions
//! `9..=13` (`CreateGrant`, `RevokeGrant`, `CloseGrant`, `RunAsGrant`, `VaultOwnerInvoke`).
//!
//! Mirrors `clients/js/src/grant.ts`, `clients/js/src/instructions.ts`, and `clients/js/src/kit.ts`
//! one to one.

use core::fmt;

use ballista_common::{
    instruction::{
        encode_close_grant, encode_create_grant, encode_revoke_grant, encode_run_as_grant,
        encode_vault_owner_invoke,
    },
    kernel::{
        check_strict_vault_gate as kernel_check_strict_vault_gate,
        compute_dutch_bounty as kernel_compute_dutch_bounty,
        is_vault_eligible as kernel_is_vault_eligible,
    },
    template::{
        GrantAccount, GrantAccountError, CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_PINNED,
        CAP_IMMUTABLE, CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY, CAP_NO_UNSCANNED_GROUPS,
        CAP_VAULT_ELIGIBLE_REQUIREMENTS, EMPTY_BOUND_PARAMS_HASH, GRANT_CREATE_FLAGS_MASK,
        GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_SEED,
        MAX_BOUND_PARAMS_BYTES, MAX_CPI_DATA_LEN, MAX_GRANT_STATE_LEN, MAX_RUNTIME_ACCOUNTS,
        VAULT_SEED,
    },
};
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
};

use crate::{combine_run_data, ID, SYSTEM_PROGRAM_ID};

// ------------------------------------------------------------------------------- Strict Vault Gate

/// Returns `true` iff `cap_flags` has BOTH `CAP_VAULT_ELIGIBLE` AND all 6 mandatory requirements
/// (`CAP_IMMUTABLE | CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY |
/// CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS`).
pub const fn is_vault_eligible(cap_flags: u32) -> bool {
    kernel_is_vault_eligible(cap_flags)
}

/// Bitmask of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` bits missing from `cap_flags` (`0` if all 6
/// mandatory safety/immutability bits are present).
pub const fn missing_vault_eligibility_caps(cap_flags: u32) -> u16 {
    (CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags) as u16
}

/// Enforces the Strict Vault Gate (`kernel::check_strict_vault_gate`): returns `Ok(())` when no
/// Phase 2 vault/grant/Dutch-bounty feature bits are set OR all 6 `CAP_VAULT_ELIGIBLE_REQUIREMENTS`
/// bits are present; otherwise returns `Err(missing_mask)`.
pub const fn check_strict_vault_gate(cap_flags: u32) -> Result<(), u16> {
    kernel_check_strict_vault_gate(cap_flags)
}

const VAULT_ELIGIBILITY_CAP_LABELS: [(u16, &str); 6] = [
    (CAP_ALL_PROGRAMS_PINNED as u16, "CAP_ALL_PROGRAMS_PINNED"),
    (CAP_ALL_READS_PINNED as u16, "CAP_ALL_READS_PINNED"),
    (CAP_NO_SELF_REENTRY as u16, "CAP_NO_SELF_REENTRY"),
    (CAP_NO_CLOCK_BRANCH as u16, "CAP_NO_CLOCK_BRANCH"),
    (CAP_NO_UNSCANNED_GROUPS as u16, "CAP_NO_UNSCANNED_GROUPS"),
    (CAP_IMMUTABLE as u16, "CAP_IMMUTABLE"),
];

/// Decodes the 16-bit `missing_mask` context of `VaultPolicyNotEligible` (`6138`) into
/// human-readable capability names in canonical bit order (matching TypeScript
/// `decodeMissingVaultCapabilities`).
pub fn decode_missing_vault_capabilities(missing_mask: u16) -> Vec<String> {
    let mut names = Vec::new();
    let mut known_bits = 0u16;
    for (bit, label) in VAULT_ELIGIBILITY_CAP_LABELS {
        known_bits |= bit;
        if (missing_mask & bit) != 0 {
            names.push(label.to_string());
        }
    }
    let unknown = missing_mask & !known_bits;
    if unknown != 0 {
        names.push(format!("0x{unknown:x}"));
    }
    names
}

/// Pure native 64-bit reference implementation of `OP_DUTCH_BOUNTY`
/// (`ballista_common::kernel::compute_dutch_bounty`).
///
/// Returns `None` iff `min_bounty > max_bounty`.
pub const fn compute_dutch_bounty(
    min_bounty: u64,
    max_bounty: u64,
    ready_slot: u64,
    duration_slots: u64,
    current_slot: u64,
) -> Option<u64> {
    kernel_compute_dutch_bounty(
        min_bounty,
        max_bounty,
        ready_slot,
        duration_slots,
        current_slot,
    )
}

// ------------------------------------------------------------------------------- PDA Derivation

/// Derives a `PolicyVault` PDA (`["vault", owner, policy_template, salt_le]`) under `program_id`.
///
/// `PolicyVault` PDAs are always System-owned with 0 bytes of data (0 rent lockup).
pub fn find_policy_vault_address(
    owner: &Pubkey,
    policy_template: &Pubkey,
    salt: u16,
    program_id: &Pubkey,
) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            VAULT_SEED,
            owner.as_ref(),
            policy_template.as_ref(),
            &salt.to_le_bytes(),
        ],
        program_id,
    )
}

/// Derives a `PolicyVault` PDA under the default Ballista deployment ([`crate::ID`]).
pub fn find_policy_vault_pda(
    owner: &Pubkey,
    policy_template: &Pubkey,
    salt: u16,
) -> (Pubkey, u8) {
    find_policy_vault_address(owner, policy_template, salt, &ID)
}

/// Derives a `GrantAccount` PDA (`["grant", vault_pda, grant_id_le]`) under `program_id`.
pub fn find_grant_address(vault_pda: &Pubkey, grant_id: u16, program_id: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[GRANT_SEED, vault_pda.as_ref(), &grant_id.to_le_bytes()],
        program_id,
    )
}

/// Derives a `GrantAccount` PDA under the default Ballista deployment ([`crate::ID`]).
pub fn find_grant_pda(vault_pda: &Pubkey, grant_id: u16) -> (Pubkey, u8) {
    find_grant_address(vault_pda, grant_id, &ID)
}

// ------------------------------------------------------------------------------- GrantAccount

/// Decodes and validates a 200..=328-byte on-chain `GrantAccount` (`GrantAccountHeader` v1 +
/// inline `state`), enforcing all 7 strict invariants in `ballista_common::template::GrantAccount`.
pub fn decode_grant_account(data: &[u8]) -> Result<GrantAccount<'_>, GrantAccountError> {
    GrantAccount::parse(data)
}

// ------------------------------------------------------------------------------- Errors

/// Errors returned when validating grant parameters, bound parameters, or vault instructions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantError {
    message: String,
}

impl GrantError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for GrantError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for GrantError {}

// ------------------------------------------------------------------------------- Bound Params

/// One typed little-endian field encoded into a flat `bound_params` buffer (`0..=1_024 B`) for
/// `CreateGrant` hashing (`bound_params_hash`) and `RunAsGrant` (`OP_READ_BOUND_PARAM`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BoundParamField {
    Bool(bool),
    U8(u8),
    U16(u16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    U128(u128),
    I128(i128),
    Pubkey(Pubkey),
    Bytes(Vec<u8>),
}

/// Encodes a slice of typed [`BoundParamField`] values into a flat little-endian `bound_params`
/// buffer (`0..=1_024 B`), matching TypeScript `encodeBoundParams` byte-for-byte.
pub fn encode_bound_params(fields: &[BoundParamField]) -> Result<Vec<u8>, GrantError> {
    let mut out = Vec::new();
    for field in fields {
        match field {
            BoundParamField::Bool(v) => out.push(u8::from(*v)),
            BoundParamField::U8(v) => out.push(*v),
            BoundParamField::U16(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U32(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I32(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U64(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I64(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U128(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I128(v) => out.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::Pubkey(pk) => out.extend_from_slice(pk.as_ref()),
            BoundParamField::Bytes(bytes) => out.extend_from_slice(bytes),
        }
        if out.len() > MAX_BOUND_PARAMS_BYTES {
            return Err(GrantError::new(format!(
                "Encoded bound params ({} B) exceed maximum {MAX_BOUND_PARAMS_BYTES} bytes",
                out.len()
            )));
        }
    }
    Ok(out)
}

/// Fluent builder for flat little-endian `bound_params` buffers (`0..=1_024 B`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BoundParamsBuilder {
    bytes: Vec<u8>,
}

impl BoundParamsBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bool(mut self, value: bool) -> Self {
        self.bytes.push(u8::from(value));
        self
    }

    pub fn u8(mut self, value: u8) -> Self {
        self.bytes.push(value);
        self
    }

    pub fn u16(mut self, value: u16) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u32(mut self, value: u32) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i32(mut self, value: i32) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u64(mut self, value: u64) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i64(mut self, value: i64) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u128(mut self, value: u128) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i128(mut self, value: i128) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn pubkey(mut self, value: impl Into<Pubkey>) -> Self {
        self.bytes.extend_from_slice(value.into().as_ref());
        self
    }

    pub fn bytes(mut self, value: impl AsRef<[u8]>) -> Self {
        self.bytes.extend_from_slice(value.as_ref());
        self
    }

    pub fn field(mut self, field: BoundParamField) -> Self {
        match field {
            BoundParamField::Bool(v) => self.bytes.push(u8::from(v)),
            BoundParamField::U8(v) => self.bytes.push(v),
            BoundParamField::U16(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U32(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I32(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U64(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I64(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::U128(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::I128(v) => self.bytes.extend_from_slice(&v.to_le_bytes()),
            BoundParamField::Pubkey(pk) => self.bytes.extend_from_slice(pk.as_ref()),
            BoundParamField::Bytes(bytes) => self.bytes.extend_from_slice(&bytes),
        }
        self
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Validates length `<= 1_024` and returns the encoded buffer.
    pub fn try_finish(self) -> Result<Vec<u8>, GrantError> {
        if self.bytes.len() > MAX_BOUND_PARAMS_BYTES {
            return Err(GrantError::new(format!(
                "Encoded bound params ({} B) exceed maximum {MAX_BOUND_PARAMS_BYTES} bytes",
                self.bytes.len()
            )));
        }
        Ok(self.bytes)
    }

    /// Returns the encoded buffer, panicking if it exceeds [`MAX_BOUND_PARAMS_BYTES`] (`1_024`).
    pub fn finish(self) -> Vec<u8> {
        self.try_finish()
            .expect("bound params must be at most 1,024 bytes")
    }

    /// Computes `SHA-256(bound_params)` (or [`EMPTY_BOUND_PARAMS_HASH`] if empty).
    pub fn try_hash(&self) -> Result<[u8; 32], GrantError> {
        try_hash_bound_params(&self.bytes)
    }

    /// Computes `SHA-256(bound_params)`, panicking if length exceeds [`MAX_BOUND_PARAMS_BYTES`].
    pub fn hash(&self) -> [u8; 32] {
        hash_bound_params(&self.bytes)
    }
}

/// Computes `bound_params_hash = SHA-256(bound_params)` ([`EMPTY_BOUND_PARAMS_HASH`] when empty),
/// rejecting slices longer than [`MAX_BOUND_PARAMS_BYTES`] (`1_024`).
pub fn try_hash_bound_params(bound_params: &[u8]) -> Result<[u8; 32], GrantError> {
    if bound_params.len() > MAX_BOUND_PARAMS_BYTES {
        return Err(GrantError::new(format!(
            "Bound params ({} B) exceed maximum {MAX_BOUND_PARAMS_BYTES} bytes",
            bound_params.len()
        )));
    }
    if bound_params.is_empty() {
        return Ok(EMPTY_BOUND_PARAMS_HASH);
    }
    Ok(solana_sha256_hasher::hash(bound_params).to_bytes())
}

/// Computes `bound_params_hash = SHA-256(bound_params)` ([`EMPTY_BOUND_PARAMS_HASH`] when empty).
/// Panics if `bound_params.len() > MAX_BOUND_PARAMS_BYTES`.
pub fn hash_bound_params(bound_params: &[u8]) -> [u8; 32] {
    try_hash_bound_params(bound_params).expect("bound params must be at most 1,024 bytes")
}

// ------------------------------------------------------------------------------- Instructions 9..=13

/// Parameters for `CreateGrant` (`IX_CREATE_GRANT = 9`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateGrantParams {
    /// Vault & grant owner (single EOA, hardware wallet, or Squads Vault PDA). Must sign.
    pub owner: Pubkey,
    /// Optional separate rent payer (`signer, writable`). Defaults to `owner` (single-wallet UX).
    pub payer: Option<Pubkey>,
    /// Whether the `owner` account meta is writable. Defaults to `false` (important when `owner`
    /// is a Squads Vault PDA and `payer != owner`).
    pub owner_writable: bool,
    /// Immutable `CAP_VAULT_ELIGIBLE` Ballista template account address.
    pub template: Pubkey,
    /// Vault salt (`0..=65535`).
    pub salt: u16,
    /// Grant ID under `vault_pda` (`0..=65535`).
    pub grant_id: u16,
    /// Grant creation flags (`GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST | GRANT_FLAG_PUBLIC_DELEGATE`).
    pub flags: u8,
    /// Inline `grant.state` byte length (`0..=128`).
    pub state_len: u8,
    /// Optional initial state bytes (empty for zero-init, or exact `state_len` bytes).
    pub initial_state: Vec<u8>,
    /// Maximum executions (`0` = unlimited; MUST be `> 0` if `AUTO_CLOSE_ON_EXHAUST` is set).
    pub max_runs: u32,
    /// Unix timestamp expiry (`0` = no expiry; negative forbidden).
    pub expiry_ts: i64,
    /// Earliest slot the grant can run (`0` = immediately ready).
    pub ready_slot: u64,
    /// Delegate pubkey (`Pubkey::default()` / all zeroes iff `GRANT_FLAG_PUBLIC_DELEGATE` is set).
    pub delegate: Pubkey,
    /// `SHA-256(bound_params)` (defaults to [`EMPTY_BOUND_PARAMS_HASH`]).
    pub bound_params_hash: [u8; 32],
    /// Optional protocol fee treasury account (`accounts[6]`, writable). Required when the on-chain
    /// `FeeConfig` sets `grant_fee_lamports > 0`.
    pub fee_treasury: Option<Pubkey>,
}

impl CreateGrantParams {
    /// Creates parameters for a private-delegate grant with defaults (`salt = 0`, `grant_id = 0`,
    /// `state_len = 0`, `max_runs = 0`, `expiry_ts = 0`, `ready_slot = 0`, empty bound params).
    pub fn private(owner: Pubkey, template: Pubkey, delegate: Pubkey) -> Self {
        Self {
            owner,
            payer: None,
            owner_writable: false,
            template,
            salt: 0,
            grant_id: 0,
            flags: 0,
            state_len: 0,
            initial_state: Vec::new(),
            max_runs: 0,
            expiry_ts: 0,
            ready_slot: 0,
            delegate,
            bound_params_hash: EMPTY_BOUND_PARAMS_HASH,
            fee_treasury: None,
        }
    }

    /// Creates parameters for a `GRANT_FLAG_PUBLIC_DELEGATE` grant (`delegate = [0; 32]`).
    pub fn public(owner: Pubkey, template: Pubkey) -> Self {
        Self {
            owner,
            payer: None,
            owner_writable: false,
            template,
            salt: 0,
            grant_id: 0,
            flags: GRANT_FLAG_PUBLIC_DELEGATE,
            state_len: 0,
            initial_state: Vec::new(),
            max_runs: 0,
            expiry_ts: 0,
            ready_slot: 0,
            delegate: Pubkey::default(),
            bound_params_hash: EMPTY_BOUND_PARAMS_HASH,
            fee_treasury: None,
        }
    }

    pub fn payer(mut self, payer: Pubkey) -> Self {
        self.payer = Some(payer);
        self
    }

    pub fn owner_writable(mut self, writable: bool) -> Self {
        self.owner_writable = writable;
        self
    }

    pub fn salt(mut self, salt: u16) -> Self {
        self.salt = salt;
        self
    }

    pub fn grant_id(mut self, grant_id: u16) -> Self {
        self.grant_id = grant_id;
        self
    }

    pub fn auto_close_on_exhaust(mut self) -> Self {
        self.flags |= GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST;
        self
    }

    pub fn public_delegate(mut self) -> Self {
        self.flags |= GRANT_FLAG_PUBLIC_DELEGATE;
        self.delegate = Pubkey::default();
        self
    }

    pub fn state_len(mut self, state_len: u8) -> Self {
        self.state_len = state_len;
        self
    }

    pub fn initial_state(mut self, bytes: impl AsRef<[u8]>) -> Self {
        let slice = bytes.as_ref();
        self.state_len = u8::try_from(slice.len()).unwrap_or(u8::MAX);
        self.initial_state = slice.to_vec();
        self
    }

    pub fn max_runs(mut self, max_runs: u32) -> Self {
        self.max_runs = max_runs;
        self
    }

    pub fn expiry_ts(mut self, expiry_ts: i64) -> Self {
        self.expiry_ts = expiry_ts;
        self
    }

    pub fn ready_slot(mut self, ready_slot: u64) -> Self {
        self.ready_slot = ready_slot;
        self
    }

    pub fn bound_params(mut self, bound_params: &[u8]) -> Self {
        self.bound_params_hash = hash_bound_params(bound_params);
        self
    }

    pub fn bound_params_hash(mut self, hash: [u8; 32]) -> Self {
        self.bound_params_hash = hash;
        self
    }

    /// Sets the writable protocol fee `treasury` account (`accounts[6]`) required when on-chain
    /// `FeeConfig.grant_fee_lamports > 0`.
    pub fn fee_treasury(mut self, treasury: Pubkey) -> Self {
        self.fee_treasury = Some(treasury);
        self
    }

    fn validate(&self) -> Result<(), GrantError> {
        if (self.flags & !GRANT_CREATE_FLAGS_MASK) != 0 {
            return Err(GrantError::new(format!(
                "Invalid CreateGrant flags: 0x{:02x}",
                self.flags
            )));
        }
        let state_len = usize::from(self.state_len);
        if state_len > MAX_GRANT_STATE_LEN {
            return Err(GrantError::new(format!(
                "Grant state length {state_len} exceeds maximum {MAX_GRANT_STATE_LEN}"
            )));
        }
        if !self.initial_state.is_empty() && self.initial_state.len() != state_len {
            return Err(GrantError::new(format!(
                "Grant initial_state length ({}) must be 0 or equal state_len ({state_len})",
                self.initial_state.len()
            )));
        }
        if self.expiry_ts < 0 {
            return Err(GrantError::new("expiry_ts must be a non-negative i64"));
        }
        let auto_close = (self.flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) != 0;
        if auto_close && self.max_runs == 0 {
            return Err(GrantError::new(
                "AUTO_CLOSE_ON_EXHAUST requires max_runs > 0",
            ));
        }
        let is_public = (self.flags & GRANT_FLAG_PUBLIC_DELEGATE) != 0;
        let is_zero = self.delegate.to_bytes() == [0u8; 32];
        if is_public != is_zero {
            return Err(GrantError::new(
                "delegate must be all zeroes if and only if PUBLIC_DELEGATE is set",
            ));
        }
        Ok(())
    }
}

/// Builds a `CreateGrant` (`IX_CREATE_GRANT = 9`) instruction under [`crate::ID`].
pub fn create_grant(params: &CreateGrantParams) -> Result<Instruction, GrantError> {
    create_grant_for_program(params, &ID)
}

/// Alias for [`create_grant`].
pub fn create_grant_instruction(params: &CreateGrantParams) -> Result<Instruction, GrantError> {
    create_grant(params)
}

/// Builds a `CreateGrant` (`IX_CREATE_GRANT = 9`) instruction under `program_id`.
pub fn create_grant_for_program(
    params: &CreateGrantParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    params.validate()?;
    let payer = params.payer.unwrap_or(params.owner);
    let (vault_pda, _) =
        find_policy_vault_address(&params.owner, &params.template, params.salt, program_id);
    let (grant_pda, _) = find_grant_address(&vault_pda, params.grant_id, program_id);
    let (fee_config, _) = crate::fee::find_fee_config_address(program_id);
    let data = encode_create_grant(
        params.salt,
        params.grant_id,
        params.flags,
        params.state_len,
        params.max_runs,
        params.expiry_ts,
        params.ready_slot,
        &params.delegate.to_bytes(),
        &params.bound_params_hash,
        &params.initial_state,
    );
    let mut accounts = Vec::with_capacity(6 + usize::from(params.fee_treasury.is_some()));
    accounts.push(AccountMeta {
        pubkey: params.owner,
        is_signer: true,
        is_writable: params.owner_writable,
    });
    accounts.push(AccountMeta::new(payer, true));
    accounts.push(AccountMeta::new_readonly(params.template, false));
    accounts.push(AccountMeta::new(grant_pda, false));
    accounts.push(AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false));
    accounts.push(AccountMeta::new_readonly(fee_config, false));
    if let Some(treasury) = params.fee_treasury {
        accounts.push(AccountMeta::new(treasury, false));
    }
    Ok(Instruction {
        program_id: *program_id,
        accounts,
        data,
    })
}

/// Alias for [`create_grant_for_program`].
pub fn create_grant_instruction_for_program(
    params: &CreateGrantParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    create_grant_for_program(params, program_id)
}

/// Builds a `RevokeGrant` (`IX_REVOKE_GRANT = 10`) instruction under [`crate::ID`].
pub fn revoke_grant(owner: Pubkey, grant_pda: Pubkey) -> Instruction {
    revoke_grant_for_program(owner, grant_pda, &ID)
}

/// Alias for [`revoke_grant`].
pub fn revoke_grant_instruction(owner: Pubkey, grant_pda: Pubkey) -> Instruction {
    revoke_grant(owner, grant_pda)
}

/// Builds a `RevokeGrant` (`IX_REVOKE_GRANT = 10`) instruction under `program_id`.
pub fn revoke_grant_for_program(
    owner: Pubkey,
    grant_pda: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new(grant_pda, false),
        ],
        data: encode_revoke_grant(),
    }
}

/// Alias for [`revoke_grant_for_program`].
pub fn revoke_grant_instruction_for_program(
    owner: Pubkey,
    grant_pda: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    revoke_grant_for_program(owner, grant_pda, program_id)
}

/// Builds a `CloseGrant` (`IX_CLOSE_GRANT = 11`) instruction under [`crate::ID`].
///
/// Owner may close anytime to any writable non-grant `rent_recipient`; any third party may
/// permissionlessly sweep an expired grant (`expiry_ts > 0 && now > expiry_ts`) strictly to
/// `rent_recipient == grant.owner`.
pub fn close_grant(authority: Pubkey, grant_pda: Pubkey, rent_recipient: Pubkey) -> Instruction {
    close_grant_for_program(authority, grant_pda, rent_recipient, &ID)
}

/// Alias for [`close_grant`].
pub fn close_grant_instruction(
    authority: Pubkey,
    grant_pda: Pubkey,
    rent_recipient: Pubkey,
) -> Instruction {
    close_grant(authority, grant_pda, rent_recipient)
}

/// Builds a `CloseGrant` (`IX_CLOSE_GRANT = 11`) instruction under `program_id`.
pub fn close_grant_for_program(
    authority: Pubkey,
    grant_pda: Pubkey,
    rent_recipient: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new(rent_recipient, false),
        ],
        data: encode_close_grant(),
    }
}

/// Alias for [`close_grant_for_program`].
pub fn close_grant_instruction_for_program(
    authority: Pubkey,
    grant_pda: Pubkey,
    rent_recipient: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    close_grant_for_program(authority, grant_pda, rent_recipient, program_id)
}

/// Parameters for raw `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) instruction building.
///
/// When authoring with a [`crate::template::CompiledTemplate`], prefer
/// [`crate::template::CompiledTemplate::run_as_grant`] which binds accounts and inputs by name and
/// resolves named [`crate::PostConditionBuilder`] trailers automatically.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunAsGrantParams {
    pub template: Pubkey,
    pub grant_pda: Pubkey,
    pub vault_pda: Pubkey,
    pub caller: Pubkey,
    /// Set `true` for `GRANT_FLAG_PUBLIC_DELEGATE` grants so `caller` need not sign prefix slot 3.
    pub public_delegate: bool,
    /// Optional explicit `caller` writability on prefix slot 3. Defaults to `false`.
    pub caller_writable: bool,
    /// Optional explicit `vault_pda` writability on prefix slot 2; auto-inferred from
    /// `runtime_accounts` when `None`.
    pub vault_writable: Option<bool>,
    /// Required when the grant has `GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST` set (`accounts[4] =
    /// rent_recipient(w)` == `grant.owner`). Static across all runs of the grant.
    pub rent_recipient: Option<Pubkey>,
    /// Runtime account metas passed after the 4 (or 5) prefix accounts.
    pub runtime_accounts: Vec<AccountMeta>,
    /// Raw bound params bytes matching `grant.bound_params_hash` (`0..=1_024 B`).
    pub bound_params: Vec<u8>,
    /// Encoded `RunInputs` bytes (`group_lengths | fixed_inputs | row_inputs`).
    pub input_bytes: Vec<u8>,
    /// Optional encoded Lighthouse v2 post-condition trailer bytes.
    pub trailer_bytes: Option<Vec<u8>>,
}

impl RunAsGrantParams {
    pub fn new(template: Pubkey, grant_pda: Pubkey, vault_pda: Pubkey, caller: Pubkey) -> Self {
        Self {
            template,
            grant_pda,
            vault_pda,
            caller,
            public_delegate: false,
            caller_writable: false,
            vault_writable: None,
            rent_recipient: None,
            runtime_accounts: Vec::new(),
            bound_params: Vec::new(),
            input_bytes: Vec::new(),
            trailer_bytes: None,
        }
    }

    pub fn public_delegate(mut self, public: bool) -> Self {
        self.public_delegate = public;
        self
    }

    pub fn caller_writable(mut self, writable: bool) -> Self {
        self.caller_writable = writable;
        self
    }

    pub fn vault_writable(mut self, writable: bool) -> Self {
        self.vault_writable = Some(writable);
        self
    }

    pub fn rent_recipient(mut self, recipient: Pubkey) -> Self {
        self.rent_recipient = Some(recipient);
        self
    }

    pub fn runtime_accounts(mut self, accounts: Vec<AccountMeta>) -> Self {
        self.runtime_accounts = accounts;
        self
    }

    pub fn bound_params(mut self, bound_params: impl AsRef<[u8]>) -> Self {
        self.bound_params = bound_params.as_ref().to_vec();
        self
    }

    pub fn input_bytes(mut self, input_bytes: impl AsRef<[u8]>) -> Self {
        self.input_bytes = input_bytes.as_ref().to_vec();
        self
    }

    pub fn trailer_bytes(mut self, trailer_bytes: impl AsRef<[u8]>) -> Self {
        self.trailer_bytes = Some(trailer_bytes.as_ref().to_vec());
        self
    }
}

/// Builds a `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) instruction under [`crate::ID`].
pub fn run_as_grant(params: &RunAsGrantParams) -> Result<Instruction, GrantError> {
    run_as_grant_for_program(params, &ID)
}

/// Alias for [`run_as_grant`].
pub fn run_as_grant_instruction(params: &RunAsGrantParams) -> Result<Instruction, GrantError> {
    run_as_grant(params)
}

/// Builds a `RunAsGrant` (`IX_RUN_AS_GRANT = 12`) instruction under `program_id`.
pub fn run_as_grant_for_program(
    params: &RunAsGrantParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    if params.bound_params.len() > MAX_BOUND_PARAMS_BYTES {
        return Err(GrantError::new(format!(
            "bound_params ({} B) exceed maximum {MAX_BOUND_PARAMS_BYTES} bytes",
            params.bound_params.len()
        )));
    }
    let prefix_count = if params.rent_recipient.is_some() { 5 } else { 4 };
    if prefix_count + params.runtime_accounts.len() > MAX_RUNTIME_ACCOUNTS {
        return Err(GrantError::new(format!(
            "RunAsGrant uses {} accounts; maximum is {MAX_RUNTIME_ACCOUNTS}",
            prefix_count + params.runtime_accounts.len()
        )));
    }
    let vault_writable = params.vault_writable.unwrap_or_else(|| {
        params
            .runtime_accounts
            .iter()
            .any(|meta| meta.pubkey == params.vault_pda && meta.is_writable)
    });
    let mut accounts = Vec::with_capacity(prefix_count + params.runtime_accounts.len());
    accounts.push(AccountMeta::new_readonly(params.template, false));
    accounts.push(AccountMeta::new(params.grant_pda, false));
    accounts.push(AccountMeta {
        pubkey: params.vault_pda,
        is_signer: false,
        is_writable: vault_writable,
    });
    accounts.push(AccountMeta {
        pubkey: params.caller,
        is_signer: !params.public_delegate,
        is_writable: params.caller_writable,
    });
    if let Some(rr) = params.rent_recipient {
        accounts.push(AccountMeta::new(rr, false));
    }
    accounts.extend(params.runtime_accounts.iter().cloned());

    let (run_flags, run_data) = combine_run_data(&params.input_bytes, params.trailer_bytes.as_deref());
    let data = encode_run_as_grant(run_flags, &params.bound_params, &run_data);
    Ok(Instruction {
        program_id: *program_id,
        accounts,
        data,
    })
}

/// Alias for [`run_as_grant_for_program`].
pub fn run_as_grant_instruction_for_program(
    params: &RunAsGrantParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    run_as_grant_for_program(params, program_id)
}

/// Parameters for `VaultOwnerInvoke` (`IX_VAULT_OWNER_INVOKE = 13`) — the mandatory unconditional
/// owner escape hatch for any `PolicyVault`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VaultOwnerInvokeParams {
    /// Vault owner (`signer`).
    pub owner: Pubkey,
    /// Whether the `owner` meta on prefix slot 0 is writable (default `false`).
    pub owner_writable: bool,
    /// `policy_template` pubkey used in `PolicyVault` PDA derivation (need not exist on-chain).
    pub policy_template: Pubkey,
    /// Vault salt (`0..=65535`).
    pub salt: u16,
    /// Optional pre-derived `(vault_pda, vault_bump)`; derived automatically if `None`.
    pub vault: Option<(Pubkey, u8)>,
    /// Optional explicit `vault_pda` writability on prefix slot 1; auto-inferred from
    /// `cpi_accounts` when `None`.
    pub vault_writable: Option<bool>,
    /// Target program to invoke (`target_program == ballista_program_id` is rejected on-chain with
    /// `SelfReentryForbidden`).
    pub target_program: Pubkey,
    /// CPI account metas passed to `target_program` (`0..=61` accounts).
    pub cpi_accounts: Vec<AccountMeta>,
    /// `None` = passthrough mode (`flags = 0`); `Some((writable_mask, signer_mask))` = explicit
    /// privilege masks mode (`flags = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS`).
    pub explicit_masks: Option<(u64, u64)>,
    /// Raw instruction data forwarded verbatim to `target_program` (`0..=4_096 B`).
    pub cpi_data: Vec<u8>,
}

impl VaultOwnerInvokeParams {
    pub fn new(
        owner: Pubkey,
        policy_template: Pubkey,
        salt: u16,
        target_program: Pubkey,
        cpi_accounts: Vec<AccountMeta>,
        cpi_data: impl AsRef<[u8]>,
    ) -> Self {
        Self {
            owner,
            owner_writable: false,
            policy_template,
            salt,
            vault: None,
            vault_writable: None,
            target_program,
            cpi_accounts,
            explicit_masks: None,
            cpi_data: cpi_data.as_ref().to_vec(),
        }
    }

    pub fn owner_writable(mut self, writable: bool) -> Self {
        self.owner_writable = writable;
        self
    }

    pub fn vault(mut self, vault_pda: Pubkey, vault_bump: u8) -> Self {
        self.vault = Some((vault_pda, vault_bump));
        self
    }

    pub fn vault_writable(mut self, writable: bool) -> Self {
        self.vault_writable = Some(writable);
        self
    }

    /// Switches from passthrough mode (`flags = 0`) to explicit masks mode
    /// (`VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS`).
    pub fn explicit_masks(mut self, writable_mask: u64, signer_mask: u64) -> Self {
        self.explicit_masks = Some((writable_mask, signer_mask));
        self
    }
}

/// Builds a `VaultOwnerInvoke` (`IX_VAULT_OWNER_INVOKE = 13`) instruction under [`crate::ID`].
pub fn vault_owner_invoke(params: &VaultOwnerInvokeParams) -> Result<Instruction, GrantError> {
    vault_owner_invoke_for_program(params, &ID)
}

/// Alias for [`vault_owner_invoke`].
pub fn vault_owner_invoke_instruction(
    params: &VaultOwnerInvokeParams,
) -> Result<Instruction, GrantError> {
    vault_owner_invoke(params)
}

/// Builds a `VaultOwnerInvoke` (`IX_VAULT_OWNER_INVOKE = 13`) instruction under `program_id`.
pub fn vault_owner_invoke_for_program(
    params: &VaultOwnerInvokeParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    if params.cpi_data.len() > MAX_CPI_DATA_LEN {
        return Err(GrantError::new(format!(
            "VaultOwnerInvoke cpi_data ({} B) exceeds maximum {MAX_CPI_DATA_LEN} bytes",
            params.cpi_data.len()
        )));
    }
    let max_cpi_accounts = MAX_RUNTIME_ACCOUNTS - 3;
    if params.cpi_accounts.len() > max_cpi_accounts {
        return Err(GrantError::new(format!(
            "VaultOwnerInvoke accepts at most {max_cpi_accounts} CPI accounts, got {}",
            params.cpi_accounts.len()
        )));
    }
    let (vault_pda, vault_bump) = params.vault.unwrap_or_else(|| {
        find_policy_vault_address(&params.owner, &params.policy_template, params.salt, program_id)
    });
    let vault_writable = params.vault_writable.unwrap_or_else(|| {
        params
            .cpi_accounts
            .iter()
            .any(|meta| meta.pubkey == vault_pda && meta.is_writable)
    });
    let mut accounts = Vec::with_capacity(3 + params.cpi_accounts.len());
    accounts.push(AccountMeta {
        pubkey: params.owner,
        is_signer: true,
        is_writable: params.owner_writable,
    });
    accounts.push(AccountMeta {
        pubkey: vault_pda,
        is_signer: false,
        is_writable: vault_writable,
    });
    accounts.push(AccountMeta::new_readonly(params.target_program, false));
    accounts.extend(params.cpi_accounts.iter().cloned());

    let data = encode_vault_owner_invoke(
        &params.policy_template.to_bytes(),
        params.salt,
        vault_bump,
        params.explicit_masks,
        &params.cpi_data,
    );
    Ok(Instruction {
        program_id: *program_id,
        accounts,
        data,
    })
}

/// Alias for [`vault_owner_invoke_for_program`].
pub fn vault_owner_invoke_instruction_for_program(
    params: &VaultOwnerInvokeParams,
    program_id: &Pubkey,
) -> Result<Instruction, GrantError> {
    vault_owner_invoke_for_program(params, program_id)
}
