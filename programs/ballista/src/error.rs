use ballista_common::template::{encode_error, TemplateError};
use pinocchio::error::ProgramError;
use thiserror::Error;

/// Runtime error kinds (`6000..=6057`). The on-chain code is the discriminant, optionally combined
/// with a 16-bit context (program counter, account index, input index, or post-condition index) in
/// the high bits via [`vm_error`].
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum BallistaError {
    #[error("invalid instruction data")]
    InvalidInstructionData = 6000,
    #[error("invalid template account")]
    InvalidTemplateAccount,
    #[error("invalid template program")]
    InvalidTemplateProgram,
    #[error("template is not uploading")]
    TemplateNotUploading,
    #[error("template is not finalized")]
    TemplateNotFinalized,
    #[error("template is immutable and cannot be closed")]
    TemplateImmutable,
    #[error("invalid template creator")]
    InvalidCreator,
    #[error("invalid chunk offset")]
    InvalidChunkOffset,
    #[error("template hash mismatch")]
    HashMismatch,
    #[error("template capabilities do not satisfy required flags")]
    CapabilityMismatch,
    #[error("invalid run inputs")]
    InvalidRunInputs,
    #[error("invalid runtime account")]
    InvalidRuntimeAccount,
    #[error("invalid account range")]
    InvalidAccountRange,
    #[error("invalid register")]
    InvalidRegister,
    #[error("register type mismatch")]
    TypeMismatch,
    #[error("invalid boolean byte in account or instruction data")]
    InvalidBoolData,
    #[error("arithmetic overflow")]
    ArithmeticOverflow,
    #[error("division by zero")]
    DivisionByZero,
    #[error("template requirement failed")]
    RequirementFailed,
    #[error("CPI data exceeds its declared bound")]
    CpiDataTooLarge,
    #[error("PDA derivation failed")]
    InvalidPdaDerivation,
    #[error("return data is missing")]
    MissingReturnData,
    #[error("return data came from a different program")]
    ReturnDataMismatch,
    /// A runtime account failed its declared constraint before execution or during
    /// `REVALIDATE_ACCOUNT`; the context is the runtime account index (`0..63`).
    #[error("runtime account does not satisfy its constraint")]
    AccountConstraintFailed,
    /// CPI accounts including the forwarded group exceed `MAX_CPI_ACCOUNTS` (64); the context is
    /// the total account count.
    #[error("CPI accounts including the forwarded group exceed the limit")]
    CpiAccountLimitExceeded,
    /// A `REPEAT` count above the loop's static maximum; the context is the program counter.
    #[error("loop count exceeds its maximum")]
    LoopCountExceeded,
    /// An introspection index, account position, or instruction data byte range is out of range;
    /// the context is the program counter.
    #[error("instruction, account position or byte range out of range")]
    InstructionOutOfRange,
    /// A `READ_BYTES` or `SLICE_BYTES` range exceeded the source byte slice; the context is the
    /// program counter.
    #[error("byte range out of bounds")]
    BytesOutOfRange,
    /// `READ_ACCOUNT(BYTES)` targeted an account that is neither `STRICT_READONLY` nor a non-writable
    /// slot in a zero-CPI template; the context is the program counter.
    #[error("bytes were read from a writable account")]
    WritableAccountBytesRead,
    /// A writable CPI account meta aliased either the executing template account, the executing
    /// grant account, or an account declared `ACCOUNT_STRICT_READONLY`; the context is the
    /// program counter.
    #[error("writable CPI target aliases template, grant, or strict-readonly account")]
    StrictReadonlyViolation,
    /// `GUARD_SIGNER_GROUP` rejected an unauthorized writable group member (SOL/Token/Mint
    /// authority match) or an unsorted/duplicate group; the context is the program counter.
    #[error("signer group guard rejected a writable member or ordering")]
    SignerGroupViolation,
    /// A caller-attached post-condition trailer is malformed; context is the failing condition
    /// index (`0..15`) or `0xFFFF` for framing errors.
    #[error("invalid post-condition trailer")]
    InvalidPostCondition,
    /// A caller-attached Lighthouse post-condition failed; context is the condition index (`0..15`).
    #[error("post-condition assertion failed")]
    PostConditionFailed,
    /// Required writable account was not marked writable.
    #[error("required account is not writable")]
    AccountNotWritable,
    /// Wrong owner, invalid PDA derivation, corrupt `GrantAccountHeader`, or already initialized
    /// at `CreateGrant`.
    #[error("invalid grant account")]
    InvalidGrantAccount,
    /// Signer does not match `grant.owner` on `RevokeGrant` or non-expirable `CloseGrant`.
    #[error("invalid grant owner")]
    InvalidGrantOwner,
    /// `RunAsGrant` caller does not match `grant.delegate` (private grant).
    #[error("invalid grant delegate")]
    InvalidGrantDelegate,
    /// `RunAsGrant` attempted on a revoked grant.
    #[error("grant has been revoked")]
    GrantRevoked,
    /// `RunAsGrant` attempted after `expiry_ts` (`expiry_ts > 0 && now > expiry_ts`).
    #[error("grant has expired")]
    GrantExpired,
    /// `RunAsGrant` attempted before `ready_slot` (`ready_slot > 0 && slot < ready_slot`).
    #[error("grant is not yet ready")]
    GrantNotReady,
    /// `RunAsGrant` attempted when `max_runs > 0 && runs_used >= max_runs` (or `runs_used == u32::MAX`).
    #[error("grant has reached max runs")]
    GrantExhausted,
    /// Permissionless `CloseGrant` attempted while `expiry_ts > 0 && now <= expiry_ts`.
    #[error("grant has not expired yet")]
    GrantNotExpired,
    /// `rent_recipient != grant.owner` (permissionless `CloseGrant` / `AUTO_CLOSE_ON_EXHAUST`) or
    /// `rent_recipient == grant_pda`.
    #[error("invalid rent recipient")]
    InvalidRentRecipient,
    /// `RunAsGrant` `sha256(bound_params) != grant.bound_params_hash`.
    #[error("bound params hash mismatch")]
    BoundParamsHashMismatch,
    /// `CreateGrant` or `RunAsGrant` template lacks `CAP_VAULT_ELIGIBLE`.
    #[error("template is not vault eligible")]
    TemplateNotVaultEligible,
    /// Vault/grant-only template or opcode executed outside `RunAsGrant`.
    #[error("vault or grant feature requires RunAsGrant")]
    GrantRequired,
    /// `vault_pda` fails PDA check or is owned by Ballista.
    #[error("invalid policy vault account")]
    InvalidVaultAccount,
    /// `VaultOwnerInvoke` attempted `target_program == crate::ID`.
    #[error("vault owner invoke cannot target ballista")]
    SelfReentryForbidden,
    /// `OP_READ_BOUND_PARAM` offset/length out of bounds (or dyn len `0` / `> 1_024`).
    #[error("bound params read out of range")]
    BoundParamsOutOfRange,
    /// `OP_READ_GRANT_STATE` / `OP_WRITE_GRANT_STATE` exceeds `grant.state_len`.
    #[error("grant state access out of bounds")]
    GrantStateOutOfBounds,
    /// `OP_DUTCH_BOUNTY` called with `min_bounty > max_bounty`.
    #[error("invalid dutch bounty bounds")]
    InvalidDutchBounty,
    /// `RunAsGrant` `accounts[0]` does not match `grant.policy_template`.
    #[error("grant policy template mismatch")]
    GrantTemplateMismatch,
    /// Wrong `fee_config` PDA, wrong owner, System-owned with `data_len > 0`, corrupt/wrong-bump
    /// `FeeConfigHeader`, or `fee_config == payer` on `InitFeeConfig`.
    #[error("invalid fee config account")]
    InvalidFeeConfig,
    /// `InitFeeConfig` called when canonical `fee_config` PDA is already owned by `crate::ID`.
    #[error("fee config is already initialized")]
    FeeConfigAlreadyInitialized,
    /// `InitFeeConfig` `program_data` PDA/owner/layout/`Option::None`/authority mismatch,
    /// `UpdateFeeConfig` signer `!= current.authority`, or non-zero `authority` aliasing
    /// `fee_config` / `crate::ID`.
    #[error("invalid fee authority")]
    InvalidFeeAuthority,
    /// `UpdateFeeConfig` called when `current.authority == [0u8; 32]`.
    #[error("fee config authority is permanently frozen")]
    FeeConfigFrozen,
    /// `template_fee_lamports > MAX_TEMPLATE_FEE_LAMPORTS` (`100_000_000`) or
    /// `grant_fee_lamports > MAX_GRANT_FEE_LAMPORTS` (`20_000_000`).
    #[error("fee exceeds hard-coded protocol cap")]
    FeeExceedsCap,
    /// `treasury == [0; 32]`, `treasury == fee_config`, `treasury == crate::ID`; or on charged
    /// creation (`fee > 0`): missing treasury, address `!= config.treasury`, owned by `crate::ID`,
    /// or aliases `template`/`grant_pda`/`vault_pda`/`fee_config`.
    #[error("invalid fee treasury account")]
    InvalidFeeTreasury,
}

pub use ballista_common::template::RUNTIME_ERROR_NAMES;

impl BallistaError {
    /// The bare error code without context bits.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

impl From<BallistaError> for ProgramError {
    fn from(error: BallistaError) -> Self {
        ProgramError::Custom(error.code())
    }
}

/// A runtime failure with its location encoded in the high 16 bits of the custom code.
pub fn vm_error(kind: BallistaError, context: u16) -> ProgramError {
    ProgramError::Custom(encode_error(kind.code(), context))
}

/// Verifier failures keep their own code range (`6100..=6138`) so callers can tell them from
/// runtime failures.
pub fn verifier_error(error: TemplateError) -> ProgramError {
    let (code, context) = error.code();
    ProgramError::Custom(encode_error(code, context))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballista_common::template::{decode_error, RUNTIME_ERROR_BASE, VERIFIER_ERROR_BASE};

    #[test]
    fn runtime_error_names_match_the_shared_fixture_in_code_order() {
        let variants = [
            BallistaError::InvalidInstructionData,
            BallistaError::InvalidTemplateAccount,
            BallistaError::InvalidTemplateProgram,
            BallistaError::TemplateNotUploading,
            BallistaError::TemplateNotFinalized,
            BallistaError::TemplateImmutable,
            BallistaError::InvalidCreator,
            BallistaError::InvalidChunkOffset,
            BallistaError::HashMismatch,
            BallistaError::CapabilityMismatch,
            BallistaError::InvalidRunInputs,
            BallistaError::InvalidRuntimeAccount,
            BallistaError::InvalidAccountRange,
            BallistaError::InvalidRegister,
            BallistaError::TypeMismatch,
            BallistaError::InvalidBoolData,
            BallistaError::ArithmeticOverflow,
            BallistaError::DivisionByZero,
            BallistaError::RequirementFailed,
            BallistaError::CpiDataTooLarge,
            BallistaError::InvalidPdaDerivation,
            BallistaError::MissingReturnData,
            BallistaError::ReturnDataMismatch,
            BallistaError::AccountConstraintFailed,
            BallistaError::CpiAccountLimitExceeded,
            BallistaError::LoopCountExceeded,
            BallistaError::InstructionOutOfRange,
            BallistaError::BytesOutOfRange,
            BallistaError::WritableAccountBytesRead,
            BallistaError::StrictReadonlyViolation,
            BallistaError::SignerGroupViolation,
            BallistaError::InvalidPostCondition,
            BallistaError::PostConditionFailed,
            BallistaError::AccountNotWritable,
            BallistaError::InvalidGrantAccount,
            BallistaError::InvalidGrantOwner,
            BallistaError::InvalidGrantDelegate,
            BallistaError::GrantRevoked,
            BallistaError::GrantExpired,
            BallistaError::GrantNotReady,
            BallistaError::GrantExhausted,
            BallistaError::GrantNotExpired,
            BallistaError::InvalidRentRecipient,
            BallistaError::BoundParamsHashMismatch,
            BallistaError::TemplateNotVaultEligible,
            BallistaError::GrantRequired,
            BallistaError::InvalidVaultAccount,
            BallistaError::SelfReentryForbidden,
            BallistaError::BoundParamsOutOfRange,
            BallistaError::GrantStateOutOfBounds,
            BallistaError::InvalidDutchBounty,
            BallistaError::GrantTemplateMismatch,
            BallistaError::InvalidFeeConfig,
            BallistaError::FeeConfigAlreadyInitialized,
            BallistaError::InvalidFeeAuthority,
            BallistaError::FeeConfigFrozen,
            BallistaError::FeeExceedsCap,
            BallistaError::InvalidFeeTreasury,
        ];
        assert_eq!(variants.len(), RUNTIME_ERROR_NAMES.len());
        assert_eq!(variants.len(), 58);
        for (index, variant) in variants.iter().enumerate() {
            assert_eq!(
                variant.code(),
                RUNTIME_ERROR_BASE + index as u32,
                "{variant:?}"
            );
            assert_eq!(format!("{variant:?}"), RUNTIME_ERROR_NAMES[index]);
        }
        let shared: Vec<&str> = include_str!("../../../fixtures/runtime-error-names.txt")
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(shared, RUNTIME_ERROR_NAMES.to_vec());

        let verifier: Vec<&str> = include_str!("../../../fixtures/verifier-error-names.txt")
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(verifier.len(), 39);
        assert_eq!(
            verifier,
            ballista_common::template::VERIFIER_ERROR_NAMES.to_vec()
        );
    }

    #[test]
    fn runtime_codes_start_at_6000_and_stay_below_the_verifier_range() {
        assert_eq!(BallistaError::InvalidInstructionData.code(), 6000);
        assert_eq!(BallistaError::AccountNotWritable.code(), 6033);
        assert_eq!(BallistaError::InvalidGrantAccount.code(), 6034);
        assert_eq!(BallistaError::GrantTemplateMismatch.code(), 6051);
        assert_eq!(BallistaError::InvalidFeeConfig.code(), 6052);
        assert_eq!(BallistaError::FeeConfigAlreadyInitialized.code(), 6053);
        assert_eq!(BallistaError::InvalidFeeAuthority.code(), 6054);
        assert_eq!(BallistaError::FeeConfigFrozen.code(), 6055);
        assert_eq!(BallistaError::FeeExceedsCap.code(), 6056);
        assert_eq!(BallistaError::InvalidFeeTreasury.code(), 6057);
        assert!(BallistaError::InvalidFeeTreasury.code() < VERIFIER_ERROR_BASE);
        assert_eq!(
            vm_error(BallistaError::RequirementFailed, 7),
            ProgramError::Custom((7 << 16) | 6018)
        );
        assert_eq!(
            decode_error(6018 | (7 << 16)),
            (BallistaError::RequirementFailed.code(), 7)
        );
        assert_eq!(
            verifier_error(TemplateError::InvalidCpi(3)),
            ProgramError::Custom((3 << 16) | (VERIFIER_ERROR_BASE + 15))
        );
        assert_eq!(
            verifier_error(TemplateError::VaultPolicyNotEligible(0x0801)),
            ProgramError::Custom((0x0801 << 16) | 6138)
        );
    }
}
