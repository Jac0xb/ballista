//! Property tests: parsing, verifying, disassembling, and instruction/trailer decoding of
//! arbitrary or mutated bytes must NEVER panic.

use ballista_common::instruction::{BallistaInstruction, PostConditionTrailer};
use ballista_common::template::{
    disassemble, FeeConfigAccount, GrantAccount, ProgramBuilder, ProgramView, Segment,
    TemplateAccount, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY,
    ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, BALLISTA_PROGRAM_ADDRESS, DATA_REG_BYTES, DATA_REG_U64,
    INPUT_U64, READ_U64, SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
};
use proptest::prelude::*;

fn representative_program() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let source = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let recipient = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
    builder.batch(4, 0);
    let amount_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    let literal = builder.blob(&[2, 0, 0, 0]);
    let cpi = builder.cpi(
        system,
        &[
            (source, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (recipient, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(literal),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.mark_carry_limits();
    builder.for_each(|body| {
        let key = body.account_key(recipient);
        let seed = body.const_bytes(b"seed");
        let derived = body.derive_pda(system, &[Segment::Register(DATA_REG_BYTES, seed)]);
        let differs = body.eq_fixed(false, true, derived, key);
        body.invoke(cpi, Some(differs));
    });
    let bytes = builder.build().expect("representative program builds");
    ProgramView::parse(&bytes)
        .and_then(|program| program.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None))
        .expect("representative program verifies");
    bytes
}

fn parse_and_verify(bytes: &[u8]) {
    let finalized = ProgramView::parse_finalized(bytes);
    if let Ok(program) = ProgramView::parse(bytes) {
        let finalized = finalized.expect("parse_finalized accepts what parse accepts");
        assert!(
            same_sections(&program, &finalized),
            "parse_finalized splits the payload identically to parse"
        );
        let manifest = program.verify(&BALLISTA_PROGRAM_ADDRESS, 0, None).ok();
        let _ = disassemble(&program, manifest.as_ref());
    }
    let _ = BallistaInstruction::parse(bytes);
    let _ = PostConditionTrailer::parse(bytes);
    let _ = TemplateAccount::parse(bytes);
    let _ = TemplateAccount::finalized_unchecked(bytes);
    let _ = GrantAccount::parse(bytes);
    let _ = FeeConfigAccount::parse(bytes);
}

fn representative_vault_program() -> Vec<u8> {
    let mut b = ProgramBuilder::new();
    let system = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let vault = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let dest = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let _owner = b.grant_owner();
    let bp = b.read_bound_param_scalar(READ_U64, 0);
    let prev = b.read_grant_state(READ_U64, 0);
    b.write_grant_state(READ_U64, 0, bp);
    let dur = b.const_u64(50);
    let bounty = b.dutch_bounty(prev, bp, dur, None);
    let disc = b.blob(&[2, 0, 0, 0]);
    let cpi = b.cpi(
        system,
        &[
            (vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
            (dest, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(disc),
            Segment::Register(DATA_REG_U64, bounty),
        ],
    );
    b.invoke_vault_signed(cpi, None);
    let bytes = b.build().expect("representative vault program builds");
    ProgramView::parse(&bytes)
        .and_then(|p| p.verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None))
        .expect("representative vault program verifies");
    bytes
}

fn same_sections(left: &ProgramView<'_>, right: &ProgramView<'_>) -> bool {
    core::ptr::eq(left.header, right.header)
        && core::ptr::eq(left.accounts, right.accounts)
        && core::ptr::eq(left.inputs, right.inputs)
        && core::ptr::eq(left.consts_u64, right.consts_u64)
        && core::ptr::eq(left.code, right.code)
        && core::ptr::eq(left.cpis, right.cpis)
        && core::ptr::eq(left.cpi_accounts, right.cpi_accounts)
        && core::ptr::eq(left.data_segments, right.data_segments)
        && core::ptr::eq(left.pubkeys, right.pubkeys)
        && core::ptr::eq(left.blob, right.blob)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1_000))]

    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2_048)) {
        parse_and_verify(&bytes);
    }

    #[test]
    fn a_valid_bvm2_header_with_arbitrary_body_never_panics(
        body in proptest::collection::vec(any::<u8>(), 0..1_024),
        header_rest in proptest::collection::vec(any::<u8>(), 43),
    ) {
        let mut bytes = b"BVM2\x02".to_vec();
        bytes.extend_from_slice(&header_rest[..43]);
        bytes.extend_from_slice(&body);
        parse_and_verify(&bytes);
    }

    #[test]
    fn single_byte_mutations_never_panic(index in 0usize..512, value in any::<u8>()) {
        let mut bytes = representative_program();
        if index < bytes.len() {
            bytes[index] = value;
        }
        parse_and_verify(&bytes);
    }

    #[test]
    fn truncations_and_extensions_never_panic(
        cut in 0usize..512,
        extra in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let mut bytes = representative_program();
        bytes.truncate(cut.min(bytes.len()));
        bytes.extend_from_slice(&extra);
        parse_and_verify(&bytes);
    }

    #[test]
    fn code_word_mutations_never_panic(
        word_index in 0usize..16,
        byte_in_word in 0usize..4,
        value in any::<u8>(),
    ) {
        let mut bytes = representative_program();
        let off_code = u16::from_le_bytes([bytes[36], bytes[37]]) as usize;
        let offset = off_code + word_index * 4 + byte_in_word;
        if offset < bytes.len() {
            bytes[offset] = value;
        }
        parse_and_verify(&bytes);
    }

    #[test]
    fn vault_program_mutations_never_panic(index in 0usize..512, value in any::<u8>()) {
        let mut bytes = representative_vault_program();
        if index < bytes.len() {
            bytes[index] = value;
        }
        if let Ok(program) = ProgramView::parse(&bytes) {
            let manifest = program
                .verify(&BALLISTA_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, None)
                .ok();
            let _ = disassemble(&program, manifest.as_ref());
        }
        parse_and_verify(&bytes);
    }
}
