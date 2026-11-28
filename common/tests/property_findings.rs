//! Safety-property tests for `BVM2` + Lighthouse v2 verification, loop partitioning, typed branch
//! joins, capability manifest computation, and canonical encoding.

use ballista_common::template::{
    pack_b4, ProgramBuilder, ProgramView, Segment, TemplateError, ACCOUNT_DYNAMIC_WRITABLE,
    ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE,
    ALU64_ADD_U64, BALLISTA_PROGRAM_ADDRESS, BANK_BYTES, BANK_W64, CAP_ALL_PROGRAMS_PINNED,
    CAP_ALL_READS_DISCRIMINATED, CAP_ALL_READS_PINNED, CAP_FORWARDS_UNSCANNED_GROUP,
    CAP_IMMUTABLE, CAP_NO_CLOCK, CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY,
    CAP_NO_UNSCANNED_GROUPS, CAP_USES_CLOCK, CAP_USES_EMIT, CAP_USES_INTROSPECTION,
    CAP_USES_RETURN_DATA, CLOCK_SLOT, CMP_GT, DATA_REG_U64, GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
    INPUT_BOOL, INPUT_U64, INSTRUCTIONS_SYSVAR_ID, IX_META_COUNT, OP_BREAK_IF, OP_FOREACH,
    OP_REQUIRE, PROGRAM_HEADER_LEN, READ_U64, SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
    TOKEN_2022_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS,
};

fn verify(builder: &ProgramBuilder) -> Result<ballista_common::template::CapabilityManifest, TemplateError> {
    let bytes = builder.build().expect("builds");
    ProgramView::parse(&bytes)?.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)
}

#[test]
fn row_input_descriptor_counts_toward_total_input_count() {
    let mut b = ProgramBuilder::new();
    b.row_input(INPUT_U64, 0);
    let ok = b.const_bool(true);
    b.require(ok);
    let bytes = b.build().expect("builds");
    let program = ProgramView::parse(&bytes).expect("parses");
    assert_eq!(program.header.fixed_input_count(), 0);
    assert_eq!(program.header.row_input_count(), 1);
    assert_eq!(program.inputs.len(), program.header.total_input_count());
    assert_eq!(program.header.off_inputs(), PROGRAM_HEADER_LEN);
    // Row input without batch fails verification.
    assert_eq!(
        program.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None),
        Err(TemplateError::InvalidBatch)
    );
}

#[test]
fn unused_operands_of_foreach_require_and_break_if_are_refused() {
    let mut b = ProgramBuilder::new();
    b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    b.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
    b.batch(2, 0);
    let cond = b.const_bool(true);
    b.mark_carry_limits();
    let fe_pc = b.for_each(|body| {
        body.break_if(cond);
        body.require(cond);
    });
    assert!(verify(&b).is_ok());

    // Dirty FOREACH f1 byte.
    let mut dirty_fe = b.clone();
    dirty_fe.code_mut()[fe_pc] = pack_b4(OP_FOREACH, 7, 2, 0);
    assert_eq!(verify(&dirty_fe), Err(TemplateError::InvalidInstruction(fe_pc)));

    // Dirty BREAK_IF f2/f3 bytes.
    let mut dirty_br = b.clone();
    dirty_br.code_mut()[fe_pc + 1] = pack_b4(OP_BREAK_IF, cond, 1, 0);
    assert_eq!(
        verify(&dirty_br),
        Err(TemplateError::InvalidInstruction(fe_pc + 1))
    );

    // Dirty REQUIRE f3 byte.
    let mut dirty_req = b.clone();
    dirty_req.code_mut()[fe_pc + 2] = pack_b4(OP_REQUIRE, cond, 0, 9);
    assert_eq!(
        verify(&dirty_req),
        Err(TemplateError::InvalidInstruction(fe_pc + 2))
    );
}

#[test]
fn carry_limit_partitioning_forbids_uninitialized_type_change_len_growth_and_scratch_leak() {
    // 1. Writing an uninitialized register < carry_limit inside a loop -> InvalidCarry.
    let mut b = ProgramBuilder::new();
    let count = b.const_u64(2);
    let uninit = b.alloc_w64();
    b.mark_carry_limits();
    b.repeat(count, 2, |body| {
        body.mov(BANK_W64, uninit, count);
    });
    assert_eq!(verify(&b), Err(TemplateError::InvalidCarry(uninit)));

    // 2. Changing type of carried register inside loop -> InvalidCarry.
    let mut b = ProgramBuilder::new();
    let count = b.const_u64(2);
    let carried = b.const_u64(0);
    let flag = b.const_bool(true);
    b.mark_carry_limits();
    b.repeat(count, 2, |body| {
        body.mov(BANK_W64, carried, flag);
    });
    assert_eq!(verify(&b), Err(TemplateError::InvalidCarry(carried)));

    // 3. Growing carried bytes_max_len inside loop -> InvalidCarry.
    let mut b = ProgramBuilder::new();
    let count = b.const_u64(2);
    let small = b.const_bytes(b"abcd");
    let big = b.const_bytes(b"abcdefgh");
    b.mark_carry_limits();
    b.repeat(count, 2, |body| {
        body.mov(BANK_BYTES, small, big);
    });
    assert_eq!(verify(&b), Err(TemplateError::InvalidCarry(small)));

    // 4. Reading loop-local scratch register after loop -> RegisterNotInitialized.
    let mut b = ProgramBuilder::new();
    let count = b.const_u64(2);
    b.mark_carry_limits();
    let mut leaked = 0u8;
    b.repeat(count, 2, |body| {
        leaked = body.const_u64(42);
    });
    let check = b.cmp64_imm(CMP_GT, leaked, 0);
    b.require(check);
    assert_eq!(verify(&b), Err(TemplateError::RegisterNotInitialized(leaked)));
}

#[test]
fn if_else_joins_types_and_guards_and_propagates_clock_taint() {
    // 1. Mismatched types across IF/ELSE become uninitialized after ENDIF.
    let mut b = ProgramBuilder::new();
    let cond = b.const_bool(true);
    let target = b.alloc_w64();
    b.if_else(
        cond,
        |t| {
            let v = t.const_u64(1);
            t.mov(BANK_W64, target, v);
        },
        |e| {
            let v = e.const_i64(-1);
            e.mov(BANK_W64, target, v);
        },
    );
    let _ = b.alu64_imm(ALU64_ADD_U64, target, 1);
    assert_eq!(verify(&b), Err(TemplateError::RegisterNotInitialized(target)));

    // 2. Clock taint inside a carried register across loop iterations clears CAP_NO_CLOCK_BRANCH.
    let mut b = ProgramBuilder::new();
    let count = b.const_u64(2);
    let acc = b.const_u64(0);
    b.mark_carry_limits();
    b.repeat(count, 3, |body| {
        // On pass 0, acc is clean, then gets clock-tainted; on pass 1, branch depends on clock!
        let c = body.cmp64_imm(CMP_GT, acc, 0);
        body.if_then(c, |t| {
            let ok = t.const_bool(true);
            t.require(ok);
        });
        let slot = body.clock(CLOCK_SLOT);
        let next = body.alu64(ALU64_ADD_U64, acc, slot);
        body.mov(BANK_W64, acc, next);
    });
    let manifest = verify(&b).expect("verifies");
    assert_eq!(manifest.cap_flags() & CAP_NO_CLOCK, 0);
    assert_ne!(manifest.cap_flags() & CAP_USES_CLOCK, 0);
    assert_eq!(
        manifest.cap_flags() & CAP_NO_CLOCK_BRANCH,
        0,
        "loop-carried clock taint must clear CAP_NO_CLOCK_BRANCH"
    );
}

#[test]
fn guard_signer_group_dominates_cpi_for_capability_manifest() {
    let build_case = |guard_both_branches: bool, allow_signer_writable: bool| {
        let mut b = ProgramBuilder::new();
        let prog = b.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(TOKEN_PROGRAM_ADDRESS),
            None,
            0,
        );
        let signer = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        b.account_groups(1);
        let cond_in = b.input(INPUT_BOOL, 0);
        let cond = b.load_input(cond_in);
        let guard_flags = if allow_signer_writable {
            GUARD_FLAG_ALLOW_SIGNER_WRITABLE
        } else {
            0
        };
        if guard_both_branches {
            b.if_else(
                cond,
                |t| {
                    t.guard_signer_group(guard_flags, 0, signer, 1 << signer);
                },
                |e| {
                    e.guard_signer_group(guard_flags, 0, signer, 1 << signer);
                },
            );
        } else {
            b.if_then(cond, |t| {
                t.guard_signer_group(guard_flags, 0, signer, 1 << signer);
            });
        }
        let cpi = b.cpi_with_group(prog, &[(signer, ACCOUNT_SIGNER | ACCOUNT_WRITABLE)], &[], 0);
        b.invoke(cpi, None);
        verify(&b).expect("verifies")
    };

    // Guarded unconditionally on both branches without ALLOW_SIGNER_WRITABLE -> safe!
    let safe = build_case(true, false);
    assert_ne!(safe.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_eq!(safe.cap_flags() & CAP_FORWARDS_UNSCANNED_GROUP, 0);

    // Guarded only on `then` branch -> does NOT dominate -> unscanned!
    let partial = build_case(false, false);
    assert_eq!(partial.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_ne!(partial.cap_flags() & CAP_FORWARDS_UNSCANNED_GROUP, 0);

    // Guarded with ALLOW_SIGNER_WRITABLE -> does NOT satisfy CAP_NO_UNSCANNED_GROUPS!
    let relaxed = build_case(true, true);
    assert_eq!(relaxed.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_ne!(relaxed.cap_flags() & CAP_FORWARDS_UNSCANNED_GROUP, 0);
}

#[test]
fn read_account_bytes_enforces_strict_readonly_uniformly_for_fixed_and_row() {
    // With a CPI present, non-STRICT_READONLY row account MUST be rejected for READ_BYTES.
    let mut b = ProgramBuilder::new();
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let row = b.row_account(0, None, None, 16);
    b.batch(2, 0);
    let cpi = b.cpi(sys, &[], &[]);
    b.for_each(|body| {
        let _ = body.read_account_bytes(row, 0, 8);
        body.invoke(cpi, None);
    });
    assert!(matches!(verify(&b), Err(TemplateError::InvalidInstruction(_))));

    // Marking the row account STRICT_READONLY makes it verify cleanly.
    b.accounts_mut().1[0].flags = ACCOUNT_STRICT_READONLY;
    assert!(verify(&b).is_ok());

    // Even with 0 CPIs, DYNAMIC_WRITABLE cannot be byte-borrowed.
    let mut b2 = ProgramBuilder::new();
    let dyn_acct = b2.account(ACCOUNT_DYNAMIC_WRITABLE, None, None, 16);
    let _ = b2.read_account_bytes(dyn_acct, 0, 8);
    assert!(matches!(
        verify(&b2),
        Err(TemplateError::InvalidInstruction(_))
    ));
}

#[test]
fn read_pinning_discriminator_self_reentry_and_callee_hash_manifest_bits() {
    // 1. Self-reentry clears CAP_NO_SELF_REENTRY, and callee_set_hash is order-independent.
    let dummy_hasher = |slices: &[&[u8]]| -> [u8; 32] {
        let mut out = [0u8; 32];
        for (s_idx, slice) in slices.iter().enumerate() {
            for (i, &byte) in slice.iter().enumerate() {
                out[(i + s_idx * 7) % 32] ^= byte.wrapping_add(i as u8);
            }
        }
        out
    };

    let build_pair = |first: [u8; 32], second: [u8; 32]| {
        let mut b = ProgramBuilder::new();
        let p1 = b.account(ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY, Some(first), None, 0);
        let p2 = b.account(ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY, Some(second), None, 0);
        let c1 = b.cpi(p1, &[], &[]);
        let c2 = b.cpi(p2, &[], &[]);
        b.invoke(c1, None);
        b.invoke(c2, None);
        let bytes = b.build().unwrap();
        ProgramView::parse(&bytes)
            .unwrap()
            .verify(
                &BALLISTA_PROGRAM_ADDRESS,
                TEMPLATE_FLAG_IMMUTABLE,
                Some(&dummy_hasher),
            )
            .unwrap()
    };

    let m_ab = build_pair(TOKEN_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS);
    let m_ba = build_pair(TOKEN_2022_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS);
    assert_eq!(m_ab.pinned_callee_count, 2);
    assert_eq!(m_ab.callee_set_hash, m_ba.callee_set_hash);
    assert_ne!(m_ab.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
    assert_ne!(m_ab.cap_flags() & CAP_NO_SELF_REENTRY, 0);
    assert_ne!(m_ab.cap_flags() & CAP_IMMUTABLE, 0);

    let m_self = build_pair(TOKEN_PROGRAM_ADDRESS, BALLISTA_PROGRAM_ADDRESS);
    assert_eq!(m_self.cap_flags() & CAP_NO_SELF_REENTRY, 0);

    // 2. Unpinned CPI sets callee_set_hash = [0xFF; 32] and clears CAP_ALL_PROGRAMS_PINNED.
    let mut b_unpinned = ProgramBuilder::new();
    let p = b_unpinned.account(ACCOUNT_EXECUTABLE, None, None, 0);
    let c = b_unpinned.cpi(p, &[], &[]);
    b_unpinned.invoke(c, None);
    let m_unpinned = verify(&b_unpinned).unwrap();
    assert_eq!(m_unpinned.callee_set_hash, [0xFF; 32]);
    assert_eq!(m_unpinned.pinned_callee_count, 0);
    assert_eq!(m_unpinned.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
    assert_eq!(m_unpinned.cap_flags() & CAP_NO_SELF_REENTRY, 0);

    // 3. Discriminated 2-owner read sets CAP_ALL_READS_PINNED & CAP_ALL_READS_DISCRIMINATED.
    let mut b_read = ProgramBuilder::new();
    let acct = b_read.account_full(
        ACCOUNT_STRICT_READONLY,
        None,
        Some(TOKEN_PROGRAM_ADDRESS),
        Some(TOKEN_2022_PROGRAM_ADDRESS),
        72,
        Some((0, &[1, 2, 3, 4, 5, 6, 7, 8])),
    );
    let sysvar = b_read.account(ACCOUNT_STRICT_READONLY, Some(INSTRUCTIONS_SYSVAR_ID), None, 0);
    let _ = b_read.read_account_scalar(READ_U64, acct, 64);
    let ix_count = b_read.ix_meta(IX_META_COUNT, sysvar, 0, 0);
    let tag = b_read.blob(b"OKAY");
    b_read.emit_data(&[Segment::Literal(tag), Segment::Register(DATA_REG_U64, ix_count)]);
    b_read.set_return_data(&[Segment::Register(DATA_REG_U64, ix_count)]);
    let m_read = verify(&b_read).unwrap();
    assert_ne!(m_read.cap_flags() & CAP_ALL_READS_PINNED, 0);
    assert_ne!(m_read.cap_flags() & CAP_ALL_READS_DISCRIMINATED, 0);
    assert_ne!(m_read.cap_flags() & CAP_USES_INTROSPECTION, 0);
    assert_ne!(m_read.cap_flags() & CAP_USES_EMIT, 0);
    assert_ne!(m_read.cap_flags() & CAP_USES_RETURN_DATA, 0);
}

#[test]
fn emit_return_data_and_capture_rules_enforced() {
    // Forbidden BEV prefix in EMIT.
    let mut b = ProgramBuilder::new();
    let bad_tag = b.blob(b"BEV2");
    b.emit_data(&[Segment::Literal(bad_tag)]);
    assert_eq!(verify(&b), Err(TemplateError::InvalidOutput(0)));

    // Short tag (< 4B) in EMIT.
    let mut b = ProgramBuilder::new();
    let short_tag = b.blob(b"ABC");
    b.emit_data(&[Segment::Literal(short_tag)]);
    assert_eq!(verify(&b), Err(TemplateError::InvalidOutput(0)));

    // CAPTURE_RETURN_DATA with NO_INDEX before any INVOKE -> InvalidReturnData.
    let mut b = ProgramBuilder::new();
    let _ = b.capture_return_data(None);
    assert_eq!(verify(&b), Err(TemplateError::InvalidReturnData(0)));

    // CAPTURE_RETURN_DATA with explicit executable program works without prior INVOKE.
    let mut b = ProgramBuilder::new();
    let prog = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(TOKEN_PROGRAM_ADDRESS),
        None,
        0,
    );
    let _ = b.capture_return_data(Some(prog));
    assert!(verify(&b).is_ok());

    // SET_RETURN_DATA followed by INVOKE -> InvalidOutput.
    let mut b = ProgramBuilder::new();
    let prog = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let cpi = b.cpi(prog, &[], &[]);
    let lit = b.blob(b"ret!");
    b.set_return_data(&[Segment::Literal(lit)]);
    b.invoke(cpi, None);
    assert!(matches!(verify(&b), Err(TemplateError::InvalidOutput(_))));
}

#[test]
fn template_account_header_v3_layout_and_all_37_opcodes_verify() {
    use ballista_common::template::*;

    // Verify TemplateAccountHeader v3 exact 128-byte offsets.
    let manifest = CapabilityManifest::new(
        CAP_ZERO_CPI | CAP_IMMUTABLE,
        1_234,
        0,
        0,
        1,
        2,
        0,
        0,
        [0x55; 32],
    );
    let hdr = TemplateAccountHeader::new_finalized(
        [0x11; 32],
        0x0201,
        253,
        TEMPLATE_FLAG_IMMUTABLE,
        64,
        [0x22; 32],
        manifest,
    )
    .expect("header");
    let raw = hdr.as_bytes();
    assert_eq!(raw.len(), 128);
    assert_eq!(raw[0], TEMPLATE_ACCOUNT_DISCRIMINATOR);
    assert_eq!(raw[1], TEMPLATE_ACCOUNT_VERSION);
    assert_eq!(raw[2], TEMPLATE_STATE_FINALIZED);
    assert_eq!(raw[3], 253);
    assert_eq!(raw[4], TEMPLATE_FLAG_IMMUTABLE);
    assert_eq!(raw[5], 0);
    assert_eq!(&raw[6..8], &0x0201u16.to_le_bytes());
    assert_eq!(&raw[8..40], &[0x11; 32]);
    assert_eq!(&raw[40..44], &64u32.to_le_bytes());
    assert_eq!(&raw[44..48], &64u32.to_le_bytes());
    assert_eq!(&raw[48..80], &[0x22; 32]);
    assert_eq!(&raw[80..84], &(CAP_ZERO_CPI | CAP_IMMUTABLE).to_le_bytes());
    assert_eq!(&raw[84..88], &1_234u32.to_le_bytes());
    assert_eq!(&raw[96..128], &[0x55; 32]);

    // Exercise ALL 37 opcodes in one valid program and verify + disassemble.
    let mut b = ProgramBuilder::new();
    let prog = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(TOKEN_PROGRAM_ADDRESS),
        None,
        0,
    );
    let signer = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let ro_data = b.account_full(
        ACCOUNT_STRICT_READONLY,
        None,
        Some(TOKEN_PROGRAM_ADDRESS),
        Some(TOKEN_2022_PROGRAM_ADDRESS),
        165,
        Some((0, &[1, 2, 3, 4])),
    );
    let sysvar = b.account(ACCOUNT_STRICT_READONLY, Some(INSTRUCTIONS_SYSVAR_ID), None, 0);
    let row = b.row_account(ACCOUNT_STRICT_READONLY, None, None, 16);
    b.batch(2, 0);
    b.account_groups(1);

    let in_u64 = b.input(INPUT_U64, 0);
    let in_bytes = b.input(INPUT_BYTES, 64);
    let row_in = b.row_input(INPUT_U32, 0);

    // 1..3: LOAD_INPUT, CONST, MOVE
    let v_u64 = b.load_input(in_u64);
    let v_bytes = b.load_input(in_bytes);
    let c_bool = b.const_bool(true);
    let c_i64 = b.const_i64(-5);
    let c_u128 = b.const_u128(100);
    let c_i128 = b.const_i128(-100);
    let c_pk = b.const_pubkey([7u8; 32]);
    let c_bytes = b.const_bytes(b"hello world 1234");
    let moved = b.alloc_w64();
    b.mov(BANK_W64, moved, v_u64);

    // 4..12: ALU_64, ALU_128, MUL_DIV, POW10, SIGNED_DELTA, CMP_64, CMP_128, EQ_FIXED, SELECT
    let a64 = b.alu64_imm(ALU64_ADD_U64, moved, 10);
    let a128 = b.alu128_imm(ALU128_ADD_U128, c_u128, 5);
    let _neg128 = b.alu128_unary(ALU128_NEG_I128, c_i128);
    let _md = b.mul_div(MUL_DIV_FLAG_ROUND_UP, a64, v_u64, moved);
    let _p10 = b.pow10(true, v_u64);
    let _sd = b.signed_delta(DELTA_U64_TO_I128, a64, v_u64);
    let cmp64 = b.cmp64(CMP_GTE, a64, v_u64);
    let _cmp128 = b.cmp128(CMP_EQ, a128, c_u128);
    let _eq_pk = b.eq_fixed(false, false, c_pk, c_pk);
    let _eq_b = b.eq_fixed(true, true, v_bytes, c_bytes);
    let _sel = b.select(BANK_W64, cmp64, a64, v_u64);

    // 13..16: REQUIRE, IF, ELSE, ENDIF
    b.require(c_bool);
    b.if_else(
        cmp64,
        |t| {
            let _ = t.alu64(ALU64_ADD_I64, c_i64, c_i64);
        },
        |e| {
            let _ = e.alu64_unary(ALU64_ABS_I64, c_i64);
        },
    );

    // 20..26: ACCOUNT_META, READ_ACCOUNT, REVALIDATE_ACCOUNT, READ_BYTES, SLICE_BYTES, BYTES_LEN, CAPTURE_RETURN_DATA
    let _k = b.account_key(ro_data);
    let _o = b.account_owner(ro_data);
    let _l = b.account_lamports(ro_data);
    let _dl = b.account_data_len(ro_data);
    let _ie = b.account_is_empty(ro_data);
    let _iw = b.account_is_writable(ro_data);
    let _gl = b.group_len(0);
    let _ra_s = b.read_account_scalar(READ_U64, ro_data, 64);
    let ra_b = b.read_account_bytes(ro_data, 0, 16);
    b.revalidate_account(ro_data);
    let _rb = b.read_bytes(READ_U32, ra_b, 4);
    let sb = b.slice_bytes(ra_b, 0, 8);
    let _bl = b.bytes_len(sb);

    // 27..33: SHA256, VERIFY_MERKLE, DERIVE_PDA, CREATE_PDA, CLOCK, IX_META, IX_READ
    let hash_pk = b.sha256(&[Segment::Register(DATA_REG_BYTES, sb)]);
    let _merkle = b.verify_merkle(false, hash_pk, c_pk, v_bytes);
    let seed_lit = b.blob(b"seed");
    let _pda1 = b.derive_pda(prog, &[Segment::Literal(seed_lit)]);
    let _pda2 = b.create_pda(prog, v_u64, &[Segment::Literal(seed_lit)]);
    let _slot = b.clock(CLOCK_SLOT);
    let ix_idx = b.ix_meta(IX_META_CURRENT_IDX, sysvar, 0, 0);
    let zero_off = b.const_u64(0);
    let _ix_u32 = b.ix_read_scalar(READ_U32, sysvar, ix_idx, zero_off);
    let _ix_b = b.ix_read_bytes(sysvar, ix_idx, zero_off, 8);

    // 34..35: GUARD_SIGNER_GROUP + INVOKE + CAPTURE_RETURN_DATA
    b.guard_signer_group(0, 0, signer, 1 << signer);
    let cpi = b.cpi_with_group(prog, &[(signer, ACCOUNT_SIGNER | ACCOUNT_WRITABLE)], &[], 0);
    b.invoke(cpi, None);
    let ret = b.capture_return_data(None);

    // 17..19: FOREACH, REPEAT, BREAK_IF
    b.mark_carry_limits();
    b.for_each(|body| {
        let _r_in = body.load_input(row_in);
        let _r_u64 = body.read_account_scalar(READ_U64, row, 0);
        let idx = body.loop_index();
        let stop = body.cmp64_imm(CMP_GT, idx, 0);
        body.break_if(stop);
    });
    b.reset_scratch_to_carry_limits();
    let rep_n = b.const_u64(2);
    b.repeat(rep_n, 2, |body| {
        let ok = body.const_bool(true);
        body.require(ok);
    });

    // 36..37: EMIT, SET_RETURN_DATA
    let ret_head = b.slice_bytes(ret, 0, 32);
    let tag = b.blob(b"LOG1");
    b.emit_data(&[Segment::Literal(tag), Segment::Register(DATA_REG_BYTES, ret_head)]);
    b.set_return_data(&[Segment::Register(DATA_REG_U64, v_u64)]);

    let bytes = b.build().expect("builds");
    let view = ProgramView::parse(&bytes).expect("parses");
    let m = view
        .verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)
        .expect("all 37 opcodes verify cleanly");
    assert_eq!(m.max_expanded_cpis, 1);
    assert_eq!(m.max_cpi_accounts, 64);
    assert_ne!(m.cap_flags() & CAP_NO_UNSCANNED_GROUPS, 0);
    assert_ne!(m.cap_flags() & CAP_USES_INTROSPECTION, 0);
    assert_ne!(m.cap_flags() & CAP_USES_CLOCK, 0);
    assert_ne!(m.cap_flags() & CAP_USES_EMIT, 0);
    assert_ne!(m.cap_flags() & CAP_USES_RETURN_DATA, 0);
    assert_ne!(m.cap_flags() & CAP_HAS_BATCH, 0);
    assert_ne!(m.cap_flags() & CAP_HAS_GROUPS, 0);

    let dis = disassemble(&view, Some(&m));
    assert!(dis.contains("ACCOUNTS:\n"));
    assert!(dis.contains("CPIS:\n"));
    assert!(dis.contains("VERIFY_MERKLE(sorted)"));
    assert!(dis.contains("GUARD_SIGNER_GROUP g0, signer=a1, allowed=0x2"));
    assert!(dis.ends_with('\n'));
}
