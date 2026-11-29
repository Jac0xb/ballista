//! Safety-property regression tests for BVM2.
//!
//! Pins the concrete BVM2 security fixes for findings F2, F6 (P51), F7 (P12), F8 (P18), and
//! lifecycle/validation invariants P6, P8, P9, P11, P45.

use super::*;
use ballista_common::template::{
    pack_b4, ACCOUNT_STRICT_READONLY, OP_REQUIRE, READ_BOOL, SYSTEM_PROGRAM_ADDRESS,
    TEMPLATE_FLAG_IMMUTABLE,
};

const INVALID_TEMPLATE_ACCOUNT: u32 = 6001;
const TEMPLATE_NOT_UPLOADING: u32 = 6003;
const TEMPLATE_NOT_FINALIZED: u32 = 6004;
const TEMPLATE_IMMUTABLE: u32 = 6005;
const INVALID_BOOL_DATA: u32 = 6015;
const ACCOUNT_CONSTRAINT_FAILED: u32 = 6023;
const STRICT_READONLY_VIOLATION: u32 = 6029;
const REGISTER_NOT_INITIALIZED: u32 = 6121;
const EXCESSIVE_COMPUTE_UNITS: u32 = 6125;

/// P40 / P80, finding F2 (FIXED in BVM2): reading a `bool` from account data when the byte is
/// neither 0 nor 1 now returns `InvalidBoolData` (6015), cleanly separated from structural
/// `TypeMismatch` (6014).
#[test]
fn a_bool_read_of_a_byte_above_one_fails_with_invalid_bool_data() {
    let mut builder = ProgramBuilder::new();
    let data = builder.account(ACCOUNT_STRICT_READONLY, None, None, 1);
    let flag = builder.read_account_scalar(READ_BOOL, data, 0);
    builder.require(flag);
    let payload = builder.build().expect("builds");
    ProgramView::parse(&payload)
        .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
        .expect("a fixed-offset bool read inside the minimum length verifies");

    let creator = Pubkey::new_unique();
    let holder = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let created = context.process_instruction(&create_template_instruction(creator, 1, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let template = find_template_pda(&creator, 1).0;

    let run_with = |byte: u8| {
        let mut account = Account::new(1_000_000, 1, &Pubkey::new_unique());
        account.data = vec![byte];
        context.account_store.borrow_mut().insert(holder, account);
        context.process_instruction(&run_instruction(
            template,
            vec![AccountMeta::new_readonly(holder, false)],
            &[],
        ))
    };
    assert!(run_with(1).program_result.is_ok());
    // pc 0 is the read; value-dependent InvalidBoolData (6015).
    assert_eq!(custom_code(&run_with(2)), Some(INVALID_BOOL_DATA));
}

/// P51, finding F6 (FIXED in BVM2): `ACCOUNT_STRICT_READONLY` guarantees that an address declared
/// strictly read-only can NEVER be passed writable to ANY CPI — neither through an account group
/// nor by aliasing it into another writable slot — while STILL permitting tx-wide writable
/// sibling accounts (required by Solana when another instruction in the tx writes the same key).
#[test]
fn strict_readonly_blocks_writable_cpi_through_group_or_alias_slot() {
    let creator = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let vault = Pubkey::new_unique();
    let other_recipient = Pubkey::new_unique();
    let mut accounts = funded_accounts([creator, payer], 10_000_000_000);
    accounts.insert(vault, Account::new(1_000_000, 0, &system_program::id()));
    accounts.insert(
        other_recipient,
        Account::new(1_000_000, 0, &system_program::id()),
    );
    let context = context(accounts);

    let template = |id: u16, through_group: bool| {
        let mut builder = ProgramBuilder::new();
        if through_group {
            builder.account_groups(1);
        }
        let system = builder.account(
            ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
            Some([0; 32]),
            None,
            0,
        );
        let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        // Strictly read-only and pinned: never passed writable to any CPI.
        builder.account(ACCOUNT_STRICT_READONLY, Some(vault.to_bytes()), None, 0);
        let discriminator = builder.blob(&[2, 0, 0, 0]);
        let amount = builder.blob(&1_000u64.to_le_bytes());
        let data = [Segment::Literal(discriminator), Segment::Literal(amount)];
        let transfer = if through_group {
            builder.cpi_with_group(
                system,
                &[(from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE)],
                &data,
                0,
            )
        } else {
            let destination = builder.account(ACCOUNT_WRITABLE, None, None, 0);
            builder.cpi(
                system,
                &[
                    (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                    (destination, ACCOUNT_WRITABLE),
                ],
                &data,
            )
        };
        builder.invoke(transfer, None);
        let payload = builder.build().expect("builds");
        ProgramView::parse(&payload)
            .and_then(|program| program.verify(&ID.to_bytes(), 0, None))
            .expect("verifies");
        let created =
            context.process_instruction(&create_template_instruction(creator, id, &payload));
        assert!(created.program_result.is_ok(), "{created:#?}");
        find_template_pda(&creator, id).0
    };

    // Note: `vault` is passed tx-wide writable (`AccountMeta::new(vault, false)`).
    let declared = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(payer, true),
        AccountMeta::new(vault, false),
    ];

    // 1. Passing a different account in the writable slot succeeds EVEN THOUGH `vault` is tx-wide writable!
    let aliased = template(2, false);
    let mut benign = declared.clone();
    benign.push(AccountMeta::new(other_recipient, false));
    let benign_res = context.process_instruction(&run_instruction(aliased, benign, &[]));
    assert!(
        benign_res.program_result.is_ok(),
        "tx-wide writable strict-readonly account is allowed when not passed writable to CPI: {benign_res:#?}"
    );
    assert_eq!(lamports(&context, other_recipient), 1_001_000);
    assert_eq!(lamports(&context, vault), 1_000_000);

    // 2. Aliasing `vault` into the writable `destination` slot is blocked with StrictReadonlyViolation (6029).
    let mut alias_attack = declared.clone();
    alias_attack.push(AccountMeta::new(vault, false));
    let alias_res = context.process_instruction(&run_instruction(aliased, alias_attack, &[]));
    assert_eq!(
        decode_kind(&alias_res),
        Some(STRICT_READONLY_VIOLATION),
        "{alias_res:#?}"
    );
    assert_eq!(lamports(&context, vault), 1_000_000);

    // 3. Passing `vault` writable through an account group is blocked with StrictReadonlyViolation (6029).
    let grouped = template(1, true);
    let mut group_attack = declared;
    group_attack.push(AccountMeta::new(vault, false));
    let group_res = context.process_instruction(&run_instruction(grouped, group_attack, &[1]));
    assert_eq!(
        decode_kind(&group_res),
        Some(STRICT_READONLY_VIOLATION),
        "{group_res:#?}"
    );
    assert_eq!(lamports(&context, vault), 1_000_000);
}

/// P18, finding F8 (FIXED in BVM2): the verifier computes a static worst-case VM CU bound and
/// rejects any template exceeding `MAX_WORST_CASE_VM_CU` (400,000) with `ExcessiveComputeUnits`
/// (6125) at create, finalize, and inline execution.
#[test]
fn static_worst_case_cu_bomb_is_rejected_by_verifier() {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let seed = builder.blob(b"seed");
    let passes = builder.const_u64(255);
    builder.mark_carry_limits();
    builder.repeat(passes, 255, |body| {
        for _ in 0..20 {
            body.derive_pda(system, &[Segment::Literal(seed)]);
        }
    });
    let payload = builder.build().expect("builds");
    let err = ProgramView::parse(&payload)
        .expect("parses")
        .verify(&ID.to_bytes(), 0, None)
        .expect_err("must reject static CU bomb");
    assert_eq!(err.code().0, EXCESSIVE_COMPUTE_UNITS);

    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let created = context.process_instruction(&create_template_instruction(creator, 3, &payload));
    assert_eq!(
        decode_kind(&created),
        Some(EXCESSIVE_COMPUTE_UNITS),
        "{created:#?}"
    );

    // Also rejected on RunInline.
    let inline = context.process_instruction(&run_inline_instruction(
        &payload,
        vec![AccountMeta::new_readonly(system_program::id(), false)],
        &[],
    ));
    assert_eq!(
        decode_kind(&inline),
        Some(EXCESSIVE_COMPUTE_UNITS),
        "{inline:#?}"
    );
}

/// P12, finding F7: a Ballista-owned account created outside Ballista (via System::CreateAccount)
/// holds zeros and is refused by every instruction (`Run`, `RunChecked`, `WriteChunk`, `Finalize`,
/// `Cancel`, `CloseTemplate`) with `InvalidTemplateAccount` (6001).
#[test]
fn an_account_someone_else_makes_ballista_owned_is_refused_everywhere() {
    let creator = Pubkey::new_unique();
    let stranger = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));

    let space = 128u64;
    let rent = context.mollusk.sysvars.rent.minimum_balance(space as usize);
    let mut data = 0u32.to_le_bytes().to_vec();
    data.extend_from_slice(&rent.to_le_bytes());
    data.extend_from_slice(&space.to_le_bytes());
    data.extend_from_slice(ID.as_ref());
    let create = Instruction {
        program_id: system_program::id(),
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(stranger, true),
        ],
        data,
    };
    let created = context.process_instruction(&create);
    assert!(created.program_result.is_ok(), "{created:#?}");

    let code = |instruction: &Instruction| custom_code(&context.process_instruction(instruction));
    assert_eq!(
        code(&run_instruction(stranger, vec![], &[])),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        code(&run_checked_instruction(stranger, [0; 32], 0, vec![], &[])),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        code(&write_template_chunk_instruction(
            creator,
            stranger,
            0,
            &[1]
        )),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        code(&finalize_template_instruction(creator, stranger)),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        code(&cancel_template_instruction(creator, stranger)),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        code(&close_template_instruction(creator, stranger)),
        Some(INVALID_TEMPLATE_ACCOUNT)
    );
    assert_eq!(
        lamports(&context, stranger),
        rent,
        "nothing moved its lamports"
    );
}

/// A template that requires `true`, with no accounts and no inputs.
fn trivial_template() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let yes = builder.const_bool(true);
    builder.require(yes);
    builder.build().expect("builds")
}

/// P8 and P11, guard: a finalized template refuses cancel, write, and finalize (6003). An
/// `IMMUTABLE` finalized template also refuses `CloseTemplate` (6005); a closable finalized
/// template closes cleanly and returns rent to its creator.
#[test]
fn a_finalized_template_refuses_cancel_write_finalize_and_enforces_immutable_close() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let payload = trivial_template();

    // Immutable template.
    let created = context.process_instruction(&create_template_instruction_with_flags(
        creator,
        1,
        TEMPLATE_FLAG_IMMUTABLE,
        &payload,
    ));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let imm_template = find_template_pda(&creator, 1).0;
    let before = context.account_store.borrow()[&imm_template].clone();

    for (name, instruction, expected) in [
        (
            "cancel",
            cancel_template_instruction(creator, imm_template),
            TEMPLATE_NOT_UPLOADING,
        ),
        (
            "write",
            write_template_chunk_instruction(creator, imm_template, 0, &[0]),
            TEMPLATE_NOT_UPLOADING,
        ),
        (
            "finalize",
            finalize_template_instruction(creator, imm_template),
            TEMPLATE_NOT_UPLOADING,
        ),
        (
            "close immutable",
            close_template_instruction(creator, imm_template),
            TEMPLATE_IMMUTABLE,
        ),
    ] {
        let result = context.process_instruction(&instruction);
        assert_eq!(custom_code(&result), Some(expected), "{name}: {result:#?}");
        assert_eq!(
            context.account_store.borrow()[&imm_template],
            before,
            "{name}"
        );
    }

    // Closable template (flags = 0).
    let created = context.process_instruction(&create_template_instruction(creator, 2, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let closable = find_template_pda(&creator, 2).0;
    let creator_before = lamports(&context, creator);
    let template_rent = lamports(&context, closable);
    assert!(template_rent > 0);
    let closed = context.process_instruction(&close_template_instruction(creator, closable));
    assert!(closed.program_result.is_ok(), "{closed:#?}");
    assert_eq!(lamports(&context, creator), creator_before + template_rent);
    assert_eq!(lamports(&context, closable), 0);
}

/// P9, guard: a template whose bytes are all written but not finalized refuses `Run` and
/// `RunChecked` with 6004.
#[test]
fn a_fully_written_template_that_is_not_finalized_never_runs() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let payload = trivial_template();
    let hash = solana_sha256_hasher::hash(&payload).to_bytes();
    let template = find_template_pda(&creator, 2).0;
    for instruction in [
        begin_template_instruction(creator, 2, payload.len() as u32, hash),
        write_template_chunk_instruction(creator, template, 0, &payload),
    ] {
        let result = context.process_instruction(&instruction);
        assert!(result.program_result.is_ok(), "{result:#?}");
    }
    let run = context.process_instruction(&run_instruction(template, vec![], &[]));
    assert_eq!(custom_code(&run), Some(TEMPLATE_NOT_FINALIZED), "{run:#?}");
    let checked = context.process_instruction(&run_checked_instruction(
        template,
        hash,
        0,
        vec![],
        &[],
    ));
    assert_eq!(
        custom_code(&checked),
        Some(TEMPLATE_NOT_FINALIZED),
        "{checked:#?}"
    );
}

/// P6, guard: finalize runs the verifier on a chunked upload and refuses an uninitialized register
/// read with `RegisterNotInitialized` (6121).
#[test]
fn finalize_refuses_a_chunked_upload_the_verifier_rejects() {
    let creator = Pubkey::new_unique();
    let context = context(funded_accounts([creator], 10_000_000_000));
    let mut builder = ProgramBuilder::new();
    let unset = builder.alloc_w64();
    builder.push_word(pack_b4(OP_REQUIRE, unset, 0, 0));
    let payload = builder.build().expect("builds");
    assert!(ProgramView::parse(&payload).is_ok(), "the payload parses");
    let hash = solana_sha256_hasher::hash(&payload).to_bytes();
    let template = find_template_pda(&creator, 3).0;
    for instruction in [
        begin_template_instruction(creator, 3, payload.len() as u32, hash),
        write_template_chunk_instruction(creator, template, 0, &payload),
    ] {
        let result = context.process_instruction(&instruction);
        assert!(result.program_result.is_ok(), "{result:#?}");
    }
    let finalized = context.process_instruction(&finalize_template_instruction(creator, template));
    assert_eq!(
        custom_code(&finalized),
        Some(REGISTER_NOT_INITIALIZED),
        "{finalized:#?}"
    );
}

/// P45, guard: executable, minimum data length, 2-owner union, and 8-byte Anchor discriminator
/// declarations are all enforced with `AccountConstraintFailed` (6023) and the account index.
#[test]
fn executable_min_len_two_owner_and_discriminator_declarations_are_enforced() {
    let owner_a = Pubkey::new_unique();
    let owner_b = Pubkey::new_unique();
    let wrong_owner = Pubkey::new_unique();
    let disc: [u8; 8] = [0xAA, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44];

    let mut builder = ProgramBuilder::new();
    builder.account(ACCOUNT_EXECUTABLE, None, None, 0);
    builder.account_full(
        0,
        None,
        Some(owner_a.to_bytes()),
        Some(owner_b.to_bytes()),
        16,
        Some((0, &disc)),
    );
    let yes = builder.const_bool(true);
    builder.require(yes);
    let payload = builder.build().expect("builds");

    let creator = Pubkey::new_unique();
    let plain = Pubkey::new_unique();
    let valid_a = Pubkey::new_unique();
    let valid_b = Pubkey::new_unique();
    let bad_owner = Pubkey::new_unique();
    let bad_disc = Pubkey::new_unique();
    let too_short = Pubkey::new_unique();

    let mut accounts = funded_accounts([creator], 10_000_000_000);
    accounts.insert(plain, Account::new(1_000_000, 0, &system_program::id()));

    let make = |owner: &Pubkey, len: usize, prefix: &[u8]| {
        let mut a = Account::new(1_000_000, len, owner);
        let n = prefix.len().min(len);
        a.data[..n].copy_from_slice(&prefix[..n]);
        a
    };
    accounts.insert(valid_a, make(&owner_a, 16, &disc));
    accounts.insert(valid_b, make(&owner_b, 24, &disc));
    accounts.insert(bad_owner, make(&wrong_owner, 16, &disc));
    accounts.insert(bad_disc, make(&owner_a, 16, &[0xFF; 8]));
    accounts.insert(too_short, make(&owner_a, 12, &disc));

    let context = context(accounts);
    let created = context.process_instruction(&create_template_instruction(creator, 5, &payload));
    assert!(created.program_result.is_ok(), "{created:#?}");
    let template = find_template_pda(&creator, 5).0;
    let run = |program: Pubkey, data: Pubkey| {
        context.process_instruction(&run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(program, false),
                AccountMeta::new_readonly(data, false),
            ],
            &[],
        ))
    };

    assert!(run(system_program::id(), valid_a).program_result.is_ok());
    assert!(run(system_program::id(), valid_b).program_result.is_ok());
    assert_eq!(
        custom_code(&run(plain, valid_a)),
        Some(ACCOUNT_CONSTRAINT_FAILED)
    );
    assert_eq!(
        custom_code(&run(system_program::id(), bad_owner)),
        Some((1 << 16) | ACCOUNT_CONSTRAINT_FAILED)
    );
    assert_eq!(
        custom_code(&run(system_program::id(), bad_disc)),
        Some((1 << 16) | ACCOUNT_CONSTRAINT_FAILED)
    );
    assert_eq!(
        custom_code(&run(system_program::id(), too_short)),
        Some((1 << 16) | ACCOUNT_CONSTRAINT_FAILED)
    );
}
