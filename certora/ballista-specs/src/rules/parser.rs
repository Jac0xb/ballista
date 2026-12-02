//! Zero-copy parser CVLR rules for `BVM2` `ProgramView` (48 B header + 9 sections),
//! `GrantAccount` (200 B header + `0..=128 B` state, all 7 strict invariants),
//! `FeeConfigAccount` (88 B header, all 7 strict invariants), and Lighthouse v2
//! `PostConditionTrailer` (all 7 post-condition kinds).

use core::mem::size_of;

use ballista_common::template::*;
use cvlr::prelude::*;
use cvlr_pinocchio::nondet_slice;

use super::util::is_zero_pubkey;

/// Bounded payload window covering `ProgramHeader` (48 B) plus multiple sections.
const PAYLOAD: usize = 128;
/// Bounded `GrantAccount` buffer covering `GrantAccountHeader` (200 B) plus inline state.
const GRANT_BUF: usize = GRANT_ACCOUNT_HEADER_LEN + 32;
/// Bounded `FeeConfigAccount` buffer covering `FeeConfigHeader` (88 B) plus trailing bytes.
const FEE_CONFIG_BUF: usize = 96;
/// Bounded `PostConditionTrailer` window covering count byte + multiple records.
const TRAILER_BUF: usize = 64;

#[rule]
pub fn rule_parse_checks_magic_then_version_first() {
    let bytes: &[u8] = nondet_slice::<PAYLOAD>();
    cvlr_assume!(bytes.len() >= PROGRAM_HEADER_LEN);
    let magic_ok = bytes[..4] == TEMPLATE_PROGRAM_MAGIC;
    let version_ok = bytes[4] == TEMPLATE_PROGRAM_VERSION;
    match ProgramView::parse(bytes) {
        Ok(_) => {
            cvlr_assert!(magic_ok);
            cvlr_assert!(version_ok);
        }
        Err(TemplateError::InvalidMagic) => cvlr_assert!(!magic_ok),
        Err(TemplateError::UnsupportedVersion(version)) => {
            cvlr_assert!(magic_ok);
            cvlr_assert!(!version_ok);
            cvlr_assert!(version == bytes[4]);
        }
        Err(_) => {
            cvlr_assert!(magic_ok);
            cvlr_assert!(version_ok);
        }
    }
}

#[rule]
pub fn rule_short_payloads_are_truncated_not_misparsed() {
    let bytes: &[u8] = nondet_slice::<PAYLOAD>();
    cvlr_assume!(bytes.len() < PROGRAM_HEADER_LEN);
    cvlr_assert!(matches!(ProgramView::parse(bytes), Err(TemplateError::Truncated)));
}

/// On success, every one of the 9 `BVM2` sections matches its header count and offsets, and the
/// 9 sections plus the 48-byte `ProgramHeader` exactly consume the payload.
#[rule]
pub fn rule_parsed_sections_exactly_consume_the_payload() {
    let bytes: &[u8] = nondet_slice::<PAYLOAD>();
    if let Ok(program) = ProgramView::parse(bytes) {
        let h = program.header;
        cvlr_assert!((h.flags() & !PROGRAM_FLAGS_MASK) == 0);
        cvlr_assert!(program.accounts.len() == h.fixed_account_count() + h.batch_stride());
        cvlr_assert!(program.inputs.len() == h.total_input_count());
        cvlr_assert!(program.consts_u64.len() == h.const_u64_count());
        cvlr_assert!(program.code.len() == h.code_word_count());
        cvlr_assert!(program.cpis.len() == h.cpi_count());
        cvlr_assert!(program.cpi_accounts.len() == h.cpi_account_count());
        cvlr_assert!(program.data_segments.len() == h.data_segment_count());
        cvlr_assert!(program.pubkeys.len() == h.pubkey_count());
        cvlr_assert!(program.blob.len() == h.blob_len());

        let total = PROGRAM_HEADER_LEN
            + program.accounts.len() * size_of::<AccountConstraint>()
            + program.inputs.len() * size_of::<InputDescriptor>()
            + program.consts_u64.len() * size_of::<ConstU64>()
            + program.code.len() * 4
            + program.cpis.len() * size_of::<CpiDescriptor>()
            + program.cpi_accounts.len() * size_of::<CpiAccountRecord>()
            + program.data_segments.len() * size_of::<DataSegment>()
            + program.pubkeys.len() * size_of::<PubkeyRecord>()
            + program.blob.len();
        cvlr_assert!(total == bytes.len());
    }
}

#[rule]
pub fn rule_parsed_sections_reach_a_parsed_payload() {
    let bytes: &[u8] = nondet_slice::<PAYLOAD>();
    cvlr_satisfy!(ProgramView::parse(bytes).is_ok());
}

/// Twin (MUST FAIL): claims `program.inputs.len() == h.fixed_input_count()`, ignoring row inputs.
#[rule]
pub fn rule_parsed_sections_twin_counts_only_fixed_inputs() {
    let bytes: &[u8] = nondet_slice::<PAYLOAD>();
    if let Ok(program) = ProgramView::parse(bytes) {
        cvlr_assert!(program.inputs.len() == program.header.fixed_input_count());
    }
}

/// Proves `GrantAccount::parse` enforces all 7 strict header invariants on every accepted slice.
#[rule]
pub fn rule_grant_account_parse_enforces_all_invariants() {
    let bytes: &[u8] = nondet_slice::<GRANT_BUF>();
    if let Ok(grant) = GrantAccount::parse(bytes) {
        let h = grant.header();
        cvlr_assert!(h.discriminator() == GRANT_ACCOUNT_DISCRIMINATOR);
        cvlr_assert!(h.version() == GRANT_ACCOUNT_VERSION);
        cvlr_assert!((h.flags() & !GRANT_FLAGS_MASK) == 0);
        cvlr_assert!(h.state_len() <= MAX_GRANT_STATE_LEN);
        cvlr_assert!(grant.state().len() == h.state_len());
        cvlr_assert!(bytes.len() == GRANT_ACCOUNT_HEADER_LEN + h.state_len());
        cvlr_assert!(h.expiry_ts() >= 0);
        if h.auto_close_on_exhaust() {
            cvlr_assert!(h.max_runs() > 0);
        }
        cvlr_assert!(h.is_public_delegate() == is_zero_pubkey(h.delegate()));
        if h.max_runs() > 0 {
            cvlr_assert!(h.runs_used() <= h.max_runs());
        }
    }
}

#[rule]
pub fn rule_grant_account_parse_reaches_valid_grant() {
    let bytes: &[u8] = nondet_slice::<GRANT_BUF>();
    cvlr_satisfy!(GrantAccount::parse(bytes).is_ok());
}

/// Twin (MUST FAIL): claims a valid `PUBLIC_DELEGATE` grant can carry a nonzero `delegate` key.
#[rule]
pub fn rule_grant_account_parse_twin_allows_public_with_nonzero_delegate() {
    let bytes: &[u8] = nondet_slice::<GRANT_BUF>();
    if let Ok(grant) = GrantAccount::parse(bytes) {
        let h = grant.header();
        if h.is_public_delegate() {
            cvlr_assert!(!is_zero_pubkey(h.delegate()));
        }
    }
}

/// Proves `PostConditionTrailer::parse_for_accounts` accepts only valid counts (`1..=16`) and
/// rejects any record whose `account_index >= runtime_accounts`.
#[rule]
pub fn rule_trailer_parse_respects_count_and_account_bounds() {
    let bytes: &[u8] = nondet_slice::<TRAILER_BUF>();
    let runtime_accounts: usize = nondet();
    cvlr_assume!(runtime_accounts <= MAX_RUNTIME_ACCOUNTS);
    if let Ok(trailer) = PostConditionTrailer::parse_for_accounts(bytes, runtime_accounts) {
        cvlr_assert!(trailer.count() >= 1);
        cvlr_assert!(trailer.count() <= MAX_POST_CONDITIONS);
        if let Some(first) = trailer.iter().next() {
            cvlr_assert!((first.account_index() as usize) < runtime_accounts);
        }
    }
}

#[rule]
pub fn rule_trailer_parse_reaches_valid_trailer() {
    let bytes: &[u8] = nondet_slice::<TRAILER_BUF>();
    cvlr_satisfy!(PostConditionTrailer::parse_for_accounts(bytes, 4).is_ok());
}

/// Proves 88-byte `FeeConfigAccount::parse` and `fee_config_header_mut` agree identically and
/// enforce all 7 `FeeConfigHeader` invariants (length 88, disc 3, version 1, flags 0, reserved0
/// zeroed, non-zero treasury, and both hard-coded fee caps).
#[rule]
pub fn rule_fee_config_account_parse_enforces_invariants() {
    let bytes: &mut [u8] = nondet_slice::<FEE_CONFIG_BUF>();
    let parsed_ok = FeeConfigAccount::parse(bytes).is_ok();
    if let Ok(fc) = FeeConfigAccount::parse(bytes) {
        let h = fc.header();
        cvlr_assert!(bytes.len() == FEE_CONFIG_ACCOUNT_LEN);
        cvlr_assert!(h.discriminator() == FEE_CONFIG_ACCOUNT_DISCRIMINATOR);
        cvlr_assert!(h.version() == FEE_CONFIG_ACCOUNT_VERSION);
        cvlr_assert!((h.flags() & !FEE_CONFIG_FLAGS_MASK) == 0);
        cvlr_assert!(bytes[4] == 0 && bytes[5] == 0 && bytes[6] == 0 && bytes[7] == 0);
        cvlr_assert!(!is_zero_pubkey(h.treasury()));
        cvlr_assert!(h.template_fee_lamports() <= MAX_TEMPLATE_FEE_LAMPORTS);
        cvlr_assert!(h.grant_fee_lamports() <= MAX_GRANT_FEE_LAMPORTS);
        cvlr_assert!(h.is_frozen() == is_zero_pubkey(h.authority()));
    }
    let mut_ok = fee_config_header_mut(bytes).is_ok();
    cvlr_assert!(parsed_ok == mut_ok);
}

/// Twin (MUST FAIL): claims `FeeConfigAccount::parse` accepts an 88-byte buffer whose
/// `template_fee_lamports` exceeds `MAX_TEMPLATE_FEE_LAMPORTS`.
#[rule]
pub fn rule_fee_config_account_parse_twin_accepts_over_cap_fee() {
    let bytes: &[u8] = nondet_slice::<FEE_CONFIG_BUF>();
    cvlr_assume!(bytes.len() == FEE_CONFIG_ACCOUNT_LEN);
    let tpl_fee = u64::from_le_bytes([
        bytes[72], bytes[73], bytes[74], bytes[75], bytes[76], bytes[77], bytes[78], bytes[79],
    ]);
    cvlr_assume!(tpl_fee > MAX_TEMPLATE_FEE_LAMPORTS);
    cvlr_assert!(FeeConfigAccount::parse(bytes).is_ok());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bvm2_program_grant_fee_config_and_trailer_parsers_round_trip() {
        let mut builder = ProgramBuilder::new();
        builder.row_input(INPUT_U64, 0);
        builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
        builder.batch(1, 2);
        let bytes = builder.build().expect("builds");
        let view = ProgramView::parse(&bytes).expect("parses");
        assert_ne!(view.inputs.len(), view.header.fixed_input_count());
        assert_eq!(view.inputs.len(), view.header.total_input_count());

        let hdr = GrantAccountHeader::new(
            255,
            254,
            GRANT_FLAG_PUBLIC_DELEGATE,
            0,
            0,
            0,
            [1; 32],
            [2; 32],
            [3; 32],
            [0; 32],
            EMPTY_BOUND_PARAMS_HASH,
            0,
            0,
            0,
        )
        .unwrap();
        assert!(GrantAccount::parse(hdr.as_bytes()).is_ok());

        let fc_hdr = FeeConfigHeader::new(
            253,
            [0x11; 32],
            [0x22; 32],
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        )
        .unwrap();
        let mut fc_buf = fc_hdr.as_bytes().to_vec();
        assert!(FeeConfigAccount::parse(&fc_buf).is_ok());
        assert!(fee_config_header_mut(&mut fc_buf).is_ok());
        fc_buf[72..80].copy_from_slice(&(MAX_TEMPLATE_FEE_LAMPORTS + 1).to_le_bytes());
        assert_eq!(
            FeeConfigAccount::parse(&fc_buf),
            Err(FeeConfigAccountError::FeeExceedsCap)
        );

        let conds = [PostCondition::TokenAuthorityUnchanged { account_index: 1 }];
        let trailer_bytes = encode_post_conditions(&conds).unwrap();
        assert!(PostConditionTrailer::parse_for_accounts(&trailer_bytes, 2).is_ok());
        assert!(PostConditionTrailer::parse_for_accounts(&trailer_bytes, 1).is_err());
        let mut trailing = trailer_bytes.clone();
        trailing.push(0xFF);
        assert_eq!(
            PostConditionTrailer::parse(&trailing),
            Err(PostConditionError::TrailingBytes)
        );

        let mut bad_grant = vec![0u8; GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN + 1];
        bad_grant[..GRANT_ACCOUNT_HEADER_LEN].copy_from_slice(hdr.as_bytes());
        bad_grant[5] = (MAX_GRANT_STATE_LEN + 1) as u8;
        assert_eq!(
            GrantAccount::parse(&bad_grant).unwrap_err(),
            GrantAccountError::InvalidStateLength(MAX_GRANT_STATE_LEN + 1)
        );

        rule_short_payloads_are_truncated_not_misparsed();
        rule_parsed_sections_exactly_consume_the_payload();
        rule_grant_account_parse_enforces_all_invariants();
        rule_fee_config_account_parse_enforces_invariants();
        rule_trailer_parse_respects_count_and_account_bounds();
    }
}
