use ballista_common::template::{encode_error, TemplateError};
use pinocchio::error::ProgramError;
use thiserror::Error;

/// Runtime error kinds (`6000..=6033`). The on-chain code is the discriminant, optionally combined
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
    /// A writable CPI account meta aliased either the executing template account or an account
    /// declared `ACCOUNT_STRICT_READONLY`; the context is the program counter.
    #[error("writable CPI target aliases template or strict-readonly account")]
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
    /// Creator or template account was not writable on a lifecycle instruction.
    #[error("required account is not writable")]
    AccountNotWritable,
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

/// Verifier failures keep their own code range (`6100..=6137`) so callers can tell them from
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
        ];
        assert_eq!(variants.len(), RUNTIME_ERROR_NAMES.len());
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
        assert_eq!(
            verifier,
            ballista_common::template::VERIFIER_ERROR_NAMES.to_vec()
        );
    }

    #[test]
    fn runtime_codes_start_at_6000_and_stay_below_the_verifier_range() {
        assert_eq!(BallistaError::InvalidInstructionData.code(), 6000);
        assert_eq!(BallistaError::AccountNotWritable.code(), 6033);
        assert!(BallistaError::AccountNotWritable.code() < VERIFIER_ERROR_BASE);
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
    }
}
