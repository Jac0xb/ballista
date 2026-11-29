//! Regression tests for verifier canonicality, complete reference coverage, and resource bounds.

use ballista_common::template::{
    pack_b4, CapabilityManifest, CpiAccountRecord, ProgramBuilder, ProgramView, Segment,
    TemplateError, ACCOUNT_DYNAMIC_WRITABLE, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER,
    ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE, BALLISTA_PROGRAM_ADDRESS, DATA_REG_U64,
    OP_CONST, SYSTEM_PROGRAM_ADDRESS,
};

fn verify(builder: &ProgramBuilder) -> Result<CapabilityManifest, TemplateError> {
    let bytes = builder.build().expect("builds");
    ProgramView::parse(&bytes)?.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None)
}

fn transfer(segments_before: usize) -> (ProgramBuilder, u8) {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let destination = builder.account(ACCOUNT_WRITABLE, None, None, 0);
    let amount = builder.const_u64(5);
    if segments_before > 0 {
        let tag = builder.blob(b"TAG1");
        let mut parts = vec![Segment::Literal(tag)];
        parts.extend((1..segments_before).map(|_| Segment::Register(DATA_REG_U64, amount)));
        builder.emit_data(&parts);
    }
    let discriminator = builder.blob(&[2, 0, 0, 0]);
    let cpi = builder.cpi(
        system,
        &[
            (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (destination, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(discriminator),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.invoke(cpi, None);
    assert!(verify(&builder).is_ok(), "canonical program verifies");
    (builder, cpi)
}

#[test]
fn invocation_data_literals_name_no_register() {
    let (mut builder, _) = transfer(0);
    builder.segments_mut()[0].register = 7;
    assert_eq!(verify(&builder), Err(TemplateError::InvalidDataSegment(0)));
}

#[test]
fn invocation_data_register_segments_have_no_offset_or_length() {
    let (mut builder, _) = transfer(0);
    builder.segments_mut()[1].offset_le = 3u16.to_le_bytes();
    assert_eq!(verify(&builder), Err(TemplateError::InvalidDataSegment(1)));

    let (mut builder, _) = transfer(0);
    builder.segments_mut()[1].len_le = 9u16.to_le_bytes();
    assert_eq!(verify(&builder), Err(TemplateError::InvalidDataSegment(1)));
}

#[test]
fn output_segments_refuse_both_alike() {
    let mut builder = ProgramBuilder::new();
    let amount = builder.const_u64(5);
    let tag = builder.blob(b"TAG1");
    builder.emit_data(&[
        Segment::Literal(tag),
        Segment::Register(DATA_REG_U64, amount),
    ]);
    assert!(verify(&builder).is_ok());

    let mut literal = builder.clone();
    literal.segments_mut()[0].register = 7;
    assert_eq!(verify(&literal), Err(TemplateError::InvalidDataSegment(0)));

    let mut register = builder.clone();
    register.segments_mut()[1].offset_le = 3u16.to_le_bytes();
    assert_eq!(verify(&register), Err(TemplateError::InvalidDataSegment(1)));
}

#[test]
fn invocation_data_segment_errors_name_the_segment() {
    let (mut builder, _) = transfer(2);
    builder.segments_mut()[3].kind = 0xEE;
    assert_eq!(verify(&builder), Err(TemplateError::InvalidDataSegment(3)));
}

#[test]
fn unreferenced_records_across_all_five_tables_are_refused() {
    // 1. Unreferenced DataSegment.
    let (mut builder, _) = transfer(0);
    let stray_seg = builder.segments_mut()[0];
    builder.segments_mut().push(stray_seg);
    assert_eq!(verify(&builder), Err(TemplateError::InvalidDataSegment(2)));

    // 2. Uninvoked CpiDescriptor.
    let (mut builder, cpi) = transfer(0);
    let system = builder.cpis_mut()[cpi as usize].program_account;
    builder.cpi(system, &[], &[]);
    assert_eq!(verify(&builder), Err(TemplateError::InvalidCpi(1)));

    // 3. Unreferenced CpiAccountRecord.
    let (mut builder, _) = transfer(0);
    builder.cpi_accounts_mut().push(CpiAccountRecord {
        account: 0,
        flags: 0,
    });
    assert_eq!(verify(&builder), Err(TemplateError::InvalidCpiAccount(2)));

    // 4. Unreferenced ConstU64.
    let (mut builder, _) = transfer(0);
    builder.intern_u64(0xDEAD_BEEF);
    assert_eq!(verify(&builder), Err(TemplateError::InvalidConst(1)));

    // 5. Unreferenced PubkeyRecord.
    let (mut builder, _) = transfer(0);
    builder.pubkey([0x42; 32]);
    assert_eq!(verify(&builder), Err(TemplateError::InvalidPubkey(1)));
}

#[test]
fn writability_flags_are_mutually_exclusive() {
    let mut b = ProgramBuilder::new();
    b.account(ACCOUNT_WRITABLE | ACCOUNT_STRICT_READONLY, None, None, 0);
    let ok = b.const_bool(true);
    b.require(ok);
    assert_eq!(verify(&b), Err(TemplateError::InvalidAccountConstraint(0)));

    let mut b2 = ProgramBuilder::new();
    b2.account(ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE, None, None, 0);
    let ok = b2.const_bool(true);
    b2.require(ok);
    assert_eq!(verify(&b2), Err(TemplateError::InvalidAccountConstraint(0)));

    let mut b3 = ProgramBuilder::new();
    b3.account(
        ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_STRICT_READONLY,
        None,
        None,
        0,
    );
    let ok = b3.const_bool(true);
    b3.require(ok);
    assert_eq!(verify(&b3), Err(TemplateError::InvalidAccountConstraint(0)));
}

#[test]
fn excessive_worst_case_vm_cu_is_rejected() {
    let mut b = ProgramBuilder::new();
    let prog = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let count = b.const_u64(100);
    let seed = b.blob(b"seed");
    b.mark_carry_limits();
    // Each DERIVE_PDA is 5,000 CU; 100 passes * 5,000 = 500,000 > 400,000 limit.
    b.repeat(count, 100, |body| {
        let _ = body.derive_pda(prog, &[Segment::Literal(seed)]);
    });
    assert_eq!(verify(&b), Err(TemplateError::ExcessiveComputeUnits));
}

#[test]
fn non_canonical_const_bool_and_unknown_opcode_rejected() {
    let mut b = ProgramBuilder::new();
    let r = b.const_bool(true);
    b.require(r);
    b.code_mut()[0] = pack_b4(OP_CONST, 0, r, 2); // bool arg=2 is non-canonical
    assert_eq!(verify(&b), Err(TemplateError::InvalidInstruction(0)));
}

#[test]
fn phase2_vault_cpi_reference_coverage_and_canonicality_guards() {
    use ballista_common::template::{
        ACCOUNT_VAULT_SIGNER, OP_DUTCH_BOUNTY, OP_READ_BOUND_PARAM, OP_READ_GRANT_STATE,
        OP_WRITE_GRANT_STATE, READ_BYTES, READ_U64, TEMPLATE_FLAG_IMMUTABLE,
    };

    // Vault CPI marks its descriptor, cpi_accounts, and segments as referenced.
    let mut b = ProgramBuilder::new();
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let vault = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let dest = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let amt = b.const_u64(5);
    let disc = b.blob(&[2, 0, 0, 0]);
    let cpi = b.cpi(
        sys,
        &[
            (vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
            (dest, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(disc),
            Segment::Register(DATA_REG_U64, amt),
        ],
    );
    b.invoke_vault_signed(cpi, None);
    let bytes = b.build().unwrap();
    assert!(ProgramView::parse(&bytes)
        .unwrap()
        .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
        .is_ok());

    // Stray unreferenced CpiAccountRecord still rejected even with OP_INVOKE_VAULT_SIGNED.
    let mut b_stray = b.clone();
    b_stray.cpi_accounts_mut().push(CpiAccountRecord {
        account: dest,
        flags: 0,
    });
    assert_eq!(
        ProgramView::parse(&b_stray.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidCpiAccount(2))
    );

    // ACCOUNT_VAULT_SIGNER | ACCOUNT_EXECUTABLE rejected.
    let mut b_exec = ProgramBuilder::new();
    b_exec.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_EXECUTABLE, None, None, 0);
    let ok = b_exec.const_bool(true);
    b_exec.require(ok);
    assert_eq!(
        ProgramView::parse(&b_exec.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidAccountConstraint(0))
    );

    // Non-canonical READ_BOUND_PARAM dirty f3 rejected.
    let mut b_bp = ProgramBuilder::new();
    let _ = b_bp.read_bound_param_scalar(READ_U64, 0);
    b_bp.code_mut()[0] = pack_b4(OP_READ_BOUND_PARAM, READ_U64, 0, 1);
    assert_eq!(
        ProgramView::parse(&b_bp.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidInstruction(0))
    );

    // READ_GRANT_STATE / WRITE_GRANT_STATE refuse READ_BYTES.
    let mut b_rg = ProgramBuilder::new();
    let _ = b_rg.read_grant_state(READ_U64, 0);
    b_rg.code_mut()[0] = pack_b4(OP_READ_GRANT_STATE, READ_BYTES, 0, 0);
    assert_eq!(
        ProgramView::parse(&b_rg.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidInstruction(0))
    );

    let mut b_wg = ProgramBuilder::new();
    let v = b_wg.const_u64(1);
    let pc = b_wg.write_grant_state(READ_U64, 0, v);
    b_wg.code_mut()[pc] = pack_b4(OP_WRITE_GRANT_STATE, READ_BYTES, v, 0);
    assert_eq!(
        ProgramView::parse(&b_wg.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidInstruction(pc))
    );

    // OP_DUTCH_BOUNTY with dirty w1_3 byte rejected.
    let mut b_db = ProgramBuilder::new();
    let r0 = b_db.const_u64(1);
    let r1 = b_db.const_u64(2);
    let r2 = b_db.const_u64(3);
    let _ = b_db.dutch_bounty(r0, r1, r2, None);
    let db_pc = b_db.code_mut().len() - 2;
    b_db.code_mut()[db_pc] = pack_b4(OP_DUTCH_BOUNTY, 0, 3, r0);
    b_db.code_mut()[db_pc + 1] = pack_b4(r1, r2, 0, 1);
    assert_eq!(
        ProgramView::parse(&b_db.build().unwrap())
            .unwrap()
            .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None),
        Err(TemplateError::InvalidInstruction(db_pc))
    );
}
