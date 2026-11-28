//! Comprehensive BVM2 + Lighthouse v2 + Security Regression SBF Integration Suite.
//!
//! Exercises every BVM2 lifecycle instruction (`0..=8`), all new BVM2 opcodes, all 7 caller-
//! attached Lighthouse v2 post-condition assertions (including zero-debit `SPL::Approve` and
//! `SPL::SetAuthority` hijack detection), and security regressions `P53`, `P69`, `P93`, `P94`,
//! dead-reference rejection, and compile-time inlined modules against the real compiled
//! `target/deploy/ballista.so` SBF binary.

use super::*;
use ballista_common::{
    instruction::{
        encode_post_conditions, encode_run, encode_run_checked, encode_run_inline, PostCondition,
        RunFlags, PC_ACCOUNT_DATA_EQ, PC_TOKEN_AUTHORITY_UNCHANGED, POST_CONDITION_FRAMING_CONTEXT,
    },
    template::{
        CpiAccountRecord, CpiDescriptor, DataSegment, PubkeyRecord, ACCOUNT_DYNAMIC_WRITABLE,
        ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE,
        ALU128_ADD_I128, ALU64_ADD_U64, BANK_W64, CAP_IMMUTABLE, CAP_NO_SELF_REENTRY,
        CAP_ZERO_CPI, CMP_EQ, CMP_FLAG_BOOL, CMP_FLAG_SIGNED, CMP_GTE, DATA_LITERAL, DATA_REG_BYTES,
        DATA_REG_I128, DATA_REG_I64, DATA_REG_U64, DELTA_I64_TO_I128,
        DELTA_U128_TO_I128, DELTA_U64_TO_I128, DELTA_U64_TO_I64, INPUT_BOOL, INPUT_BYTES,
        INPUT_U64, NO_INDEX, PROGRAM_FLAG_EMIT_EVENT, READ_BOOL, READ_I32,
        READ_PUBKEY, READ_U64, SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE,
    },
};
use ballista_fuzz_gen::template::probe;
use solana_account::Account;

const PROBE_ID: Pubkey = pubkey!("6QYQq7JmVu6vjCGkfovra3pBH5zv8o9HiC5uMrEW7PsF");
const TOKEN_2022: Pubkey = pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

const TEMPLATE_NOT_FINALIZED: u32 = 6004;
const TEMPLATE_IMMUTABLE: u32 = 6005;
const INVALID_CREATOR: u32 = 6006;
const HASH_MISMATCH: u32 = 6008;
const CAPABILITY_MISMATCH: u32 = 6009;
const INVALID_BOOL_DATA: u32 = 6015;
const ARITHMETIC_OVERFLOW: u32 = 6016;
const REQUIREMENT_FAILED: u32 = 6018;
const MISSING_RETURN_DATA: u32 = 6021;
const RETURN_DATA_MISMATCH: u32 = 6022;
const ACCOUNT_CONSTRAINT_FAILED: u32 = 6023;
const BYTES_OUT_OF_RANGE: u32 = 6027;
const STRICT_READONLY_VIOLATION: u32 = 6029;
const INVALID_POST_CONDITION: u32 = 6031;
const POST_CONDITION_FAILED: u32 = 6032;
const ACCOUNT_NOT_WRITABLE: u32 = 6033;

const INVALID_MAGIC: u32 = 6102;
const TOO_MANY_INSTRUCTIONS: u32 = 6110;
const INVALID_CPI: u32 = 6115;
const INVALID_CPI_ACCOUNT: u32 = 6116;
const INVALID_DATA_SEGMENT: u32 = 6117;
const INVALID_CONST: u32 = 6118;
const INVALID_PUBKEY: u32 = 6119;
const REGISTER_NOT_INITIALIZED: u32 = 6121;
const EXCESSIVE_COMPUTE_UNITS: u32 = 6125;

fn context_with_probe(
    accounts: HashMap<Pubkey, Account>,
) -> MolluskContext<HashMap<Pubkey, Account>> {
    let mut mollusk = Mollusk::default();
    mollusk.sysvars.clock.unix_timestamp = 1_800_000_000;
    mollusk.add_program_with_loader_and_elf(&ID, &LOADER_V3, BALLISTA_ELF);
    let probe_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz-executor/target/deploy/ballista_probe.so"
    );
    let probe_elf = std::fs::read(probe_path)
        .expect("build fuzz-executor/probe first: cargo build-sbf --manifest-path fuzz-executor/probe/Cargo.toml");
    mollusk.add_program_with_loader_and_elf(&PROBE_ID, &LOADER_V3, &probe_elf);
    token::add_program(&mut mollusk);
    associated_token::add_program(&mut mollusk);
    memo::add_program(&mut mollusk);
    mollusk.with_context(accounts)
}

fn decode_hex_str(s: &str) -> Vec<u8> {
    s.trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}

fn trivial_payload() -> Vec<u8> {
    let mut b = ProgramBuilder::new();
    let ok = b.const_bool(true);
    b.require(ok);
    b.build().unwrap()
}

// =========================================================================
// 1. Full Lifecycle (0..=5) & Writable Enforcement (6033)
// =========================================================================

#[test]
fn full_template_lifecycle_closable_immutable_chunked_cancel_and_writable_checks() {
    let creator = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    let context = context(funded_accounts([creator, stranger], 10_000_000_000));
    let payload = trivial_payload();
    let hash = template_hash(&payload);

    // 1. Closable one-shot create -> run -> close refunds full rent.
    let (closable, _) = find_template_pda(&creator, 1);
    let before = lamports(&context, creator);
    assert!(context
        .process_instruction(&create_template_instruction(creator, 1, &payload))
        .program_result
        .is_ok());
    let rent_paid = before - lamports(&context, creator);
    assert!(rent_paid > 0);
    assert_eq!(lamports(&context, closable), rent_paid);

    // Non-creator cannot close -> InvalidCreator (6006).
    let bad_close =
        context.process_instruction(&close_template_instruction(stranger, closable));
    assert_eq!(decode_kind(&bad_close), Some(INVALID_CREATOR), "{bad_close:#?}");

    // Read-only template on CloseTemplate -> AccountNotWritable (6033).
    let ro_close = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new_readonly(closable, false),
        ],
        data: encode_close_template(),
    });
    assert_eq!(
        decode_kind(&ro_close),
        Some(ACCOUNT_NOT_WRITABLE),
        "{ro_close:#?}"
    );

    // Creator closes closable template -> full rent refunded and account zeroed.
    assert!(context
        .process_instruction(&close_template_instruction(creator, closable))
        .program_result
        .is_ok());
    assert_eq!(lamports(&context, creator), before);
    assert_eq!(lamports(&context, closable), 0);

    // 2. Chunked IMMUTABLE upload -> finalize -> CloseTemplate rejected with TemplateImmutable (6005).
    let (immutable, _) = find_template_pda(&creator, 2);
    assert!(context
        .process_instruction(&begin_template_instruction_with_flags(
            creator,
            2,
            TEMPLATE_FLAG_IMMUTABLE,
            payload.len() as u32,
            hash,
        ))
        .program_result
        .is_ok());
    // CloseTemplate during upload -> TemplateNotFinalized (6004).
    let early_close =
        context.process_instruction(&close_template_instruction(creator, immutable));
    assert_eq!(
        decode_kind(&early_close),
        Some(TEMPLATE_NOT_FINALIZED),
        "{early_close:#?}"
    );
    let mid = payload.len() / 2;
    assert!(context
        .process_instruction(&write_template_chunk_instruction(
            creator,
            immutable,
            0,
            &payload[..mid]
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&write_template_chunk_instruction(
            creator,
            immutable,
            mid as u32,
            &payload[mid..]
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&finalize_template_instruction(creator, immutable))
        .program_result
        .is_ok());
    let imm_close = context.process_instruction(&close_template_instruction(creator, immutable));
    assert_eq!(
        decode_kind(&imm_close),
        Some(TEMPLATE_IMMUTABLE),
        "{imm_close:#?}"
    );

    // 3. CancelTemplate during upload refunds rent completely.
    let (cancelled, _) = find_template_pda(&creator, 3);
    let before_cancel = lamports(&context, creator);
    assert!(context
        .process_instruction(&begin_template_instruction(
            creator,
            3,
            payload.len() as u32,
            hash
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&cancel_template_instruction(creator, cancelled))
        .program_result
        .is_ok());
    assert_eq!(lamports(&context, creator), before_cancel);
    assert_eq!(lamports(&context, cancelled), 0);
}

// =========================================================================
// 2. RunChecked (7) & RunInline (8)
// =========================================================================

#[test]
fn run_checked_and_run_inline_enforce_hashes_caps_verification_and_origins() {
    let creator = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let mut context = context(funded_accounts([creator, payer, recipient], 10_000_000_000));
    let logger = LogCollector::new_ref();
    context.mollusk.logger = Some(logger.clone());

    let mut b = ProgramBuilder::new();
    b.flags(PROGRAM_FLAG_EMIT_EVENT);
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let from = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let to = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let amt_in = b.input(INPUT_U64, 0);
    let amt = b.load_input(amt_in);
    let disc = b.blob(&2u32.to_le_bytes());
    let cpi = b.cpi(
        sys,
        &[
            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (to, ACCOUNT_WRITABLE),
        ],
        &[Segment::Literal(disc), Segment::Register(DATA_REG_U64, amt)],
    );
    b.invoke(cpi, None);
    let tag = b.blob(b"TEST");
    b.emit_data(&[Segment::Literal(tag), Segment::Register(DATA_REG_U64, amt)]);
    let payload = b.build().unwrap();
    let hash = template_hash(&payload);

    // Upload closable (id 1) and IMMUTABLE (id 2).
    assert!(context
        .process_instruction(&create_template_instruction(creator, 1, &payload))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            2,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload
        ))
        .program_result
        .is_ok());
    let (closable, _) = find_template_pda(&creator, 1);
    let (immutable, _) = find_template_pda(&creator, 2);

    let metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(payer, true),
        AccountMeta::new(recipient, false),
    ];

    // RunChecked: exact hash & matching safety caps succeeds.
    let ok = context.process_instruction(&run_checked_instruction(
        immutable,
        hash,
        CAP_IMMUTABLE | CAP_NO_SELF_REENTRY,
        metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert!(ok.program_result.is_ok(), "{ok:#?}");

    // Mismatched hash -> HashMismatch (6008).
    let mut wrong_hash = hash;
    wrong_hash[31] ^= 0x80;
    let bad_h = context.process_instruction(&run_checked_instruction(
        immutable,
        wrong_hash,
        CAP_IMMUTABLE,
        metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(decode_kind(&bad_h), Some(HASH_MISMATCH), "{bad_h:#?}");

    // Requiring CAP_IMMUTABLE on closable template -> CapabilityMismatch (6009).
    let bad_c1 = context.process_instruction(&run_checked_instruction(
        closable,
        hash,
        CAP_IMMUTABLE,
        metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(decode_kind(&bad_c1), Some(CAPABILITY_MISMATCH), "{bad_c1:#?}");

    // Requiring CAP_ZERO_CPI on template with a CPI -> CapabilityMismatch (6009).
    let bad_c2 = context.process_instruction(&run_checked_instruction(
        immutable,
        hash,
        CAP_ZERO_CPI,
        metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(decode_kind(&bad_c2), Some(CAPABILITY_MISMATCH), "{bad_c2:#?}");

    // RunInline: zero-rent execution with NO template account!
    {
        let mut l = logger.borrow_mut();
        l.messages.clear();
        l.bytes_written = 0;
    }
    let before = lamports(&context, recipient);
    let inline_ok = context.process_instruction(&run_inline_instruction(
        &payload,
        metas,
        &2_500u64.to_le_bytes(),
    ));
    assert!(inline_ok.program_result.is_ok(), "{inline_ok:#?}");
    assert_eq!(lamports(&context, recipient), before + 2_500);

    // Verify 2-slice OP_EMIT carries b"INLINE" origin, and 48B BEV2 has origin = 1 & origin_id = [0; 32].
    let mut expected_emit = b"TEST".to_vec();
    expected_emit.extend_from_slice(&2_500u64.to_le_bytes());
    let mut expected_bev2 = b"BEV2".to_vec();
    expected_bev2.extend_from_slice(&[2, 1, 0, 1]);
    expected_bev2.extend_from_slice(&1u64.to_le_bytes());
    expected_bev2.extend_from_slice(&[0u8; 32]);
    assert_eq!(
        program_data_slices(&logger),
        vec![
            vec![b"INLINE".to_vec(), expected_emit],
            vec![expected_bev2],
        ]
    );

    // RunInline rejects invalid/unverified bytecode with exact verifier errors:
    // 1. Legacy BVM1 magic -> InvalidMagic (6102).
    let mut bvm1 = payload.clone();
    bvm1[..4].copy_from_slice(b"BVM1");
    let r1 = context.process_instruction(&run_inline_instruction(&bvm1, vec![], &[]));
    assert_eq!(decode_kind(&r1), Some(INVALID_MAGIC), "{r1:#?}");

    // 2. Zero instructions -> TooManyInstructions (6110).
    let empty_code = ProgramBuilder::new().build().unwrap();
    let r2 = context.process_instruction(&run_inline_instruction(&empty_code, vec![], &[]));
    assert_eq!(decode_kind(&r2), Some(TOO_MANY_INSTRUCTIONS), "{r2:#?}");

    // 3. Uninitialized register -> RegisterNotInitialized (6121).
    let mut uninit = ProgramBuilder::new();
    let reg = uninit.alloc_w64();
    uninit.require(reg);
    let r3 = context.process_instruction(&run_inline_instruction(
        &uninit.build().unwrap(),
        vec![],
        &[],
    ));
    assert_eq!(decode_kind(&r3), Some(REGISTER_NOT_INITIALIZED), "{r3:#?}");
}

// =========================================================================
// 3. Structured IF/ELSE/ENDIF & BREAK_IF
// =========================================================================

#[test]
fn if_else_fixture_nested_branches_and_break_if_execute_on_sbf() {
    let creator = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let first = Pubkey::new_unique();
    let second = Pubkey::new_unique();
    let context = context(funded_accounts(
        [creator, payer, first, second],
        10_000_000_000,
    ));

    // A. TypeScript fixture `if-else-branch.hex`
    let payload = fixture("if-else-branch");
    assert!(context
        .process_instruction(&create_template_instruction(creator, 10, &payload))
        .program_result
        .is_ok());
    let (template, _) = find_template_pda(&creator, 10);
    let metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(payer, true),
        AccountMeta::new(first, false),
        AccountMeta::new(second, false),
    ];

    let mut in_true = vec![1u8];
    in_true.extend_from_slice(&1_000u64.to_le_bytes());
    let r_true = context.process_instruction(&run_instruction(template, metas.clone(), &in_true));
    assert!(r_true.program_result.is_ok(), "{r_true:#?}");
    assert_eq!(lamports(&context, first), 10_000_001_000);
    assert_eq!(lamports(&context, second), 10_000_000_000);
    assert_eq!(r_true.return_data, 1_000u64.to_le_bytes());

    let mut in_false = vec![0u8];
    in_false.extend_from_slice(&1_000u64.to_le_bytes());
    let r_false = context.process_instruction(&run_instruction(template, metas, &in_false));
    assert!(r_false.program_result.is_ok(), "{r_false:#?}");
    assert_eq!(lamports(&context, first), 10_000_001_000);
    assert_eq!(lamports(&context, second), 10_000_002_000);
    assert_eq!(r_false.return_data, 2_000u64.to_le_bytes());

    // B. Nested IF/ELSE (depth 4) + BREAK_IF inside FOREACH (stops when row lamports >= 300).
    let rows: Vec<Pubkey> = (0..5).map(|_| Pubkey::new_unique()).collect();
    for (i, r) in rows.iter().enumerate() {
        context.account_store.borrow_mut().insert(
            *r,
            Account::new((i as u64 + 1) * 100, 0, &system_program::id()),
        );
    }
    let mut b = ProgramBuilder::new();
    let row = b.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
    b.batch(5, 1);
    let stop_at_in = b.input(INPUT_U64, 0);
    let stop_at = b.load_input(stop_at_in);
    let sum = b.const_u64(0);
    let bonus = b.const_u64(1);
    let t = b.const_bool(true);
    b.mark_carry_limits();
    b.for_each(|body| {
        let lam = body.account_lamports(row);
        let should_stop = body.cmp64(CMP_GTE, lam, stop_at);
        // BREAK_IF nested inside 4 levels of IF/ELSE.
        body.if_then(t, |l1| {
            l1.if_then(t, |l2| {
                l2.if_then(t, |l3| {
                    l3.if_then(should_stop, |l4| {
                        l4.break_if(t);
                    });
                });
            });
        });
        let next = body.alu64(ALU64_ADD_U64, sum, lam);
        let next2 = body.alu64(ALU64_ADD_U64, next, bonus);
        body.mov(BANK_W64, sum, next2);
    });
    b.set_return_data(&[Segment::Register(DATA_REG_U64, sum)]);
    let nested_payload = b.build().unwrap();
    assert!(context
        .process_instruction(&create_template_instruction(creator, 11, &nested_payload))
        .program_result
        .is_ok());
    let (nested_tpl, _) = find_template_pda(&creator, 11);
    let row_metas: Vec<AccountMeta> = rows
        .iter()
        .map(|k| AccountMeta::new_readonly(*k, false))
        .collect();
    // Rows are [100, 200, 300, 400, 500]; stop_at = 300 sums rows 0 and 1 => (100+1)+(200+1) = 302.
    let res = context.process_instruction(&run_instruction(
        nested_tpl,
        row_metas,
        &300u64.to_le_bytes(),
    ));
    assert!(res.program_result.is_ok(), "{res:#?}");
    assert_eq!(res.return_data, 302u64.to_le_bytes());
}

// =========================================================================
// 4. CAPTURE_RETURN_DATA (multi-field), READ_BYTES, SLICE_BYTES
// =========================================================================

#[test]
fn capture_return_data_read_bytes_and_slice_bytes_multi_field_and_errors() {
    let creator = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let mut accounts = funded_accounts([creator], 10_000_000_000);
    accounts.insert(
        mint,
        token::create_account_for_mint(Mint {
            mint_authority: COption::None,
            supply: 0,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        }),
    );
    let context = context_with_probe(accounts);

    // A. TypeScript fixture `capture-return-data.hex`
    let cap_fix = fixture("capture-return-data");
    assert!(context
        .process_instruction(&create_template_instruction(creator, 20, &cap_fix))
        .program_result
        .is_ok());
    let (cap_tpl, _) = find_template_pda(&creator, 20);
    let fix_res = context.process_instruction(&run_instruction(
        cap_tpl,
        vec![
            AccountMeta::new_readonly(token::ID, false),
            AccountMeta::new_readonly(mint, false),
        ],
        &[],
    ));
    assert!(fix_res.program_result.is_ok(), "{fix_res:#?}");

    // B. Multi-field capture from probe SET_RETURN + sequential second capture + READ_BYTES & SLICE_BYTES.
    let expected_pk = [0xAB; 32];
    let mut ret_payload = vec![probe::SET_RETURN];
    ret_payload.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes()); // offset 0..8
    ret_payload.extend_from_slice(&(-42i32).to_le_bytes()); // offset 8..12
    ret_payload.push(1u8); // offset 12 (bool = true)
    ret_payload.extend_from_slice(&[0u8; 3]); // padding 13..16
    ret_payload.extend_from_slice(&expected_pk); // offset 16..48

    let mut second_ret = vec![probe::SET_RETURN];
    second_ret.extend_from_slice(b"HELLO_BVM2");

    let mut b = ProgramBuilder::new();
    let pr = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let dyn_off_in = b.input(INPUT_U64, 0);
    let dyn_len_in = b.input(INPUT_U64, 0);
    let dyn_off = b.load_input(dyn_off_in);
    let dyn_len = b.load_input(dyn_len_in);
    let blob1 = b.blob(&ret_payload);
    let blob2 = b.blob(&second_ret);
    let cpi1 = b.cpi(pr, &[], &[Segment::Literal(blob1)]);
    let cpi2 = b.cpi(pr, &[], &[Segment::Literal(blob2)]);
    b.invoke(cpi1, None);
    let cap1 = b.capture_return_data(Some(pr));
    // Second CPI + capture must NOT clobber `cap1`!
    b.invoke(cpi2, None);
    let cap2 = b.capture_return_data(Some(pr));

    let f_u64 = b.read_bytes(READ_U64, cap1, 0);
    let f_i32 = b.read_bytes_dyn(READ_I32, cap1, dyn_off);
    let f_bool = b.read_bytes(READ_BOOL, cap1, 12);
    let f_pk = b.read_bytes(READ_PUBKEY, cap1, 16);
    let s1 = b.slice_bytes(cap1, 16, 4);
    let s2 = b.slice_bytes_dyn(cap2, dyn_off, dyn_len);

    let want_u64 = b.const_u64(0x1122_3344_5566_7788);
    let want_i32 = b.const_i64(-42);
    let want_pk = b.const_pubkey(expected_pk);
    let want_s1 = b.const_bytes(&[0xAB; 4]);
    let want_s2 = b.const_bytes(b"M2");

    let c1 = b.cmp64(CMP_EQ, f_u64, want_u64);
    let c2 = b.cmp64(CMP_EQ | CMP_FLAG_SIGNED, f_i32, want_i32);
    let c3 = b.eq_fixed(false, false, f_pk, want_pk);
    let c4 = b.eq_fixed(true, false, s1, want_s1);
    let c5 = b.eq_fixed(true, false, s2, want_s2);
    for cond in [c1, c2, f_bool, c3, c4, c5] {
        b.require(cond);
    }
    let multi_payload = b.build().unwrap();
    assert!(context
        .process_instruction(&create_template_instruction(creator, 21, &multi_payload))
        .program_result
        .is_ok());
    let (multi_tpl, _) = find_template_pda(&creator, 21);

    // dyn_off = 8 (i32 at 8 in cap1, "M2" at 8..10 in cap2), dyn_len = 2 -> all checks pass!
    let mut in_ok = 8u64.to_le_bytes().to_vec();
    in_ok.extend_from_slice(&2u64.to_le_bytes());
    let res_ok = context.process_instruction(&run_instruction(
        multi_tpl,
        vec![AccountMeta::new_readonly(PROBE_ID, false)],
        &in_ok,
    ));
    assert!(res_ok.program_result.is_ok(), "{res_ok:#?}");

    // Out-of-bounds SLICE_BYTES -> BytesOutOfRange (6027).
    let mut in_oob = 8u64.to_le_bytes().to_vec();
    in_oob.extend_from_slice(&99u64.to_le_bytes());
    let res_oob = context.process_instruction(&run_instruction(
        multi_tpl,
        vec![AccountMeta::new_readonly(PROBE_ID, false)],
        &in_oob,
    ));
    assert_eq!(decode_kind(&res_oob), Some(BYTES_OUT_OF_RANGE), "{res_oob:#?}");

    // C. expected_prog mismatch -> ReturnDataMismatch (6022); empty return -> MissingReturnData (6021);
    // invalid bool byte in READ_BYTES -> InvalidBoolData (6015).
    let mut b_mis = ProgramBuilder::new();
    let pr_m = b_mis.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let wrong_prog = b_mis.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let sb = b_mis.blob(&second_ret);
    let cpi_m = b_mis.cpi(pr_m, &[], &[Segment::Literal(sb)]);
    b_mis.invoke(cpi_m, None);
    let _ = b_mis.capture_return_data(Some(wrong_prog));
    let mis_res = context.process_instruction(&run_inline_instruction(
        &b_mis.build().unwrap(),
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
        &[],
    ));
    assert_eq!(
        decode_kind(&mis_res),
        Some(RETURN_DATA_MISMATCH),
        "{mis_res:#?}"
    );

    let mut b_empty = ProgramBuilder::new();
    let pr_e = b_empty.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let nb = b_empty.blob(&[probe::NOOP]);
    let cpi_e = b_empty.cpi(pr_e, &[], &[Segment::Literal(nb)]);
    b_empty.invoke(cpi_e, None);
    let _ = b_empty.capture_return_data(None);
    let empty_res = context.process_instruction(&run_inline_instruction(
        &b_empty.build().unwrap(),
        vec![AccountMeta::new_readonly(PROBE_ID, false)],
        &[],
    ));
    assert_eq!(
        decode_kind(&empty_res),
        Some(MISSING_RETURN_DATA),
        "{empty_res:#?}"
    );

    let mut b_bool = ProgramBuilder::new();
    let bad_b = b_bool.const_bytes(&[2u8]);
    let flag = b_bool.read_bytes(READ_BOOL, bad_b, 0);
    b_bool.require(flag);
    let bool_res =
        context.process_instruction(&run_inline_instruction(&b_bool.build().unwrap(), vec![], &[]));
    assert_eq!(
        decode_kind(&bool_res),
        Some(INVALID_BOOL_DATA),
        "{bool_res:#?}"
    );
}

// =========================================================================
// 5. SHA256 & VERIFY_MERKLE (sorted & positional, depths 0..=4)
// =========================================================================

#[test]
fn sha256_and_verify_merkle_sorted_and_positional_modes() {
    let creator = Pubkey::new_unique();
    let caller = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let context = context(funded_accounts([creator, caller, recipient], 10_000_000_000));

    // A. TypeScript fixture `merkle-allowlist.hex` (patch placeholder root `[0xaa; 32]`).
    let raw_fix = fixture("merkle-allowlist");
    let leaf = solana_sha256_hasher::hashv(&[b"BVM2LEAF", caller.as_ref()]).to_bytes();
    let sib = [0x33u8; 32];
    let (lo, hi) = if leaf <= sib { (leaf, sib) } else { (sib, leaf) };
    let root = solana_sha256_hasher::hashv(&[&lo, &hi]).to_bytes();
    let mut patched = raw_fix.clone();
    let pos = patched
        .windows(32)
        .position(|w| w == [0xaa; 32])
        .expect("placeholder root [0xaa; 32]");
    patched[pos..pos + 32].copy_from_slice(&root);

    assert!(context
        .process_instruction(&create_template_instruction(creator, 30, &patched))
        .program_result
        .is_ok());
    let (merkle_tpl, _) = find_template_pda(&creator, 30);
    let metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(caller, true),
        AccountMeta::new(recipient, false),
    ];
    let mut valid_in = (32u16).to_le_bytes().to_vec();
    valid_in.extend_from_slice(&sib);
    valid_in.extend_from_slice(&500u64.to_le_bytes());
    let ok = context.process_instruction(&run_instruction(merkle_tpl, metas.clone(), &valid_in));
    assert!(ok.program_result.is_ok(), "{ok:#?}");
    assert_eq!(lamports(&context, recipient), 10_000_000_500);

    let mut bad_in = valid_in.clone();
    bad_in[5] ^= 1;
    let bad = context.process_instruction(&run_instruction(merkle_tpl, metas, &bad_in));
    assert_eq!(decode_kind(&bad), Some(REQUIREMENT_FAILED), "{bad:#?}");

    // B. Sorted & positional Merkle proofs across depths 0..=4 + invalid proof shapes returning false.
    let build_merkle = |positional: bool, root_bytes: [u8; 32]| {
        let mut b = ProgramBuilder::new();
        let leaf_in = b.input(INPUT_BYTES, 32);
        let proof_in = b.input(INPUT_BYTES, 256);
        let expect_in = b.input(INPUT_BOOL, 0);
        let leaf_raw = b.load_input(leaf_in);
        let leaf_hash = b.sha256(&[Segment::Register(DATA_REG_BYTES, leaf_raw)]);
        let root_reg = b.const_pubkey(root_bytes);
        let proof_reg = b.load_input(proof_in);
        let expect = b.load_input(expect_in);
        let verified = b.verify_merkle(positional, leaf_hash, root_reg, proof_reg);
        let matches = b.cmp64(CMP_EQ | CMP_FLAG_BOOL, verified, expect);
        b.require(matches);
        b.build().unwrap()
    };
    let encode_case = |leaf_raw: &[u8], proof: &[u8], expect_ok: bool| {
        let mut out = (leaf_raw.len() as u16).to_le_bytes().to_vec();
        out.extend_from_slice(leaf_raw);
        out.extend_from_slice(&(proof.len() as u16).to_le_bytes());
        out.extend_from_slice(proof);
        out.push(u8::from(expect_ok));
        out
    };

    let raw_leaf = b"member-42";
    let h0 = solana_sha256_hasher::hash(raw_leaf).to_bytes();

    // Depth 0 (leaf == root) for both modes.
    for positional in [false, true] {
        let prog = build_merkle(positional, h0);
        assert!(context
            .process_instruction(&run_inline_instruction(
                &prog,
                vec![],
                &encode_case(raw_leaf, &[], true),
            ))
            .program_result
            .is_ok());
        assert!(context
            .process_instruction(&run_inline_instruction(
                &prog,
                vec![],
                &encode_case(b"other", &[], false),
            ))
            .program_result
            .is_ok());
    }

    // Depth 4 positional (sides [0, 1, 0, 1]) + invalid side byte `2` + misaligned length.
    let sibs = [[0x11u8; 32], [0x22; 32], [0x33; 32], [0x44; 32]];
    let sides = [0u8, 1, 0, 1];
    let mut cur = h0;
    let mut pos_proof = Vec::new();
    for (sib, side) in sibs.iter().zip(sides) {
        pos_proof.push(side);
        pos_proof.extend_from_slice(sib);
        // Spec §5.3: side=0 => sha256(sib || h), side=1 => sha256(h || sib).
        cur = if side == 0 {
            solana_sha256_hasher::hashv(&[sib, &cur]).to_bytes()
        } else {
            solana_sha256_hasher::hashv(&[&cur, sib]).to_bytes()
        };
    }
    let pos_prog = build_merkle(true, cur);
    assert!(context
        .process_instruction(&run_inline_instruction(
            &pos_prog,
            vec![],
            &encode_case(raw_leaf, &pos_proof, true),
        ))
        .program_result
        .is_ok());
    // Invalid side byte 2 returns false (does not error!).
    let mut bad_side = pos_proof.clone();
    bad_side[0] = 2;
    assert!(context
        .process_instruction(&run_inline_instruction(
            &pos_prog,
            vec![],
            &encode_case(raw_leaf, &bad_side, false),
        ))
        .program_result
        .is_ok());
    // Non-multiple-of-33 length returns false.
    assert!(context
        .process_instruction(&run_inline_instruction(
            &pos_prog,
            vec![],
            &encode_case(raw_leaf, &[0u8; 17], false),
        ))
        .program_result
        .is_ok());
}

// =========================================================================
// 6. SIGNED_DELTA (all 4 modes + overflow)
// =========================================================================

#[test]
fn signed_delta_all_four_modes_and_overflow() {
    let creator = Pubkey::new_unique();
    let source = Pubkey::new_unique();
    let destination = Pubkey::new_unique();
    let context = context(funded_accounts(
        [creator, source, destination],
        10_000_000_000,
    ));

    // A. TypeScript fixture `signed-delta.hex`
    let payload = fixture("signed-delta");
    assert!(context
        .process_instruction(&create_template_instruction(creator, 40, &payload))
        .program_result
        .is_ok());
    let (tpl, _) = find_template_pda(&creator, 40);
    let metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(source, true),
        AccountMeta::new(destination, false),
    ];
    let ok = context.process_instruction(&run_instruction(
        tpl,
        metas.clone(),
        &(-5_000i64).to_le_bytes(),
    ));
    assert!(ok.program_result.is_ok(), "{ok:#?}");
    assert_eq!(ok.return_data, (-5_000i64).to_le_bytes());

    let fail = context.process_instruction(&run_instruction(
        tpl,
        metas,
        &(-4_999i64).to_le_bytes(),
    ));
    assert_eq!(decode_kind(&fail), Some(REQUIREMENT_FAILED), "{fail:#?}");

    // B. All 4 modes (positive & negative without unsigned underflow!).
    let mut b = ProgramBuilder::new();
    let u_small = b.const_u64(100);
    let u_big = b.const_u64(250);
    let u_max = b.const_u64(u64::MAX);
    let u_zero = b.const_u64(0);
    let i_neg = b.const_i64(i64::MIN);
    let i_pos = b.const_i64(i64::MAX);
    let w_low = b.const_u128(10);
    let w_high = b.const_u128(1_000_000_000_000_000_000_000u128);

    // 1. DELTA_U64_TO_I64: 100 - 250 = -150
    let d1 = b.signed_delta(DELTA_U64_TO_I64, u_small, u_big);
    // 2. DELTA_U64_TO_I128: u64::MAX - 0 = +(2^64 - 1) and 0 - u64::MAX = -(2^64 - 1)
    let d2_pos = b.signed_delta(DELTA_U64_TO_I128, u_max, u_zero);
    let d2_neg = b.signed_delta(DELTA_U64_TO_I128, u_zero, u_max);
    let d2_sum = b.alu128(ALU128_ADD_I128, d2_pos, d2_neg);
    // 3. DELTA_I64_TO_I128: i64::MAX - i64::MIN = +(2^64 - 1) without i64 overflow!
    let d3 = b.signed_delta(DELTA_I64_TO_I128, i_pos, i_neg);
    // 4. DELTA_U128_TO_I128: 10 - 1e21 = -(1e21 - 10)
    let d4 = b.signed_delta(DELTA_U128_TO_I128, w_low, w_high);

    b.set_return_data(&[
        Segment::Register(DATA_REG_I64, d1),
        Segment::Register(DATA_REG_I128, d2_sum),
        Segment::Register(DATA_REG_I128, d3),
        Segment::Register(DATA_REG_I128, d4),
    ]);
    let res = context.process_instruction(&run_inline_instruction(&b.build().unwrap(), vec![], &[]));
    assert!(res.program_result.is_ok(), "{res:#?}");
    let mut expected = (-150i64).to_le_bytes().to_vec();
    expected.extend_from_slice(&0i128.to_le_bytes());
    expected.extend_from_slice(&(i128::from(i64::MAX) - i128::from(i64::MIN)).to_le_bytes());
    expected.extend_from_slice(&(10i128 - 1_000_000_000_000_000_000_000i128).to_le_bytes());
    assert_eq!(res.return_data, expected);

    // C. DELTA_U64_TO_I64 overflow: u64::MAX - 0 does not fit in i64 -> ArithmeticOverflow (6016).
    let mut bo = ProgramBuilder::new();
    let max_u = bo.const_u64(u64::MAX);
    let z = bo.const_u64(0);
    let _ = bo.signed_delta(DELTA_U64_TO_I64, max_u, z);
    let ov = context.process_instruction(&run_inline_instruction(&bo.build().unwrap(), vec![], &[]));
    assert_eq!(decode_kind(&ov), Some(ARITHMETIC_OVERFLOW), "{ov:#?}");
}

// =========================================================================
// 7. REVALIDATE_ACCOUNT & DYNAMIC_WRITABLE
// =========================================================================

#[test]
fn revalidate_account_catches_post_cpi_shrink_and_disc_mutation_and_dynamic_writable() {
    let creator = Pubkey::new_unique();
    let target = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let tok_dest = Pubkey::new_unique();
    let disc: [u8; 8] = *b"ANCHOR01";

    let make_target = || {
        let mut a = Account::new(5_000_000, 32, &PROBE_ID);
        a.data[..8].copy_from_slice(&disc);
        a
    };
    let mut accounts = funded_accounts([creator, payer], 10_000_000_000);
    accounts.insert(target, make_target());
    accounts.insert(tok_dest, Account::new(2_039_280, 165, &TOKEN_2022));
    let context = context_with_probe(accounts);

    // A. TypeScript fixture `revalidate-account.hex` (2-owner [TOKEN, TOKEN_2022]).
    let fix = fixture("revalidate-account");
    assert!(context
        .process_instruction(&create_template_instruction(creator, 50, &fix))
        .program_result
        .is_ok());
    let (fix_tpl, _) = find_template_pda(&creator, 50);
    let fix_ok = context.process_instruction(&run_instruction(
        fix_tpl,
        vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(payer, true),
            AccountMeta::new(tok_dest, false),
        ],
        &100u64.to_le_bytes(),
    ));
    assert!(fix_ok.program_result.is_ok(), "{fix_ok:#?}");

    // B. Probe mutates `target`: shrink < 32 or overwrite disc -> REVALIDATE_ACCOUNT fails 6023!
    let mut b = ProgramBuilder::new();
    let pr = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let acct = b.account_full(
        ACCOUNT_WRITABLE,
        None,
        Some(PROBE_ID.to_bytes()),
        None,
        32,
        Some((0, &disc)),
    );
    let cmd_in = b.input(INPUT_BYTES, 16);
    let cmd = b.load_input(cmd_in);
    let cpi = b.cpi(
        pr,
        &[(acct, ACCOUNT_WRITABLE)],
        &[Segment::Register(DATA_REG_BYTES, cmd)],
    );
    b.set_cpi_max_data_len(cpi, 16);
    b.invoke(cpi, None);
    b.revalidate_account(acct);
    let payload = b.build().unwrap();
    assert!(context
        .process_instruction(&create_template_instruction(creator, 51, &payload))
        .program_result
        .is_ok());
    let (reval_tpl, _) = find_template_pda(&creator, 51);
    let run_cmd = |cmd_bytes: &[u8]| {
        context
            .account_store
            .borrow_mut()
            .insert(target, make_target());
        let mut inp = (cmd_bytes.len() as u16).to_le_bytes().to_vec();
        inp.extend_from_slice(cmd_bytes);
        context.process_instruction(&run_instruction(
            reval_tpl,
            vec![
                AccountMeta::new_readonly(PROBE_ID, false),
                AccountMeta::new(target, false),
            ],
            &inp,
        ))
    };

    // Benign WRITE_FIRST preserves disc @ 0..8 and writes bytes 8..11 -> passes REVALIDATE_ACCOUNT!
    let mut benign = vec![probe::WRITE_FIRST];
    benign.extend_from_slice(&disc);
    benign.extend_from_slice(b"OK!");
    let benign_res = run_cmd(&benign);
    assert!(benign_res.program_result.is_ok(), "{benign_res:#?}");

    // Malicious WRITE_FIRST overwriting disc at offset 0 -> AccountConstraintFailed (6023).
    let mut clobber_disc = vec![probe::WRITE_FIRST];
    clobber_disc.extend_from_slice(b"EVIL");
    assert_eq!(
        decode_kind(&run_cmd(&clobber_disc)),
        Some(ACCOUNT_CONSTRAINT_FAILED)
    );

    // Malicious RESIZE_FIRST shrinking account to 4 * 4 = 16 bytes (< 32) -> AccountConstraintFailed (6023).
    let shrink = vec![probe::RESIZE_FIRST, 4u8];
    assert_eq!(
        decode_kind(&run_cmd(&shrink)),
        Some(ACCOUNT_CONSTRAINT_FAILED)
    );

    // C. DYNAMIC_WRITABLE + META_IS_WRITABLE.
    let mut bd = ProgramBuilder::new();
    let pr_d = bd.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let dyn_acct = bd.account(ACCOUNT_DYNAMIC_WRITABLE, None, None, 0);
    let noop = bd.blob(&[probe::NOOP]);
    let cpi_d = bd.cpi(
        pr_d,
        &[(dyn_acct, ACCOUNT_DYNAMIC_WRITABLE)],
        &[Segment::Literal(noop)],
    );
    bd.invoke(cpi_d, None);
    let is_w = bd.account_is_writable(dyn_acct);
    bd.set_return_data(&[Segment::Register(
        ballista_common::template::DATA_REG_BOOL,
        is_w,
    )]);
    let dyn_payload = bd.build().unwrap();

    let ro = context.process_instruction(&run_inline_instruction(
        &dyn_payload,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(target, false),
        ],
        &[],
    ));
    assert!(ro.program_result.is_ok(), "{ro:#?}");
    assert_eq!(ro.return_data, vec![0]);

    let rw = context.process_instruction(&run_inline_instruction(
        &dyn_payload,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new(target, false),
        ],
        &[],
    ));
    assert!(rw.program_result.is_ok(), "{rw:#?}");
    assert_eq!(rw.return_data, vec![1]);
}

// =========================================================================
// 8. ALL 7 Caller-Attached Lighthouse v2 Post-Conditions + Malformed Trailers
// =========================================================================

#[test]
fn lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed() {
    let creator = Pubkey::new_unique();
    let ata_payer = Pubkey::new_unique();
    let user = Pubkey::new_unique();
    let attacker = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let user_ata = Pubkey::new_unique();
    let recipient_ata = Pubkey::new_unique();
    let fresh_owner = Pubkey::new_unique();
    let (fresh_ata, _) = associated_token::create_account_for_associated_token_account(
        token_account_state(mint, fresh_owner, 0),
    );
    let data_acct = Pubkey::new_unique();

    let mut accounts = funded_accounts(
        [creator, ata_payer, user, attacker, recipient, fresh_owner],
        10_000_000_000,
    );
    accounts.insert(
        mint,
        token::create_account_for_mint(Mint {
            mint_authority: COption::Some(user),
            supply: 10_000_000,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        }),
    );
    accounts.insert(
        user_ata,
        token::create_account_for_token_account(token_account_state(mint, user, 1_000_000)),
    );
    accounts.insert(
        recipient_ata,
        token::create_account_for_token_account(token_account_state(mint, recipient, 0)),
    );
    let mut d = Account::new(2_000_000, 32, &PROBE_ID);
    d.data[4..12].copy_from_slice(b"DEAD_BEE");
    accounts.insert(data_acct, d);
    let context = context_with_probe(accounts);

    // ---- 1 & 2: PC_SOL_MIN_DELTA & PC_SOL_MAX_DEBIT (plus Run, RunChecked, RunInline) ----
    let sol_tpl_bytes = system_transfer_template(None, false);
    let sol_hash = template_hash(&sol_tpl_bytes);
    assert!(context
        .process_instruction(&create_template_instruction(creator, 60, &sol_tpl_bytes))
        .program_result
        .is_ok());
    let (sol_tpl, _) = find_template_pda(&creator, 60);
    let sol_metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(user, true),
        AccountMeta::new(recipient, false),
    ];

    let make_sol_run_data = |amount: u64, conds: &[PostCondition<'_>]| {
        let mut data = amount.to_le_bytes().to_vec();
        data.extend_from_slice(&encode_post_conditions(conds).unwrap());
        data
    };

    // Passing on Run, RunChecked, and RunInline.
    let good_conds = [
        PostCondition::SolMaxDebit {
            account_index: 1,
            max_debit: 5_000,
        },
        PostCondition::SolMinDelta {
            account_index: 1,
            min_delta: -5_000,
        },
        PostCondition::SolMinDelta {
            account_index: 2,
            min_delta: 5_000,
        },
        PostCondition::AccountOwnerIs {
            account_index: 2,
            expected_owner: &SYSTEM_PROGRAM_ADDRESS,
        },
    ];
    let good_data = make_sol_run_data(5_000, &good_conds);
    let mut run_accts = vec![AccountMeta::new_readonly(sol_tpl, false)];
    run_accts.extend(sol_metas.clone());
    assert!(context
        .process_instruction(&Instruction {
            program_id: ID,
            accounts: run_accts.clone(),
            data: encode_run(RunFlags::HAS_TRAILER, &good_data),
        })
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&Instruction {
            program_id: ID,
            accounts: run_accts.clone(),
            data: encode_run_checked(RunFlags::HAS_TRAILER, &sol_hash, 0, &good_data),
        })
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&Instruction {
            program_id: ID,
            accounts: sol_metas.clone(),
            data: encode_run_inline(RunFlags::HAS_TRAILER, &sol_tpl_bytes, &good_data),
        })
        .program_result
        .is_ok());

    // Failing SolMaxDebit at index 0 -> (6032, 0); failing SolMinDelta at index 2 -> (6032, 2);
    // failing AccountOwnerIs at index 3 -> (6032, 3).
    let fail_debit = make_sol_run_data(
        5_000,
        &[PostCondition::SolMaxDebit {
            account_index: 1,
            max_debit: 4_999,
        }],
    );
    let r_debit = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: run_accts.clone(),
        data: encode_run(RunFlags::HAS_TRAILER, &fail_debit),
    });
    assert_eq!(custom_code(&r_debit), Some((0 << 16) | POST_CONDITION_FAILED));

    let fail_delta_idx2 = make_sol_run_data(
        5_000,
        &[
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 5_000,
            },
            PostCondition::SolMinDelta {
                account_index: 1,
                min_delta: -5_000,
            },
            PostCondition::SolMinDelta {
                account_index: 2,
                min_delta: 5_001,
            },
        ],
    );
    let r_delta = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: run_accts.clone(),
        data: encode_run(RunFlags::HAS_TRAILER, &fail_delta_idx2),
    });
    assert_eq!(custom_code(&r_delta), Some((2 << 16) | POST_CONDITION_FAILED));

    let wrong_owner = [0x99; 32];
    let fail_owner_idx3 = make_sol_run_data(
        5_000,
        &[
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 5_000,
            },
            PostCondition::SolMinDelta {
                account_index: 2,
                min_delta: 5_000,
            },
            PostCondition::AccountOwnerIs {
                account_index: 1,
                expected_owner: &SYSTEM_PROGRAM_ADDRESS,
            },
            PostCondition::AccountOwnerIs {
                account_index: 2,
                expected_owner: &wrong_owner,
            },
        ],
    );
    let r_owner = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: run_accts.clone(),
        data: encode_run(RunFlags::HAS_TRAILER, &fail_owner_idx3),
    });
    assert_eq!(custom_code(&r_owner), Some((3 << 16) | POST_CONDITION_FAILED));

    // ---- 3 & 4: PC_TOKEN_MIN_DELTA (including newly created ATA!) & PC_TOKEN_MAX_DEBIT ----
    let ata_xfer_bytes = ata_then_transfer_template(1);
    let ata_metas = vec![
        AccountMeta::new_readonly(associated_token::ID, false),
        AccountMeta::new_readonly(token::ID, false),
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(ata_payer, true),
        AccountMeta::new(user_ata, false), // index 4
        AccountMeta::new_readonly(user, true),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(fresh_owner, false),
        AccountMeta::new(fresh_ata, false), // index 8 (starts empty / system-owned -> pre = 0!)
    ];
    let tok_ok_conds = [
        PostCondition::TokenMaxDebit {
            account_index: 4,
            max_debit: 25_000,
        },
        PostCondition::TokenAuthorityUnchanged { account_index: 4 },
        PostCondition::TokenMinDelta {
            account_index: 8,
            min_delta: 25_000,
        },
    ];
    let mut tok_ok_data = 25_000u64.to_le_bytes().to_vec();
    tok_ok_data.extend_from_slice(&encode_post_conditions(&tok_ok_conds).unwrap());
    let r_tok_ok = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: ata_metas.clone(),
        data: encode_run_inline(RunFlags::HAS_TRAILER, &ata_xfer_bytes, &tok_ok_data),
    });
    assert!(r_tok_ok.program_result.is_ok(), "{r_tok_ok:#?}");

    // Failing TokenMaxDebit (index 0) and TokenMinDelta (index 1) on existing ATA.
    let mut tok_fail_debit = 25_000u64.to_le_bytes().to_vec();
    tok_fail_debit.extend_from_slice(
        &encode_post_conditions(&[PostCondition::TokenMaxDebit {
            account_index: 4,
            max_debit: 24_999,
        }])
        .unwrap(),
    );
    let r_tfd = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: ata_metas.clone(),
        data: encode_run_inline(RunFlags::HAS_TRAILER, &ata_xfer_bytes, &tok_fail_debit),
    });
    assert_eq!(custom_code(&r_tfd), Some((0 << 16) | POST_CONDITION_FAILED));

    let mut tok_fail_min = 25_000u64.to_le_bytes().to_vec();
    tok_fail_min.extend_from_slice(
        &encode_post_conditions(&[
            PostCondition::TokenMaxDebit {
                account_index: 4,
                max_debit: 25_000,
            },
            PostCondition::TokenMinDelta {
                account_index: 8,
                min_delta: 25_001,
            },
        ])
        .unwrap(),
    );
    let r_tfm = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: ata_metas,
        data: encode_run_inline(RunFlags::HAS_TRAILER, &ata_xfer_bytes, &tok_fail_min),
    });
    assert_eq!(custom_code(&r_tfm), Some((1 << 16) | POST_CONDITION_FAILED));

    // ---- 5: PC_TOKEN_AUTHORITY_UNCHANGED catching SPL::Approve AND SPL::SetAuthority hijacks ----
    // 5a. Malicious template executes SPL::Approve (zero debit! sets delegate = attacker).
    let mut b_approve = ProgramBuilder::new();
    let tok_p = b_approve.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(token::ID.to_bytes()),
        None,
        0,
    );
    let src_t = b_approve.account(ACCOUNT_WRITABLE, None, Some(token::ID.to_bytes()), 165);
    let del_t = b_approve.account(ACCOUNT_STRICT_READONLY, None, None, 0);
    let own_t = b_approve.account(ACCOUNT_SIGNER | ACCOUNT_STRICT_READONLY, None, None, 0);
    let mut approve_ix_data = vec![4u8]; // SPL Token Approve tag = 4
    approve_ix_data.extend_from_slice(&500_000u64.to_le_bytes());
    let app_blob = b_approve.blob(&approve_ix_data);
    let app_cpi = b_approve.cpi(
        tok_p,
        &[
            (src_t, ACCOUNT_WRITABLE),
            (del_t, 0),
            (own_t, ACCOUNT_SIGNER),
        ],
        &[Segment::Literal(app_blob)],
    );
    b_approve.invoke(app_cpi, None);
    let approve_prog = b_approve.build().unwrap();
    let approve_metas = vec![
        AccountMeta::new_readonly(token::ID, false),
        AccountMeta::new(user_ata, false), // index 1
        AccountMeta::new_readonly(attacker, false),
        AccountMeta::new_readonly(user, true),
    ];
    // Without TokenAuthorityUnchanged, TokenMaxDebit(0) would NOT catch Approve!
    let only_max_debit = encode_post_conditions(&[PostCondition::TokenMaxDebit {
        account_index: 1,
        max_debit: 0,
    }])
    .unwrap();
    // With TokenAuthorityUnchanged at index 1, SPL::Approve hijack is CAUGHT!
    let with_auth_guard = encode_post_conditions(&[
        PostCondition::TokenMaxDebit {
            account_index: 1,
            max_debit: 0,
        },
        PostCondition::TokenAuthorityUnchanged { account_index: 1 },
    ])
    .unwrap();
    let caught_approve = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: approve_metas.clone(),
        data: encode_run_inline(RunFlags::HAS_TRAILER, &approve_prog, &with_auth_guard),
    });
    assert_eq!(
        custom_code(&caught_approve),
        Some((1 << 16) | POST_CONDITION_FAILED),
        "TokenAuthorityUnchanged must catch SPL::Approve zero-debit hijack: {caught_approve:#?}"
    );
    let _ = only_max_debit;

    // 5b. Malicious template executes SPL::SetAuthority (CloseAccount=3 & AccountOwner=2) -> CAUGHT!
    for authority_type in [2u8, 3u8] {
        let mut b_setauth = ProgramBuilder::new();
        let tp = b_setauth.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some(token::ID.to_bytes()),
            None,
            0,
        );
        let acct_t = b_setauth.account(ACCOUNT_WRITABLE, None, Some(token::ID.to_bytes()), 165);
        let cur_auth =
            b_setauth.account(ACCOUNT_SIGNER | ACCOUNT_STRICT_READONLY, None, None, 0);
        // SPL SetAuthority: [6, authority_type, COption::Some(1), new_authority[32]]
        let mut sa_data = vec![6u8, authority_type, 1u8];
        sa_data.extend_from_slice(attacker.as_ref());
        let sa_blob = b_setauth.blob(&sa_data);
        let sa_cpi = b_setauth.cpi(
            tp,
            &[(acct_t, ACCOUNT_WRITABLE), (cur_auth, ACCOUNT_SIGNER)],
            &[Segment::Literal(sa_blob)],
        );
        b_setauth.invoke(sa_cpi, None);
        let sa_prog = b_setauth.build().unwrap();
        let caught_sa = context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new(user_ata, false),
                AccountMeta::new_readonly(user, true),
            ],
            data: encode_run_inline(RunFlags::HAS_TRAILER, &sa_prog, &with_auth_guard),
        });
        assert_eq!(
            custom_code(&caught_sa),
            Some((1 << 16) | POST_CONDITION_FAILED),
            "TokenAuthorityUnchanged must catch SPL::SetAuthority type={authority_type}: {caught_sa:#?}"
        );
    }

    // ---- 7: PC_ACCOUNT_DATA_EQ ----
    let mut b_data = ProgramBuilder::new();
    b_data.account(ACCOUNT_STRICT_READONLY, None, None, 16);
    let yes = b_data.const_bool(true);
    b_data.require(yes);
    let data_prog = b_data.build().unwrap();

    let data_eq_ok = encode_post_conditions(&[PostCondition::AccountDataEq {
        account_index: 0,
        offset: 4,
        expected: b"DEAD_BEE",
    }])
    .unwrap();
    let r_deq_ok = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![AccountMeta::new_readonly(data_acct, false)],
        data: encode_run_inline(RunFlags::HAS_TRAILER, &data_prog, &data_eq_ok),
    });
    assert!(r_deq_ok.program_result.is_ok(), "{r_deq_ok:#?}");

    let data_eq_fail = encode_post_conditions(&[PostCondition::AccountDataEq {
        account_index: 0,
        offset: 4,
        expected: b"DEAD_BEF",
    }])
    .unwrap();
    let r_deq_fail = context.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![AccountMeta::new_readonly(data_acct, false)],
        data: encode_run_inline(RunFlags::HAS_TRAILER, &data_prog, &data_eq_fail),
    });
    assert_eq!(
        custom_code(&r_deq_fail),
        Some((0 << 16) | POST_CONDITION_FAILED)
    );

    // ---- Malformed Trailers -> InvalidPostCondition (6031) with 0xFFFF or record index ----
    let mut malformed_cases: Vec<(&str, Vec<u8>, u16)> = vec![
        ("empty trailer", vec![], POST_CONDITION_FRAMING_CONTEXT),
        ("count 0", vec![0], POST_CONDITION_FRAMING_CONTEXT),
        ("count 17", vec![17], POST_CONDITION_FRAMING_CONTEXT),
        (
            "trailing byte",
            vec![1, PC_TOKEN_AUTHORITY_UNCHANGED, 0, 0xFF],
            POST_CONDITION_FRAMING_CONTEXT,
        ),
        ("unknown kind at idx 0", vec![1, 99, 0], 0),
        (
            "unknown kind at idx 1",
            vec![2, PC_TOKEN_AUTHORITY_UNCHANGED, 0, 88, 0],
            1,
        ),
        (
            "truncated at idx 1",
            vec![2, PC_TOKEN_AUTHORITY_UNCHANGED, 0, PC_ACCOUNT_DATA_EQ, 0],
            1,
        ),
        (
            "OOB account index at idx 1",
            vec![
                2,
                PC_TOKEN_AUTHORITY_UNCHANGED,
                0,
                PC_TOKEN_AUTHORITY_UNCHANGED,
                5, // only 1 runtime account!
            ],
            1,
        ),
        (
            "zero-len AccountDataEq at idx 0",
            vec![1, PC_ACCOUNT_DATA_EQ, 0, 0, 0, 0],
            0,
        ),
    ];
    for (label, trailer, expected_ctx) in malformed_cases.drain(..) {
        let res = context.process_instruction(&Instruction {
            program_id: ID,
            accounts: vec![AccountMeta::new_readonly(data_acct, false)],
            data: encode_run_inline(RunFlags::HAS_TRAILER, &data_prog, &trailer),
        });
        assert_eq!(
            custom_code(&res),
            Some(((expected_ctx as u32) << 16) | INVALID_POST_CONDITION),
            "malformed case `{label}`: {res:#?}"
        );
    }
}

// =========================================================================
// 9. Security Regressions: P53, P69, P93, P94, Dead Refs, Inlined Modules
// =========================================================================

/// P53: Ballista NEVER signs CPIs as a template PDA or any Ballista PDA. Attempting to pass a
/// template PDA as a signer to a CPI fails privilege validation.
#[test]
fn security_p53_template_cpi_never_signs_as_ballista_pda() {
    let creator = Pubkey::new_unique();
    let context = context_with_probe(funded_accounts([creator], 10_000_000_000));
    let mut b = ProgramBuilder::new();
    let pr = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let victim_pda = b.account(ACCOUNT_SIGNER, None, None, 0);
    let noop = b.blob(&[probe::NOOP]);
    let cpi = b.cpi(pr, &[(victim_pda, ACCOUNT_SIGNER)], &[Segment::Literal(noop)]);
    b.invoke(cpi, None);
    let payload = b.build().unwrap();
    assert!(context
        .process_instruction(&create_template_instruction(creator, 70, &payload))
        .program_result
        .is_ok());
    let (template, _) = find_template_pda(&creator, 70);

    // Passing the template PDA as non-signer fails MissingRequiredSignature (Ballista cannot sign for it).
    let res = context.process_instruction(&run_instruction(
        template,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(template, false),
        ],
        &[],
    ));
    assert_eq!(
        res.program_result,
        mollusk_svm::result::ProgramResult::Failure(
            solana_program_error::ProgramError::MissingRequiredSignature
        ),
        "{res:#?}"
    );
}

/// P69: The running template account is NEVER passed writable to any CPI — including a self-CPI
/// `CloseTemplate` attack attempting to close a closable template mid-run! Blocked with
/// `StrictReadonlyViolation` (6029).
#[test]
fn security_p69_self_cpi_close_template_attack_is_blocked() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));

    let mut b = ProgramBuilder::new();
    let ballista = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(ID.to_bytes()),
        None,
        0,
    );
    let cr = b.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let target_tpl = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let close_ix = b.blob(&encode_close_template());
    let cpi = b.cpi(
        ballista,
        &[
            (cr, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (target_tpl, ACCOUNT_WRITABLE),
        ],
        &[Segment::Literal(close_ix)],
    );
    b.invoke(cpi, None);
    let payload = b.build().unwrap();
    // Closable template (flags = 0).
    assert!(context
        .process_instruction(&create_template_instruction(creator, 71, &payload))
        .program_result
        .is_ok());
    let (template, _) = find_template_pda(&creator, 71);

    // Caller passes `template` WRITABLE in both slot 0 (template account) and runtime slot 2!
    let attack = Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new(template, false),
            AccountMeta::new_readonly(ID, false),
            AccountMeta::new(creator, true),
            AccountMeta::new(template, false),
        ],
        data: encode_run(RunFlags::NONE, &[]),
    };
    let res = context.process_instruction(&attack);
    assert_eq!(
        decode_kind(&res),
        Some(STRICT_READONLY_VIOLATION),
        "self-CPI CloseTemplate on running template must fail 6029: {res:#?}"
    );
    // Template account remains intact and funded.
    assert!(lamports(&context, template) > 0);
}

/// P93: Under mainnet's 10 KiB log truncation cap (`LogCollector::new_ref_with_limit(Some(10_000))`),
/// 2-slice `OP_EMIT` still attributes each recorded event to `template_address` (slice 0) even
/// after noisy pre-logs from earlier instructions in the same transaction.
#[test]
fn security_p93_mainnet_10kib_log_cap_preserves_2slice_template_attribution() {
    let creator = Pubkey::new_unique();
    let mut context = context(funded_accounts([creator], 10_000_000_000));
    let logger = LogCollector::new_ref_with_limit(Some(10_000));
    context.mollusk.logger = Some(logger.clone());

    let mut b = ProgramBuilder::new();
    let tag = b.blob(b"P93!");
    let body = b.const_bytes(&[0x5Au8; 64]);
    let count = b.const_u64(5);
    b.mark_carry_limits();
    b.repeat(count, 5, |loop_b| {
        let idx = loop_b.loop_index();
        loop_b.emit_data(&[
            Segment::Literal(tag),
            Segment::Register(DATA_REG_U64, idx),
            Segment::Register(DATA_REG_BYTES, body),
        ]);
    });
    let payload = b.build().unwrap();
    assert!(context
        .process_instruction(&create_template_instruction(creator, 72, &payload))
        .program_result
        .is_ok());
    let (template, _) = find_template_pda(&creator, 72);

    // Clear logs from create, then run a noisy inline Ballista emit burst (~9 KiB of base64 logs
    // in <20k CU) + our stored P93 template in one tx so the 10 KiB mainnet cap actually truncates
    // mid-run while every recorded P93 OP_EMIT still carries its 32-byte template_address slice!
    {
        let mut l = logger.borrow_mut();
        l.messages.clear();
        l.bytes_written = 0;
        l.limit_warning = false;
    }
    let mut noise_b = ProgramBuilder::new();
    let n_tag = noise_b.blob(b"NOIS");
    let n_body = noise_b.const_bytes(&[b'X'; 680]);
    let n_count = noise_b.const_u64(10);
    noise_b.mark_carry_limits();
    noise_b.repeat(n_count, 10, |lb| {
        lb.emit_data(&[
            Segment::Literal(n_tag),
            Segment::Register(DATA_REG_BYTES, n_body),
        ]);
    });
    let noise_payload = noise_b.build().unwrap();
    let txs = vec![
        run_inline_instruction(&noise_payload, vec![], &[]),
        run_instruction(template, vec![], &[]),
    ];
    let res = context.process_transaction_instructions(&txs);
    assert!(res.program_result.is_ok(), "{res:#?}");
    assert!(
        logger.borrow().limit_warning,
        "expected mainnet 10 KiB log cap to trigger truncation"
    );

    let p93_slices: Vec<Vec<Vec<u8>>> = program_data_slices(&logger)
        .into_iter()
        .filter(|entry| entry.len() == 2 && entry[1].starts_with(b"P93!"))
        .collect();
    assert!(
        !p93_slices.is_empty() && p93_slices.len() < 5,
        "expected partial P93 emits recorded before 10 KiB truncation, got {}",
        p93_slices.len()
    );
    for entry in &p93_slices {
        assert_eq!(entry.len(), 2, "2-slice template-attributed OP_EMIT");
        assert_eq!(entry[0], template.to_bytes());
        assert!(entry[1].starts_with(b"P93!"));
    }
}

/// P94: `pythFreshPriceGate` from `fixtures/protocol-examples.json` enforces the 8-byte Anchor
/// `PriceUpdateV2` discriminator AND rejects `VerificationLevel::Partial` (byte 0 at offset 40)
/// while accepting `VerificationLevel::Full` (byte 1 at offset 40).
#[test]
fn security_p94_pyth_partial_vs_full_verification_level() {
    let examples: serde_json::Value =
        serde_json::from_str(include_str!("../../../../fixtures/protocol-examples.json"))
            .expect("protocol-examples.json");
    let pyth_hex = examples["pythFreshPriceGate"]["payload"]
        .as_str()
        .expect("pythFreshPriceGate payload");
    let payload = decode_hex_str(pyth_hex);
    let view = ProgramView::parse(&payload).expect("parses");
    view.verify(&ID.to_bytes(), 0, None).expect("verifies");

    // Extract the pinned Pyth receiver owner and action program from the template's pubkeys.
    let pyth_owner = Pubkey::new_from_array(view.pubkeys[view.accounts[0].owner_a_index as usize].bytes);
    let action_prog = Pubkey::new_from_array(view.pubkeys[view.accounts[1].address_index as usize].bytes);
    let disc: [u8; 8] = [0x22, 0xf1, 0x23, 0x63, 0x9d, 0x7e, 0xf4, 0xcd];
    let feed_id: [u8; 32] = [0xEF; 32];

    let creator = Pubkey::new_unique();
    let actor = Pubkey::new_unique();
    let mint = Pubkey::new_unique();
    let src_ata = Pubkey::new_unique();
    let dst_ata = Pubkey::new_unique();
    let price_update = Pubkey::new_unique();

    let make_pyth = |verification_level: u8, disc_bytes: [u8; 8]| {
        let mut data = vec![0u8; 134];
        data[0..8].copy_from_slice(&disc_bytes);
        // write_authority @ 8..40
        data[40] = verification_level; // 0 = Partial, 1 = Full
        data[41..73].copy_from_slice(&feed_id); // feed_id
        data[73..81].copy_from_slice(&150_000_000_00i64.to_le_bytes()); // price = 150 * 1e8
        data[81..89].copy_from_slice(&50_000_000u64.to_le_bytes()); // conf
        data[89..93].copy_from_slice(&(-8i32).to_le_bytes()); // exponent
        data[93..101].copy_from_slice(&1_800_000_000i64.to_le_bytes()); // publish_time
        Account {
            lamports: 2_000_000,
            data,
            owner: pyth_owner,
            executable: false,
            rent_epoch: 0,
        }
    };

    let mut mollusk = Mollusk::default();
    mollusk.sysvars.clock.unix_timestamp = 1_800_000_005;
    mollusk.add_program_with_loader_and_elf(&ID, &LOADER_V3, BALLISTA_ELF);
    // Load probe ELF at `action_prog` so the gated action CPI succeeds cleanly when oracle passes.
    let probe_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz-executor/target/deploy/ballista_probe.so"
    );
    let probe_elf = std::fs::read(probe_path).expect("probe ELF");
    mollusk.add_program_with_loader_and_elf(&action_prog, &LOADER_V3, &probe_elf);
    token::add_program(&mut mollusk);

    let mut store = funded_accounts([creator, actor], 10_000_000_000);
    store.insert(
        src_ata,
        token::create_account_for_token_account(token_account_state(mint, actor, 1_000)),
    );
    store.insert(
        dst_ata,
        token::create_account_for_token_account(token_account_state(mint, actor, 0)),
    );
    let context = mollusk.with_context(store);
    assert!(context
        .process_instruction(&create_template_instruction(creator, 73, &payload))
        .program_result
        .is_ok());
    let (template, _) = find_template_pda(&creator, 73);

    // routeArgs: 24 bytes starting with probe::NOOP (0) and platformFeeBps (u16) = 0 at tail.
    let route_args = vec![0u8; 24];
    let mut inputs = vec![0u8]; // 1 accountGroup length = 0
    inputs.extend_from_slice(&feed_id); // feedId: pubkey
    inputs.extend_from_slice(&(-8i32).to_le_bytes()); // exponent: i32
    inputs.extend_from_slice(&30i64.to_le_bytes()); // maximumAge: i64
    inputs.extend_from_slice(&100_000_000u64.to_le_bytes()); // maximumConfidence: u64
    inputs.extend_from_slice(&100_000_000_00i64.to_le_bytes()); // floorPrice: i64
    inputs.extend_from_slice(&200_000_000_00i64.to_le_bytes()); // ceilingPrice: i64
    inputs.extend_from_slice(&(route_args.len() as u16).to_le_bytes());
    inputs.extend_from_slice(&route_args);

    let metas = vec![
        AccountMeta::new_readonly(price_update, false),
        AccountMeta::new_readonly(action_prog, false),
        AccountMeta::new_readonly(token::ID, false),
        AccountMeta::new(actor, true),
        AccountMeta::new(src_ata, false),
        AccountMeta::new(dst_ata, false),
    ];

    // 1. Wrong 8-byte Anchor discriminator -> AccountConstraintFailed (6023) at index 0.
    context
        .account_store
        .borrow_mut()
        .insert(price_update, make_pyth(1, [0x00; 8]));
    let bad_disc =
        context.process_instruction(&run_instruction(template, metas.clone(), &inputs));
    assert_eq!(
        custom_code(&bad_disc),
        Some(ACCOUNT_CONSTRAINT_FAILED),
        "wrong PriceUpdateV2 disc: {bad_disc:#?}"
    );

    // 2. VerificationLevel::Partial (byte 0 at offset 40) -> RequirementFailed (6018) at `priceIsFullyVerified`!
    context
        .account_store
        .borrow_mut()
        .insert(price_update, make_pyth(0, disc));
    let partial =
        context.process_instruction(&run_instruction(template, metas.clone(), &inputs));
    assert_eq!(
        decode_kind(&partial),
        Some(REQUIREMENT_FAILED),
        "Partial Pyth update must be rejected: {partial:#?}"
    );

    // 3. VerificationLevel::Full (byte 1 at offset 40) passes ALL Pyth + fee + signer-group gates
    //    and crosses the CPI boundary into `action_prog` (`probe` receives Jupiter's 8-byte route
    //    discriminator and returns `probe::FAIL_BASE = 0x0fee_d000`, proving the CPI executed!).
    context
        .account_store
        .borrow_mut()
        .insert(price_update, make_pyth(1, disc));
    let full = context.process_instruction(&run_instruction(template, metas, &inputs));
    assert_eq!(
        custom_code(&full),
        Some(0x0fee_d000),
        "Full Pyth update must pass all Ballista gates and invoke action_prog: {full:#?}"
    );
}

/// `verify_references` regression: dead `cpi_accounts` with `0xFF`/`0xFE` (and dead `cpis`,
/// `data_segments`, `consts_u64`, `pubkeys`) are rejected on-chain by `CreateTemplate`.
#[test]
fn security_verify_references_rejects_dead_cpi_accounts_and_table_entries() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));

    // 1. Dead CpiAccountRecord with 0xFF and 0xFE -> InvalidCpiAccount (6116).
    for dead_acct in [0xFFu8, 0xFEu8] {
        let mut b = ProgramBuilder::new();
        let yes = b.const_bool(true);
        b.require(yes);
        b.cpi_accounts_mut().push(CpiAccountRecord {
            account: dead_acct,
            flags: 0,
        });
        let res = context.process_instruction(&create_template_instruction(
            creator,
            80 + dead_acct as u16 % 10,
            &b.build().unwrap(),
        ));
        assert_eq!(
            decode_kind(&res),
            Some(INVALID_CPI_ACCOUNT),
            "dead cpi_account 0x{dead_acct:02x}: {res:#?}"
        );
    }

    // 2. Dead CpiDescriptor -> InvalidCpi (6115).
    let mut b_cpi = ProgramBuilder::new();
    b_cpi.account(ACCOUNT_EXECUTABLE, Some(SYSTEM_PROGRAM_ADDRESS), None, 0);
    let yes = b_cpi.const_bool(true);
    b_cpi.require(yes);
    b_cpi.cpis_mut().push(CpiDescriptor {
        program_account: 0,
        account_group: NO_INDEX,
        account_start_le: [0; 2],
        account_len: 0,
        segment_len: 0,
        segment_start_le: [0; 2],
        max_data_len_le: [0; 2],
        reserved: [0; 2],
    });
    let r_cpi = context.process_instruction(&create_template_instruction(
        creator,
        85,
        &b_cpi.build().unwrap(),
    ));
    assert_eq!(decode_kind(&r_cpi), Some(INVALID_CPI), "{r_cpi:#?}");

    // 3. Dead DataSegment -> InvalidDataSegment (6117).
    let mut b_seg = ProgramBuilder::new();
    let yes = b_seg.const_bool(true);
    b_seg.require(yes);
    let lit = b_seg.blob(&[1]);
    b_seg.segments_mut().push(DataSegment {
        kind: DATA_LITERAL,
        register: NO_INDEX,
        offset_le: lit.0.to_le_bytes(),
        len_le: lit.1.to_le_bytes(),
    });
    let r_seg = context.process_instruction(&create_template_instruction(
        creator,
        86,
        &b_seg.build().unwrap(),
    ));
    assert_eq!(
        decode_kind(&r_seg),
        Some(INVALID_DATA_SEGMENT),
        "{r_seg:#?}"
    );

    // 4. Dead ConstU64 -> InvalidConst (6118).
    let mut b_const = ProgramBuilder::new();
    let yes = b_const.const_bool(true);
    b_const.require(yes);
    b_const.intern_u64(999);
    let r_const = context.process_instruction(&create_template_instruction(
        creator,
        87,
        &b_const.build().unwrap(),
    ));
    assert_eq!(decode_kind(&r_const), Some(INVALID_CONST), "{r_const:#?}");

    // 5. Dead Pubkey -> InvalidPubkey (6119).
    let mut b_pk = ProgramBuilder::new();
    let yes = b_pk.const_bool(true);
    b_pk.require(yes);
    b_pk.pubkeys_mut().push(PubkeyRecord { bytes: [0x12; 32] });
    let r_pk = context.process_instruction(&create_template_instruction(
        creator,
        88,
        &b_pk.build().unwrap(),
    ));
    assert_eq!(decode_kind(&r_pk), Some(INVALID_PUBKEY), "{r_pk:#?}");

    // 6. F8 static WC-CU rejection on FinalizeTemplate (chunked upload).
    let mut b_cu = ProgramBuilder::new();
    let sys = b_cu.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let seed = b_cu.blob(b"bomb");
    let passes = b_cu.const_u64(255);
    b_cu.mark_carry_limits();
    b_cu.repeat(passes, 255, |body| {
        for _ in 0..20 {
            body.derive_pda(sys, &[Segment::Literal(seed)]);
        }
    });
    let cu_payload = b_cu.build().unwrap();
    let cu_hash = template_hash(&cu_payload);
    let (cu_tpl, _) = find_template_pda(&creator, 89);
    assert!(context
        .process_instruction(&begin_template_instruction(
            creator,
            89,
            cu_payload.len() as u32,
            cu_hash
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&write_template_chunk_instruction(
            creator,
            cu_tpl,
            0,
            &cu_payload
        ))
        .program_result
        .is_ok());
    let cu_fin = context.process_instruction(&finalize_template_instruction(creator, cu_tpl));
    assert_eq!(
        decode_kind(&cu_fin),
        Some(EXCESSIVE_COMPUTE_UNITS),
        "{cu_fin:#?}"
    );
}

/// Compile-time inlined modules (`inlinedSplitSellPayout` in `fixtures/protocol-scenarios.json`):
/// parses, verifies with `CAP_NO_SELF_REENTRY` (zero Ballista self-CPIs!), and uploads cleanly
/// in a single transaction on SBF.
#[test]
fn compile_time_inlined_module_verifies_and_uploads_on_sbf() {
    let scenarios: serde_json::Value =
        serde_json::from_str(include_str!("../../../../fixtures/protocol-scenarios.json"))
            .expect("protocol-scenarios.json");
    let inlined_hex = scenarios["inlinedSplitSellPayout"]["payload"]
        .as_str()
        .expect("inlinedSplitSellPayout payload");
    let payload = decode_hex_str(inlined_hex);
    let view = ProgramView::parse(&payload).expect("parses");
    let manifest = view.verify(&ID.to_bytes(), 0, None).expect("verifies");

    // Zero Ballista self-CPI frames: CAP_NO_SELF_REENTRY must be set, and payload stays compact.
    assert_ne!(manifest.cap_flags() & CAP_NO_SELF_REENTRY, 0);
    assert!(payload.len() <= 1_200, "payload len {}", payload.len());
    for cpi in view.cpis {
        let idx = cpi.program_account as usize;
        let pk_idx = view.accounts[idx].address_index as usize;
        assert_ne!(
            view.pubkeys[pk_idx].bytes,
            ID.to_bytes(),
            "inlined module must have zero Ballista self-CPIs"
        );
    }

    // Upload via chunked BeginTemplate + 2x WriteTemplateChunk + FinalizeTemplate on SBF.
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let (template, _) = find_template_pda(&creator, 99);
    let hash = template_hash(&payload);
    let mid = payload.len() / 2;
    assert!(context
        .process_instruction(&begin_template_instruction(
            creator,
            99,
            payload.len() as u32,
            hash,
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&write_template_chunk_instruction(
            creator,
            template,
            0,
            &payload[..mid],
        ))
        .program_result
        .is_ok());
    assert!(context
        .process_instruction(&write_template_chunk_instruction(
            creator,
            template,
            mid as u32,
            &payload[mid..],
        ))
        .program_result
        .is_ok());
    let finalized =
        context.process_instruction(&finalize_template_instruction(creator, template));
    assert!(finalized.program_result.is_ok(), "{finalized:#?}");
    eprintln!(
        "inlinedSplitSellPayout ({} B) finalize: {} CU, static WC-CU: {}",
        payload.len(),
        finalized.compute_units_consumed,
        manifest.worst_case_vm_cu()
    );
}
