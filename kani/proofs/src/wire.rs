//! BVM2 wire-format and instruction-parser Kani harnesses (`ProgramView::parse`,
//! `ProgramView::parse_finalized`, `BallistaInstruction::parse` across all 16 variants `0..=15`,
//! and `B4`/`R3` word packers + fixed/row reference accessors).

use core::mem::size_of;

use ballista_common::instruction::*;
use ballista_common::template::*;

use crate::cover;
use crate::sym::{any, any_range};

const FAST_PARSE_BOUND: usize = 128;
const INSTRUCTION_BOUND: usize = 112;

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
    let bytes: [u8; FAST_PARSE_BOUND] = any();
    let len = any_range(0, FAST_PARSE_BOUND);
    let data = &bytes[..len];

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

/// Proves payloads exceeding `MAX_TEMPLATE_PAYLOAD_LEN` (10,240 B) are always refused with
/// `TemplateError::PayloadTooLarge(len)`.
#[cfg_attr(kani, kani::proof)]
pub fn proof_program_view_parse_refuses_over_cap() {
    let bytes = [0u8; MAX_TEMPLATE_PAYLOAD_LEN + 8];
    let len = any_range(MAX_TEMPLATE_PAYLOAD_LEN + 1, bytes.len());
    assert_eq!(
        ProgramView::parse(&bytes[..len]).err(),
        Some(TemplateError::PayloadTooLarge(len))
    );
    cover!(len == MAX_TEMPLATE_PAYLOAD_LEN + 1, "one byte past cap refused");
}

/// Proves `ProgramView::parse_finalized` accepts every payload accepted by `ProgramView::parse`
/// with pointer-identical slices across all 9 `BVM2` sections, and never produces out-of-bounds
/// or overlapping slices on any input.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(5))]
pub fn proof_parse_finalized_agrees_with_parse() {
    let bytes: [u8; FAST_PARSE_BOUND] = any();
    let len = any_range(0, FAST_PARSE_BOUND);
    let data = &bytes[..len];

    let full = ProgramView::parse(data);
    let fast = ProgramView::parse_finalized(data);
    assert!(full.is_err() || fast.is_some());

    if let (Ok(full_view), Some(fast_view)) = (&full, &fast) {
        assert_same_view(full_view, fast_view);
        cover!(full_view.code.len() > 0, "parse and parse_finalized agree on BVM2 program");
    }
    if let Some(fast_view) = &fast {
        let base = data.as_ptr();
        let h = fast_view.header;
        assert!(core::ptr::eq(fast_view.accounts.as_ptr() as *const u8, base.wrapping_add(PROGRAM_HEADER_LEN)));
        assert!(core::ptr::eq(fast_view.blob.as_ptr(), base.wrapping_add(h.off_blob())));
        assert_eq!(h.off_blob() + fast_view.blob.len(), data.len());
    }
}

/// Proves `BallistaInstruction::parse` never panics across all 16 instruction variants (`0..=15`,
/// including `CreateGrant`, `RevokeGrant`, `CloseGrant`, `RunAsGrant`, `VaultOwnerInvoke`,
/// `InitFeeConfig`, and `UpdateFeeConfig`), enforces exact 82-byte framing and flag masking on
/// fee-config instructions, rejects unknown discriminators `>= 16`, and re-encodes every accepted
/// instruction identically.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(113))]
pub fn proof_ballista_instruction_parse_exact_layout_all_16_variants() {
    let bytes: [u8; INSTRUCTION_BOUND] = any();
    let len = any_range(0, INSTRUCTION_BOUND);
    let data = &bytes[..len];

    let Ok(ix) = BallistaInstruction::parse(data) else {
        if !data.is_empty() && data[0] > IX_UPDATE_FEE_CONFIG {
            assert_eq!(
                BallistaInstruction::parse(data),
                Err(InstructionError::UnknownDiscriminator(data[0]))
            );
        } else if !data.is_empty()
            && (data[0] == IX_INIT_FEE_CONFIG || data[0] == IX_UPDATE_FEE_CONFIG)
        {
            let expected_len = 1 + FEE_CONFIG_IX_HEADER_LEN;
            if data.len() < expected_len {
                assert_eq!(
                    BallistaInstruction::parse(data),
                    Err(InstructionError::Truncated)
                );
            } else if data.len() > expected_len {
                assert_eq!(
                    BallistaInstruction::parse(data),
                    Err(InstructionError::TrailingBytes)
                );
            } else {
                assert_ne!(data[1] & !FEE_UPDATE_FLAGS_MASK, 0);
                assert_eq!(
                    BallistaInstruction::parse(data),
                    Err(InstructionError::InvalidFlags(data[1]))
                );
            }
        }
        cover!(
            !data.is_empty() && data[0] > IX_UPDATE_FEE_CONFIG,
            "unknown disc refused"
        );
        return;
    };

    let mut encoded = [0u8; INSTRUCTION_BOUND];
    let mut at = 0usize;
    let mut put = |part: &[u8]| {
        encoded[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    };

    match ix {
        BallistaInstruction::CreateTemplate {
            template_id,
            flags,
            payload_hash,
            payload,
        } => {
            assert_eq!(flags & !TEMPLATE_FLAGS_MASK, 0);
            assert!(!payload.is_empty());
            put(&[IX_CREATE_TEMPLATE]);
            put(&template_id.to_le_bytes());
            put(&[flags]);
            put(payload_hash);
            put(payload);
        }
        BallistaInstruction::BeginTemplate {
            template_id,
            flags,
            payload_len,
            payload_hash,
        } => {
            assert_eq!(flags & !TEMPLATE_FLAGS_MASK, 0);
            assert!((1..=MAX_TEMPLATE_PAYLOAD_LEN).contains(&payload_len));
            put(&[IX_BEGIN_TEMPLATE]);
            put(&template_id.to_le_bytes());
            put(&[flags]);
            put(&(payload_len as u32).to_le_bytes());
            put(payload_hash);
        }
        BallistaInstruction::WriteTemplateChunk { offset, bytes } => {
            assert!(!bytes.is_empty());
            put(&[IX_WRITE_TEMPLATE_CHUNK]);
            put(&(offset as u32).to_le_bytes());
            put(bytes);
        }
        BallistaInstruction::FinalizeTemplate => put(&[IX_FINALIZE_TEMPLATE]),
        BallistaInstruction::CancelTemplate => put(&[IX_CANCEL_TEMPLATE]),
        BallistaInstruction::CloseTemplate => put(&[IX_CLOSE_TEMPLATE]),
        BallistaInstruction::Run {
            run_flags,
            run_data,
        } => {
            assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
            put(&[IX_RUN, run_flags.raw()]);
            put(run_data);
        }
        BallistaInstruction::RunChecked {
            run_flags,
            expected_payload_hash,
            required_cap_flags,
            run_data,
        } => {
            assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
            put(&[IX_RUN_CHECKED, run_flags.raw()]);
            put(expected_payload_hash);
            put(&required_cap_flags.to_le_bytes());
            put(run_data);
        }
        BallistaInstruction::RunInline {
            run_flags,
            program_bytes,
            run_data,
        } => {
            assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
            assert!(!program_bytes.is_empty());
            put(&[IX_RUN_INLINE, run_flags.raw()]);
            put(&(program_bytes.len() as u16).to_le_bytes());
            put(program_bytes);
            put(run_data);
        }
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
            assert_eq!(flags & !GRANT_CREATE_FLAGS_MASK, 0);
            assert!((state_len as usize) <= MAX_GRANT_STATE_LEN);
            assert!(initial_state.is_empty() || initial_state.len() == state_len as usize);
            put(&[IX_CREATE_GRANT]);
            put(&salt.to_le_bytes());
            put(&grant_id.to_le_bytes());
            put(&[flags, state_len]);
            put(&max_runs.to_le_bytes());
            put(&expiry_ts.to_le_bytes());
            put(&ready_slot.to_le_bytes());
            put(delegate);
            put(bound_params_hash);
            put(initial_state);
            cover!(true, "CreateGrant parsed");
        }
        BallistaInstruction::RevokeGrant => {
            put(&[IX_REVOKE_GRANT]);
            cover!(true, "RevokeGrant parsed");
        }
        BallistaInstruction::CloseGrant => {
            put(&[IX_CLOSE_GRANT]);
            cover!(true, "CloseGrant parsed");
        }
        BallistaInstruction::RunAsGrant {
            run_flags,
            bound_params,
            run_data,
        } => {
            assert_eq!(run_flags.raw() & !RUN_FLAGS_MASK, 0);
            assert!(bound_params.len() <= MAX_BOUND_PARAMS_BYTES);
            put(&[IX_RUN_AS_GRANT, run_flags.raw()]);
            put(&(bound_params.len() as u16).to_le_bytes());
            put(bound_params);
            put(run_data);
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
            assert_eq!(flags & !VAULT_OWNER_INVOKE_FLAGS_MASK, 0);
            assert_eq!(
                explicit_masks.is_some(),
                (flags & VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS) != 0
            );
            put(&[IX_VAULT_OWNER_INVOKE]);
            put(policy_template);
            put(&salt.to_le_bytes());
            put(&[vault_bump, flags]);
            if let Some((w_mask, s_mask)) = explicit_masks {
                put(&w_mask.to_le_bytes());
                put(&s_mask.to_le_bytes());
            }
            put(cpi_data);
            cover!(explicit_masks.is_some(), "VaultOwnerInvoke with explicit masks parsed");
        }
        BallistaInstruction::InitFeeConfig {
            flags,
            authority,
            treasury,
            template_fee_lamports,
            grant_fee_lamports,
        } => {
            assert_eq!(data.len(), 1 + FEE_CONFIG_IX_HEADER_LEN);
            assert_eq!(flags & !FEE_UPDATE_FLAGS_MASK, 0);
            put(&[IX_INIT_FEE_CONFIG, flags]);
            put(authority);
            put(treasury);
            put(&template_fee_lamports.to_le_bytes());
            put(&grant_fee_lamports.to_le_bytes());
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
            assert_eq!(flags & !FEE_UPDATE_FLAGS_MASK, 0);
            put(&[IX_UPDATE_FEE_CONFIG, flags]);
            put(new_authority);
            put(new_treasury);
            put(&template_fee_lamports.to_le_bytes());
            put(&grant_fee_lamports.to_le_bytes());
            cover!(true, "UpdateFeeConfig parsed");
        }
    }

    assert_eq!(at, data.len());
    assert_eq!(&encoded[..at], data);
}

/// Proves `pack_b4`/`unpack_b4`, `pack_r3`/`unpack_r3`, `encode_error`/`decode_error`, and
/// `ProgramView::account_constraint` / `input_descriptor` round-trip and never panic.
#[cfg_attr(kani, kani::proof)]
#[cfg_attr(kani, kani::unwind(9))]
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
            3_000,
            proof_ballista_instruction_parse_exact_layout_all_16_variants,
        );
    }

    #[test]
    fn mirror_word_packers_and_reference_accessors() {
        run_many(0xC005, 2_000, proof_word_packers_and_reference_accessors);
    }
}
