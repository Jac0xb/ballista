//! BVM2 wire-format and instruction-parser Kani harnesses (`ProgramView::parse`,
//! `ProgramView::parse_finalized`, `BallistaInstruction::parse` across all 16 variants `0..=15`,
//! and `B4`/`R3` word packers + fixed/row reference accessors).

use core::mem::size_of;

use ballista_common::instruction::*;
use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_range};

const FAST_PARSE_BOUND: usize = 72;
const INSTRUCTION_BOUND_0_TO_8: usize = 48;
const INSTRUCTION_BOUND_9_TO_15: usize = 95;

fn assert_sections_tile(data: &[u8], program: &ProgramView<'_>) {
    let header = program.header;
    let base = data.as_ptr();
    assert!(core::ptr::eq(header as *const ProgramHeader as *const u8, base));
    let mut at = PROGRAM_HEADER_LEN;

    macro_rules! check_section {
        ($slice:expr, $expected_off:expr, $count:expr, $record:ty) => {{
            assert_eq!(at, $expected_off);
            assert_eq!($slice.len(), $count);
            assert!(core::ptr::eq($slice.as_ptr() as *const u8, base.wrapping_add(at)));
            at += $slice.len() * size_of::<$record>();
        }};
    }

    check_section!(
        program.accounts,
        PROGRAM_HEADER_LEN,
        header.fixed_account_count() + header.batch_stride(),
        AccountConstraint
    );
    check_section!(
        program.inputs,
        header.off_inputs(),
        header.total_input_count(),
        InputDescriptor
    );
    check_section!(
        program.consts_u64,
        header.off_consts(),
        header.const_u64_count(),
        ConstU64
    );
    check_section!(
        program.code,
        header.off_code(),
        header.code_word_count(),
        [u8; 4]
    );
    check_section!(program.cpis, header.off_cpis(), header.cpi_count(), CpiDescriptor);
    check_section!(
        program.cpi_accounts,
        header.off_cpi_accounts(),
        header.cpi_account_count(),
        CpiAccountRecord
    );
    check_section!(
        program.data_segments,
        header.off_segments(),
        header.data_segment_count(),
        DataSegment
    );
    check_section!(
        program.pubkeys,
        header.off_pubkeys(),
        header.pubkey_count(),
        PubkeyRecord
    );
    check_section!(program.blob, header.off_blob(), header.blob_len(), u8);
    assert_eq!(at, data.len());
}

fn assert_same_view(a: &ProgramView<'_>, b: &ProgramView<'_>) {
    assert!(core::ptr::eq(a.header, b.header));
    assert!(core::ptr::eq(a.accounts, b.accounts));
    assert!(core::ptr::eq(a.inputs, b.inputs));
    assert!(core::ptr::eq(a.consts_u64, b.consts_u64));
    assert!(core::ptr::eq(a.code, b.code));
    assert!(core::ptr::eq(a.cpis, b.cpis));
    assert!(core::ptr::eq(a.cpi_accounts, b.cpi_accounts));
    assert!(core::ptr::eq(a.data_segments, b.data_segments));
    assert!(core::ptr::eq(a.pubkeys, b.pubkeys));
    assert!(core::ptr::eq(a.blob, b.blob));
}

/// Proves `ProgramView::parse` never panics, prioritizes `Truncated > InvalidMagic >
/// UnsupportedVersion`, rejects nonzero reserved flag bits, and tiles all 9 `BVM2` sections
/// back-to-back from byte 48 (`PROGRAM_HEADER_LEN`) to `data.len()`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_program_view_parse_no_panic_and_sections_tile() {
    #[inline(always)]
    fn check_parse(data: &[u8]) {
        let short = data.len() < PROGRAM_HEADER_LEN;
        let magic_ok = !short && data[..4] == TEMPLATE_PROGRAM_MAGIC;
        let version_ok = !short && data[4] == TEMPLATE_PROGRAM_VERSION;

        match ProgramView::parse(data) {
            Ok(program) => {
                assert!(magic_ok && version_ok);
                assert_eq!(program.header.flags() & !PROGRAM_FLAGS_MASK, 0);
                assert_sections_tile(data, &program);
                cover!(!program.code.is_empty(), "non-empty BVM2 code section parses");
                cover!(!program.blob.is_empty(), "non-empty BVM2 blob parses");
            }
            Err(error) => {
                if short {
                    assert_eq!(error, TemplateError::Truncated);
                } else if !magic_ok {
                    assert_eq!(error, TemplateError::InvalidMagic);
                } else if !version_ok {
                    assert_eq!(error, TemplateError::UnsupportedVersion(data[4]));
                } else {
                    assert!(matches!(
                        error,
                        TemplateError::InvalidReservedBytes
                            | TemplateError::CountOverflow
                            | TemplateError::Truncated
                            | TemplateError::SectionLengthMismatch
                    ));
                }
                cover!(error == TemplateError::SectionLengthMismatch, "mismatched offsets refused");
            }
        }
    }

    let bytes: [u8; FAST_PARSE_BOUND] = any();
    let data: &[u8] = match any_range(0, 7) {
        0 => &bytes[..0],
        1 => &bytes[..4],
        2 => &bytes[..47],
        3 => &bytes[..48],
        4 => &bytes[..52],
        5 => &bytes[..56],
        6 => &bytes[..64],
        _ => &bytes[..72],
    };
    check_parse(data);
}

/// Proves payloads exceeding `MAX_TEMPLATE_PAYLOAD_LEN` (10,240 B) are always refused with
/// `TemplateError::PayloadTooLarge(len)`.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_program_view_parse_refuses_over_cap() {
    let bytes = [0u8; MAX_TEMPLATE_PAYLOAD_LEN + 8];
    let over = any_range(1, 8);
    let (len, err) = match over {
        1 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 1,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 1]).err(),
        ),
        2 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 2,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 2]).err(),
        ),
        3 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 3,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 3]).err(),
        ),
        4 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 4,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 4]).err(),
        ),
        5 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 5,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 5]).err(),
        ),
        6 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 6,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 6]).err(),
        ),
        7 => (
            MAX_TEMPLATE_PAYLOAD_LEN + 7,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 7]).err(),
        ),
        _ => (
            MAX_TEMPLATE_PAYLOAD_LEN + 8,
            ProgramView::parse(&bytes[..MAX_TEMPLATE_PAYLOAD_LEN + 8]).err(),
        ),
    };
    assert_eq!(err, Some(TemplateError::PayloadTooLarge(len)));
    cover!(len == MAX_TEMPLATE_PAYLOAD_LEN + 1, "one byte past cap refused");
}

/// Proves `ProgramView::parse_finalized` accepts every payload accepted by `ProgramView::parse`
/// with pointer-identical slices across all 9 `BVM2` sections, and never produces out-of-bounds
/// or overlapping slices on any input.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_parse_finalized_agrees_with_parse() {
    #[inline(always)]
    fn check_finalized(data: &[u8]) {
        let full = ProgramView::parse(data);
        let fast = ProgramView::parse_finalized(data);
        assert!(full.is_err() || fast.is_some());

        if let (Ok(full_view), Some(fast_view)) = (&full, &fast) {
            assert_same_view(full_view, fast_view);
            cover!(!full_view.code.is_empty(), "parse and parse_finalized agree on BVM2 program");
        }
        if let Some(fast_view) = &fast {
            let base = data.as_ptr();
            let h = fast_view.header;
            assert!(core::ptr::eq(
                fast_view.accounts.as_ptr() as *const u8,
                base.wrapping_add(PROGRAM_HEADER_LEN)
            ));
            assert!(core::ptr::eq(fast_view.blob.as_ptr(), base.wrapping_add(h.off_blob())));
            assert_eq!(h.off_blob() + fast_view.blob.len(), data.len());
        }
    }

    let bytes: [u8; FAST_PARSE_BOUND] = any();
    let data: &[u8] = match any_range(0, 5) {
        0 => &bytes[..0],
        1 => &bytes[..47],
        2 => &bytes[..48],
        3 => &bytes[..56],
        4 => &bytes[..64],
        _ => &bytes[..72],
    };
    check_finalized(data);
}

/// Proves `BallistaInstruction::parse` never panics across template & run variants (`0..=8`) plus
/// empty buffers and unknown discriminators (`>= 16`), enforces all flag/length invariants, and
/// zero-copy frames every field at its exact canonical byte offset.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_ballista_instruction_parse_exact_layout_variants_0_to_8() {
    #[inline(always)]
    fn check_ix_0_to_8(data: &[u8]) {
        if !data.is_empty() && (IX_CREATE_GRANT..=IX_UPDATE_FEE_CONFIG).contains(&data[0]) {
            return;
        }

        let ix = match BallistaInstruction::parse(data) {
            Ok(ix) => ix,
            Err(err) => {
                if data.is_empty() {
                    assert_eq!(err, InstructionError::Truncated);
                } else if data[0] > IX_UPDATE_FEE_CONFIG {
                    assert_eq!(err, InstructionError::UnknownDiscriminator(data[0]));
                }
                cover!(
                    !data.is_empty() && data[0] > IX_UPDATE_FEE_CONFIG,
                    "unknown disc refused"
                );
                return;
            }
        };

        let base = data.as_ptr();
        match ix {
            BallistaInstruction::CreateTemplate {
                template_id,
                flags,
                payload_hash,
                payload,
            } => {
                assert_eq!(data[0], IX_CREATE_TEMPLATE);
                assert_eq!(u16::from_le_bytes([data[1], data[2]]), template_id);
                assert_eq!(data[3], flags);
                assert_eq!(flags & !TEMPLATE_FLAGS_MASK, 0);
                assert!(core::ptr::eq(payload_hash.as_ptr(), base.wrapping_add(4)));
                assert!(core::ptr::eq(payload.as_ptr(), base.wrapping_add(36)));
                assert!(!payload.is_empty());
                assert_eq!(36 + payload.len(), data.len());
                cover!(true, "CreateTemplate parsed");
            }
            BallistaInstruction::BeginTemplate {
                template_id,
                flags,
                payload_len,
                payload_hash,
            } => {
                assert_eq!(data.len(), 40);
                assert_eq!(data[0], IX_BEGIN_TEMPLATE);
                assert_eq!(u16::from_le_bytes([data[1], data[2]]), template_id);
                assert_eq!(data[3], flags);
                assert_eq!(flags & !TEMPLATE_FLAGS_MASK, 0);
                assert_eq!(
                    u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize,
                    payload_len
                );
                assert!((1..=MAX_TEMPLATE_PAYLOAD_LEN).contains(&payload_len));
                assert!(core::ptr::eq(payload_hash.as_ptr(), base.wrapping_add(8)));
                cover!(true, "BeginTemplate parsed");
            }
            BallistaInstruction::WriteTemplateChunk { offset, bytes } => {
                assert_eq!(data[0], IX_WRITE_TEMPLATE_CHUNK);
                assert_eq!(
                    u32::from_le_bytes([data[1], data[2], data[3], data[4]]) as usize,
                    offset
                );
                assert!(!bytes.is_empty());
                assert!(core::ptr::eq(bytes.as_ptr(), base.wrapping_add(5)));
                assert_eq!(5 + bytes.len(), data.len());
                cover!(true, "WriteTemplateChunk parsed");
            }
            BallistaInstruction::FinalizeTemplate => {
                assert_eq!(data.len(), 1);
                assert_eq!(data[0], IX_FINALIZE_TEMPLATE);
            }
            BallistaInstruction::CancelTemplate => {
                assert_eq!(data.len(), 1);
                assert_eq!(data[0], IX_CANCEL_TEMPLATE);
            }
            BallistaInstruction::CloseTemplate => {
                assert_eq!(data.len(), 1);
                assert_eq!(data[0], IX_CLOSE_TEMPLATE);
            }
            BallistaInstruction::Run {
                run_flags,
                run_data,
            } => {
                assert_eq!(data[0], IX_RUN);
                assert_eq!(data[1], run_flags.raw());
                assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
                assert!(core::ptr::eq(run_data.as_ptr(), base.wrapping_add(2)));
                assert_eq!(2 + run_data.len(), data.len());
                cover!(true, "Run parsed");
            }
            BallistaInstruction::RunChecked {
                run_flags,
                expected_payload_hash,
                required_cap_flags,
                run_data,
            } => {
                assert_eq!(data[0], IX_RUN_CHECKED);
                assert_eq!(data[1], run_flags.raw());
                assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
                assert!(core::ptr::eq(
                    expected_payload_hash.as_ptr(),
                    base.wrapping_add(2)
                ));
                assert_eq!(
                    u32::from_le_bytes([data[34], data[35], data[36], data[37]]),
                    required_cap_flags
                );
                assert!(core::ptr::eq(run_data.as_ptr(), base.wrapping_add(38)));
                assert_eq!(38 + run_data.len(), data.len());
                cover!(true, "RunChecked parsed");
            }
            BallistaInstruction::RunInline {
                run_flags,
                program_bytes,
                run_data,
            } => {
                assert_eq!(data[0], IX_RUN_INLINE);
                assert_eq!(data[1], run_flags.raw());
                assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
                assert!(!program_bytes.is_empty());
                assert_eq!(
                    u16::from_le_bytes([data[2], data[3]]) as usize,
                    program_bytes.len()
                );
                assert!(core::ptr::eq(program_bytes.as_ptr(), base.wrapping_add(4)));
                assert!(core::ptr::eq(
                    run_data.as_ptr(),
                    base.wrapping_add(4 + program_bytes.len())
                ));
                assert_eq!(4 + program_bytes.len() + run_data.len(), data.len());
                cover!(true, "RunInline parsed");
            }
            _ => unreachable!("discriminators 9..=15 filtered above"),
        }
    }

    let bytes: [u8; INSTRUCTION_BOUND_0_TO_8] = any();
    let data: &[u8] = match any_range(0, 13) {
        0 => &bytes[..0],
        1 => &bytes[..1],
        2 => &bytes[..2],
        3 => &bytes[..3],
        4 => &bytes[..4],
        5 => &bytes[..5],
        6 => &bytes[..6],
        7 => &bytes[..36],
        8 => &bytes[..37],
        9 => &bytes[..38],
        10 => &bytes[..39],
        11 => &bytes[..40],
        12 => &bytes[..41],
        _ => &bytes[..48],
    };
    check_ix_0_to_8(data);
}

/// Proves `BallistaInstruction::parse` never panics across grant, vault, and fee-config variants
/// (`9..=15`: `CreateGrant`, `RevokeGrant`, `CloseGrant`, `RunAsGrant`, `VaultOwnerInvoke`,
/// `InitFeeConfig`, `UpdateFeeConfig`), enforces exact 82-byte framing and flag masking on
/// fee-config instructions, and zero-copy frames every field at its exact canonical byte offset.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_ballista_instruction_parse_exact_layout_variants_9_to_15() {
    #[inline(always)]
    fn check_ix_9_to_15(data: &[u8]) {
        let ix = match BallistaInstruction::parse(data) {
            Ok(ix) => ix,
            Err(err) => {
                if data[0] == IX_INIT_FEE_CONFIG || data[0] == IX_UPDATE_FEE_CONFIG {
                    let expected_len = 1 + FEE_CONFIG_IX_HEADER_LEN;
                    if data.len() < expected_len {
                        assert_eq!(err, InstructionError::Truncated);
                    } else if data.len() > expected_len {
                        assert_eq!(err, InstructionError::TrailingBytes);
                    } else {
                        assert_ne!(data[1] & !FEE_UPDATE_FLAGS_MASK, 0);
                        assert_eq!(err, InstructionError::InvalidFlags(data[1]));
                    }
                }
                return;
            }
        };

        let base = data.as_ptr();
        match ix {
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
            } => {
                assert_eq!(data[0], IX_CREATE_GRANT);
                assert_eq!(u16::from_le_bytes([data[1], data[2]]), salt);
                assert_eq!(u16::from_le_bytes([data[3], data[4]]), grant_id);
                assert_eq!(data[5], flags);
                assert_eq!(flags & !GRANT_CREATE_FLAGS_MASK, 0);
                assert_eq!(data[6], state_len);
                assert!((state_len as usize) <= MAX_GRANT_STATE_LEN);
                assert_eq!(
                    u32::from_le_bytes([data[7], data[8], data[9], data[10]]),
                    max_runs
                );
                assert_eq!(
                    i64::from_le_bytes([
                        data[11], data[12], data[13], data[14], data[15], data[16], data[17], data[18]
                    ]),
                    expiry_ts
                );
                assert_eq!(
                    u64::from_le_bytes([
                        data[19], data[20], data[21], data[22], data[23], data[24], data[25], data[26]
                    ]),
                    ready_slot
                );
                assert!(core::ptr::eq(delegate.as_ptr(), base.wrapping_add(27)));
                assert!(core::ptr::eq(
                    bound_params_hash.as_ptr(),
                    base.wrapping_add(59)
                ));
                assert!(core::ptr::eq(initial_state.as_ptr(), base.wrapping_add(91)));
                assert!(initial_state.is_empty() || initial_state.len() == state_len as usize);
                assert_eq!(91 + initial_state.len(), data.len());
                cover!(true, "CreateGrant parsed");
                cover!(!initial_state.is_empty(), "CreateGrant with initial_state parsed");
            }
            BallistaInstruction::RevokeGrant => {
                assert_eq!(data.len(), 1);
                assert_eq!(data[0], IX_REVOKE_GRANT);
                cover!(true, "RevokeGrant parsed");
            }
            BallistaInstruction::CloseGrant => {
                assert_eq!(data.len(), 1);
                assert_eq!(data[0], IX_CLOSE_GRANT);
                cover!(true, "CloseGrant parsed");
            }
            BallistaInstruction::RunAsGrant {
                run_flags,
                bound_params,
                run_data,
            } => {
                assert_eq!(data[0], IX_RUN_AS_GRANT);
                assert_eq!(data[1], run_flags.raw());
                assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
                assert!(bound_params.len() <= MAX_BOUND_PARAMS_BYTES);
                assert_eq!(
                    u16::from_le_bytes([data[2], data[3]]) as usize,
                    bound_params.len()
                );
                assert!(core::ptr::eq(bound_params.as_ptr(), base.wrapping_add(4)));
                assert!(core::ptr::eq(
                    run_data.as_ptr(),
                    base.wrapping_add(4 + bound_params.len())
                ));
                assert_eq!(4 + bound_params.len() + run_data.len(), data.len());
                cover!(true, "RunAsGrant parsed");
            }
            BallistaInstruction::VaultOwnerInvoke {
                policy_template,
                salt,
                vault_bump,
                flags,
                explicit_masks,
                cpi_data,
            } => {
                assert_eq!(data[0], IX_VAULT_OWNER_INVOKE);
                assert!(core::ptr::eq(policy_template.as_ptr(), base.wrapping_add(1)));
                assert_eq!(u16::from_le_bytes([data[33], data[34]]), salt);
                assert_eq!(data[35], vault_bump);
                assert_eq!(data[36], flags);
                assert_eq!(flags & !VAULT_OWNER_INVOKE_FLAGS_MASK, 0);
                assert_eq!(
                    explicit_masks.is_some(),
                    (flags & VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS) != 0
                );
                if let Some((w_mask, s_mask)) = explicit_masks {
                    assert_eq!(
                        u64::from_le_bytes([
                            data[37], data[38], data[39], data[40], data[41], data[42], data[43],
                            data[44]
                        ]),
                        w_mask
                    );
                    assert_eq!(
                        u64::from_le_bytes([
                            data[45], data[46], data[47], data[48], data[49], data[50], data[51],
                            data[52]
                        ]),
                        s_mask
                    );
                    assert!(core::ptr::eq(cpi_data.as_ptr(), base.wrapping_add(53)));
                    assert_eq!(53 + cpi_data.len(), data.len());
                } else {
                    assert!(core::ptr::eq(cpi_data.as_ptr(), base.wrapping_add(37)));
                    assert_eq!(37 + cpi_data.len(), data.len());
                }
                cover!(
                    explicit_masks.is_some(),
                    "VaultOwnerInvoke with explicit masks parsed"
                );
            }
            BallistaInstruction::InitFeeConfig {
                flags,
                authority,
                treasury,
                template_fee_lamports,
                grant_fee_lamports,
            } => {
                assert_eq!(data.len(), 1 + FEE_CONFIG_IX_HEADER_LEN);
                assert_eq!(data[0], IX_INIT_FEE_CONFIG);
                assert_eq!(data[1], flags);
                assert_eq!(flags & !FEE_UPDATE_FLAGS_MASK, 0);
                assert!(core::ptr::eq(authority.as_ptr(), base.wrapping_add(2)));
                assert!(core::ptr::eq(treasury.as_ptr(), base.wrapping_add(34)));
                assert_eq!(
                    u64::from_le_bytes([
                        data[66], data[67], data[68], data[69], data[70], data[71], data[72], data[73]
                    ]),
                    template_fee_lamports
                );
                assert_eq!(
                    u64::from_le_bytes([
                        data[74], data[75], data[76], data[77], data[78], data[79], data[80], data[81]
                    ]),
                    grant_fee_lamports
                );
                cover!(true, "InitFeeConfig parsed");
            }
            BallistaInstruction::UpdateFeeConfig {
                flags,
                new_authority,
                new_treasury,
                template_fee_lamports,
                grant_fee_lamports,
            } => {
                assert_eq!(data.len(), 1 + FEE_CONFIG_IX_HEADER_LEN);
                assert_eq!(data[0], IX_UPDATE_FEE_CONFIG);
                assert_eq!(data[1], flags);
                assert_eq!(flags & !FEE_UPDATE_FLAGS_MASK, 0);
                assert!(core::ptr::eq(new_authority.as_ptr(), base.wrapping_add(2)));
                assert!(core::ptr::eq(new_treasury.as_ptr(), base.wrapping_add(34)));
                assert_eq!(
                    u64::from_le_bytes([
                        data[66], data[67], data[68], data[69], data[70], data[71], data[72], data[73]
                    ]),
                    template_fee_lamports
                );
                assert_eq!(
                    u64::from_le_bytes([
                        data[74], data[75], data[76], data[77], data[78], data[79], data[80], data[81]
                    ]),
                    grant_fee_lamports
                );
                cover!(true, "UpdateFeeConfig parsed");
            }
            _ => unreachable!("discriminators 0..=8 filtered above"),
        }
    }

    let mut bytes: [u8; INSTRUCTION_BOUND_9_TO_15] = any();
    bytes[0] = any_range(IX_CREATE_GRANT as usize, IX_UPDATE_FEE_CONFIG as usize) as u8;
    let data: &[u8] = match any_range(0, 16) {
        0 => &bytes[..1],
        1 => &bytes[..2],
        2 => &bytes[..3],
        3 => &bytes[..4],
        4 => &bytes[..36],
        5 => &bytes[..37],
        6 => &bytes[..38],
        7 => &bytes[..52],
        8 => &bytes[..53],
        9 => &bytes[..54],
        10 => &bytes[..81],
        11 => &bytes[..82],
        12 => &bytes[..83],
        13 => &bytes[..90],
        14 => &bytes[..91],
        15 => &bytes[..92],
        _ => &bytes[..95],
    };
    check_ix_9_to_15(data);
}

/// Proves `pack_b4`/`unpack_b4`, `pack_r3`/`unpack_r3`, `encode_error`/`decode_error`, and
/// `ProgramView::account_constraint` / `input_descriptor` round-trip and never panic.
#[cfg_attr(kani, kani::proof)]
pub fn proof_word_packers_and_reference_accessors() {
    let op: u8 = any();
    let f1: u8 = any();
    let f2: u8 = any();
    let f3: u8 = any();
    assert_eq!(unpack_b4(pack_b4(op, f1, f2, f3)), (op, f1, f2, f3));

    let dst = any::<u8>() & 0x3F;
    let a = any::<u8>() & 0x3F;
    let b = any::<u8>() & 0x3F;
    let sub = any::<u8>() & 0x3F;
    assert_eq!(unpack_r3(pack_r3(op, dst, a, b, sub)), (op, dst, a, b, sub));

    let kind: u32 = any::<u16>() as u32;
    let ctx: u16 = any();
    assert_eq!(decode_error(encode_error(kind, ctx)), (kind, ctx));

    let fixed = any_range(0, 4) as u8;
    let stride = any_range(0, 4) as u8;
    let fixed_in = any_range(0, 4) as u8;
    let row_in = any_range(0, 4) as u8;
    let header = ProgramHeader::new(
        0, fixed, stride, 0, 0, fixed_in, row_in, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    )
    .expect("small header fits");
    let accounts = [AccountConstraint {
        flags: 0,
        address_index: NO_INDEX,
        owner_a_index: NO_INDEX,
        owner_b_index: NO_INDEX,
        min_data_len_le: [0; 4],
        disc_offset_le: [0; 2],
        disc_blob_offset_le: [0; 2],
        disc_len: 0,
        reserved: [0; 3],
    }; 8];
    let inputs = [InputDescriptor {
        input_type: INPUT_U64,
        reserved: 0,
        max_len_le: [0; 2],
    }; 8];
    let view = ProgramView {
        header: &header,
        accounts: &accounts[..(fixed as usize + stride as usize)],
        inputs: &inputs[..(fixed_in as usize + row_in as usize)],
        consts_u64: &[],
        code: &[],
        cpis: &[],
        cpi_accounts: &[],
        data_segments: &[],
        pubkeys: &[],
        blob: &[],
    };

    let reference: u8 = any();
    let in_row_loop: bool = any();
    let is_row = (reference & ITERATION_ACCOUNT_BIT) != 0;
    let off = (reference & !ITERATION_ACCOUNT_BIT) as usize;

    let exp_acct = if !is_row {
        (off < fixed as usize).then_some(off)
    } else if in_row_loop && off < stride as usize {
        Some(fixed as usize + off)
    } else {
        None
    };
    let got_acct = view.account_constraint(reference, in_row_loop);
    assert_eq!(got_acct.is_some(), exp_acct.is_some());
    if let (Some(found), Some(idx)) = (got_acct, exp_acct) {
        assert!(core::ptr::eq(found, &view.accounts[idx]));
    }

    let exp_in = if !is_row {
        (off < fixed_in as usize).then_some(off)
    } else if in_row_loop && off < row_in as usize {
        Some(fixed_in as usize + off)
    } else {
        None
    };
    let got_in = view.input_descriptor(reference, in_row_loop);
    assert_eq!(got_in.is_some(), exp_in.is_some());
    if let (Some(found), Some(idx)) = (got_in, exp_in) {
        assert!(core::ptr::eq(found, &view.inputs[idx]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sym;

    fn run_many(base_seed: u64, iters: u64, f: fn()) {
        for i in 0..iters {
            sym::seed(base_seed.wrapping_add(i));
            f();
        }
    }

    #[test]
    fn mirror_program_view_parse_and_finalized_agreement() {
        // Valid built BVM2 program exercises every section tiling check.
        let mut b = ProgramBuilder::new();
        let a0 = b.account(ACCOUNT_WRITABLE, None, None, 0);
        let i0 = b.input(INPUT_U64, 0);
        let r0 = b.load_input(i0);
        let ok = b.cmp64_imm(CMP_EQ, r0, 42);
        b.require(ok);
        let _ = a0;
        let valid = b.build().expect("builds");
        let full = ProgramView::parse(&valid).expect("parses");
        let fast = ProgramView::parse_finalized(&valid).expect("fast parses");
        assert_sections_tile(&valid, &full);
        assert_same_view(&full, &fast);

        run_many(0xC001, 2_000, proof_program_view_parse_no_panic_and_sections_tile);
        run_many(0xC002, 16, proof_program_view_parse_refuses_over_cap);
        run_many(0xC003, 2_000, proof_parse_finalized_agrees_with_parse);
    }

    #[test]
    fn mirror_instruction_parse_all_16_variants() {
        let hash = [0x42; 32];
        let delegate = [0x77; 32];
        let authority = [0x11; 32];
        let treasury = [0x22; 32];
        let init_fee = encode_init_fee_config(
            0,
            &authority,
            &treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        let init_fee_frozen = encode_init_fee_config(
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            &[0u8; 32],
            &treasury,
            0,
            0,
        );
        let update_fee = encode_update_fee_config(
            0,
            &authority,
            &treasury,
            MAX_TEMPLATE_FEE_LAMPORTS,
            MAX_GRANT_FEE_LAMPORTS,
        );
        let update_fee_freeze = encode_update_fee_config(
            FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
            &[0u8; 32],
            &treasury,
            DEFAULT_TEMPLATE_FEE_LAMPORTS,
            DEFAULT_GRANT_FEE_LAMPORTS,
        );
        assert_eq!(init_fee.len(), 82);
        assert_eq!(update_fee.len(), 82);

        let cases = [
            encode_create_template(1, TEMPLATE_FLAG_IMMUTABLE, &hash, &[1, 2, 3]),
            encode_begin_template(2, 0, 128, &hash),
            encode_write_template_chunk(4, &[9, 8]),
            encode_finalize_template(),
            encode_cancel_template(),
            encode_close_template(),
            encode_run(RunFlags::NONE, &[1, 2]),
            encode_run_checked(RunFlags::HAS_TRAILER, &hash, CAP_IMMUTABLE, &[3]),
            encode_run_inline(RunFlags::NONE, &[4, 5, 6], &[7]),
            encode_create_grant(
                1,
                2,
                GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
                4,
                1,
                1000,
                50,
                &delegate,
                &EMPTY_BOUND_PARAMS_HASH,
                &[1, 2, 3, 4],
            ),
            encode_revoke_grant(),
            encode_close_grant(),
            encode_run_as_grant(RunFlags::HAS_TRAILER, &[10, 20], &[30, 40]),
            encode_vault_owner_invoke(&hash, 3, 254, Some((0x03, 0x01)), &[0xAA, 0xBB]),
            encode_vault_owner_invoke(&hash, 3, 254, None, &[0xCC]),
            init_fee.clone(),
            init_fee_frozen,
            update_fee.clone(),
            update_fee_freeze,
        ];
        for bytes in &cases {
            assert!(BallistaInstruction::parse(bytes).is_ok());
        }

        // Exact 82-byte framing, flag masking, and discriminator boundary (> 15).
        for base in [&init_fee, &update_fee] {
            assert_eq!(
                BallistaInstruction::parse(&base[..81]),
                Err(InstructionError::Truncated)
            );
            let mut extra = base.clone();
            extra.push(0);
            assert_eq!(
                BallistaInstruction::parse(&extra),
                Err(InstructionError::TrailingBytes)
            );
            let mut bad_flags = base.clone();
            bad_flags[1] = 0x02;
            assert_eq!(
                BallistaInstruction::parse(&bad_flags),
                Err(InstructionError::InvalidFlags(0x02))
            );
        }
        assert_eq!(
            BallistaInstruction::parse(&[16]),
            Err(InstructionError::UnknownDiscriminator(16))
        );
        assert_eq!(
            BallistaInstruction::parse(&[255]),
            Err(InstructionError::UnknownDiscriminator(255))
        );

        run_many(
            0xC004,
            2_500,
            proof_ballista_instruction_parse_exact_layout_variants_0_to_8,
        );
        run_many(
            0xC014,
            2_500,
            proof_ballista_instruction_parse_exact_layout_variants_9_to_15,
        );
    }

    #[test]
    fn mirror_word_packers_and_reference_accessors() {
        run_many(0xC005, 2_000, proof_word_packers_and_reference_accessors);
    }
}
