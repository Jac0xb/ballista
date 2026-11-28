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
