//! Error code encoding round-trip and disjointness of `BVM2` runtime (`6000..=6057`, 58 codes)
//! and verifier (`6100..=6138`, 39 codes) error ranges.

use ballista_common::template::*;
use cvlr::prelude::*;

#[rule]
pub fn rule_error_codes_round_trip() {
    let kind: u32 = nondet();
    cvlr_assume!(kind <= 0xffff);
    let context: u16 = nondet();
    let code = encode_error(kind, context);
    clog!(kind, context, code);
    cvlr_assert!(decode_error(code) == (kind, context));
}

#[rule]
pub fn rule_runtime_error_codes_stay_in_range() {
    let index: u32 = nondet();
    cvlr_assume!((index as usize) < RUNTIME_ERROR_NAMES.len());
    let kind = RUNTIME_ERROR_BASE + index;
    let context: u16 = nondet();
    let code = encode_error(kind, context);
    let (decoded_kind, decoded_context) = decode_error(code);
    clog!(code, decoded_kind, decoded_context);
    cvlr_assert!(decoded_kind == kind);
    cvlr_assert!(decoded_context == context);
    cvlr_assert!(decoded_kind >= RUNTIME_ERROR_BASE);
    cvlr_assert!(decoded_kind < RUNTIME_ERROR_BASE + RUNTIME_ERROR_NAMES.len() as u32);
    // Runtime codes (6000..=6057) remain strictly below verifier codes (6100..=6138).
    cvlr_assert!(decoded_kind < VERIFIER_ERROR_BASE);
}

#[rule]
pub fn rule_verifier_error_codes_are_distinct_and_in_range() {
    let index: usize = nondet();
    cvlr_assume!(index < VERIFIER_ERROR_NAMES.len());
    let error = match index {
        0 => TemplateError::Truncated,
        1 => TemplateError::PayloadTooLarge(nondet()),
        2 => TemplateError::InvalidMagic,
        3 => TemplateError::UnsupportedVersion(nondet()),
        4 => TemplateError::InvalidReservedBytes,
        5 => TemplateError::SectionLengthMismatch,
        6 => TemplateError::CountOverflow,
        7 => TemplateError::TooManyAccounts,
        8 => TemplateError::TooManyInputs,
        9 => TemplateError::TooManyRegisters,
        10 => TemplateError::TooManyInstructions,
        11 => TemplateError::InvalidBatch,
        12 => TemplateError::InvalidAccountConstraint(nondet()),
        13 => TemplateError::InvalidInput(nondet()),
        14 => TemplateError::InvalidInstruction(nondet()),
        15 => TemplateError::InvalidCpi(nondet()),
        16 => TemplateError::InvalidCpiAccount(nondet()),
        17 => TemplateError::InvalidDataSegment(nondet()),
        18 => TemplateError::InvalidConst(nondet()),
        19 => TemplateError::InvalidPubkey(nondet()),
        20 => TemplateError::InvalidRegister(nondet()),
        21 => TemplateError::RegisterNotInitialized(nondet()),
        22 => TemplateError::TypeMismatch,
        23 => TemplateError::InvalidBlobRange,
        24 => TemplateError::ExcessiveCpiExpansion,
        25 => TemplateError::ExcessiveComputeUnits,
        26 => TemplateError::InvalidFlags(nondet()),
        27 => TemplateError::InvalidCarry(nondet()),
        28 => TemplateError::ReadOutOfBounds(nondet()),
        29 => TemplateError::TooManyCpiAccounts(nondet()),
        30 => TemplateError::InvalidReturnData(nondet()),
        31 => TemplateError::InvalidMinIterations,
        32 => TemplateError::TooManyAccountGroups,
        33 => TemplateError::InvalidLoop(nondet()),
        34 => TemplateError::InvalidBranch(nondet()),
        35 => TemplateError::InvalidOutput(nondet()),
        36 => TemplateError::InvalidIntrospection(nondet()),
        37 => TemplateError::InvalidAccountGroup(nondet()),
        _ => TemplateError::VaultPolicyNotEligible(nondet()),
    };
    let (code, _) = error.code();
    cvlr_assert!(code == VERIFIER_ERROR_BASE + index as u32);
    cvlr_assert!(code < VERIFIER_ERROR_BASE + VERIFIER_ERROR_NAMES.len() as u32);
    cvlr_assert!(code >= RUNTIME_ERROR_BASE + RUNTIME_ERROR_NAMES.len() as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_ranges_match_counts_58_and_39() {
        assert_eq!(RUNTIME_ERROR_NAMES.len(), 58);
        assert_eq!(VERIFIER_ERROR_NAMES.len(), 39);
        assert_eq!(RUNTIME_ERROR_BASE + 57, 6057);
        assert_eq!(RUNTIME_ERROR_NAMES[57], "InvalidFeeTreasury");
        assert_eq!(VERIFIER_ERROR_BASE + 38, 6138);
        assert_eq!(
            TemplateError::VaultPolicyNotEligible(0x085B).code(),
            (6138, 0x085B)
        );
        rule_error_codes_round_trip();
        rule_runtime_error_codes_stay_in_range();
        rule_verifier_error_codes_are_distinct_and_in_range();
    }
}
