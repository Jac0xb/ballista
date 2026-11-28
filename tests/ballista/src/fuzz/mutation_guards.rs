//! Deterministic tests that pin the exact error of each account, arithmetic, and security check
//! so deleting a check makes the test fail rather than pass on a different error.

use ballista_common::instruction::{
    encode_close_template, encode_create_template, encode_post_conditions, encode_run,
    encode_run_checked, PostCondition, RunFlags,
};
use ballista_common::template::{
    ProgramBuilder, Segment, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY,
    ACCOUNT_WRITABLE, ALU64_ADD_U64, CMP_EQ, DATA_REG_U64, INPUT_U64, SYSTEM_PROGRAM_ADDRESS,
    TEMPLATE_FLAG_IMMUTABLE,
};
use mollusk_svm::result::types::ProgramResult;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;

use super::harness::{Harness, BALLISTA_ID};

const TEMPLATE_IMMUTABLE: u32 = 6005;
const HASH_MISMATCH: u32 = 6008;
const CAPABILITY_MISMATCH: u32 = 6009;
const ARITHMETIC_OVERFLOW: u32 = 6016;
const REQUIREMENT_FAILED: u32 = 6018;
const ACCOUNT_CONSTRAINT_FAILED: u32 = 6023;
const STRICT_READONLY_VIOLATION: u32 = 6029;
const POST_CONDITION_FAILED: u32 = 6032;
const INVALID_CPI_ACCOUNT: u32 = 6116;

const CREATOR: Pubkey = Pubkey::new_from_array([0x44; 32]);

/// The custom `(kind, context)` a result failed with.
fn custom(result: &mollusk_svm::result::types::InstructionResult) -> Option<(u32, u32)> {
    match &result.program_result {
        ProgramResult::Failure(ProgramError::Custom(code)) => Some((code & 0xffff, code >> 16)),
        _ => None,
    }
}

fn program_error(result: &mollusk_svm::result::types::InstructionResult) -> Option<ProgramError> {
    match &result.program_result {
        ProgramResult::Failure(error) => Some(error.clone()),
        _ => None,
    }
}

fn template_pda(id: u16) -> Pubkey {
    Pubkey::find_program_address(
        &[b"template", CREATOR.as_ref(), &id.to_le_bytes()],
        &BALLISTA_ID,
    )
    .0
}

fn upload(harness: &Harness, id: u16, payload: &[u8]) -> Pubkey {
    harness.reset();
    let (template, _) = harness
        .upload(&CREATOR, id, payload)
        .expect("template uploads");
    template
}

fn run(
    harness: &Harness,
    template: &Pubkey,
    runtime: &[(Pubkey, bool, bool, Account)],
) -> mollusk_svm::result::types::InstructionResult {
    {
        let mut store = harness.context.account_store.borrow_mut();
        for (address, _, _, account) in runtime {
            store.insert(*address, account.clone());
        }
    }
    let mut accounts = vec![AccountMeta::new_readonly(*template, false)];
    for (address, signer, writable, _) in runtime {
        accounts.push(AccountMeta {
            pubkey: *address,
            is_signer: *signer,
            is_writable: *writable,
        });
    }
    harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts,
        data: encode_run(RunFlags::NONE, &[]),
    })
}

fn system_account(lamports: u64) -> Account {
    Account::new(lamports, 0, &system_program::id())
}

#[test]
fn signer_check_rejects_an_unsigned_authorizer() {
    let mut builder = ProgramBuilder::new();
    builder.account(ACCOUNT_SIGNER, None, None, 0);
    let flag = builder.const_bool(true);
    builder.require(flag);
    let harness = Harness::new();
    let template = upload(&harness, 1, &builder.build().unwrap());

    let approver = Pubkey::new_from_array([0x55; 32]);
    let result = run(
        &harness,
        &template,
        &[(approver, false, false, system_account(1))],
    );
    assert_eq!(
        program_error(&result),
        Some(ProgramError::MissingRequiredSignature),
    );
    let ok = run(
        &harness,
        &template,
        &[(approver, true, false, system_account(1))],
    );
    assert!(ok.program_result.is_ok(), "{ok:?}");
}

#[test]
fn writable_check_rejects_a_readonly_account() {
    let mut builder = ProgramBuilder::new();
    builder.account(ACCOUNT_WRITABLE, None, None, 0);
    let flag = builder.const_bool(true);
    builder.require(flag);
    let harness = Harness::new();
    let template = upload(&harness, 2, &builder.build().unwrap());

    let account = Pubkey::new_from_array([0x66; 32]);
    let result = run(
        &harness,
        &template,
        &[(account, false, false, system_account(1))],
    );
    assert_eq!(custom(&result), Some((ACCOUNT_CONSTRAINT_FAILED, 0)));
    let ok = run(
        &harness,
        &template,
        &[(account, false, true, system_account(1))],
    );
    assert!(ok.program_result.is_ok(), "{ok:?}");
}

#[test]
fn address_pin_rejects_a_substitute_account() {
    let pinned = Pubkey::new_from_array([0x77; 32]);
    let mut builder = ProgramBuilder::new();
    builder.account(0, Some(pinned.to_bytes()), None, 0);
    let flag = builder.const_bool(true);
    builder.require(flag);
    let harness = Harness::new();
    let template = upload(&harness, 3, &builder.build().unwrap());

    let other = Pubkey::new_from_array([0x78; 32]);
    let result = run(
        &harness,
        &template,
        &[(other, false, false, system_account(1))],
    );
    assert_eq!(custom(&result), Some((ACCOUNT_CONSTRAINT_FAILED, 0)));
    let ok = run(
        &harness,
        &template,
        &[(pinned, false, false, system_account(1))],
    );
    assert!(ok.program_result.is_ok(), "{ok:?}");
}

#[test]
fn owner_pin_rejects_a_wrong_owner() {
    let owner = Pubkey::new_from_array([0x79; 32]);
    let mut builder = ProgramBuilder::new();
    builder.account(0, None, Some(owner.to_bytes()), 0);
    let flag = builder.const_bool(true);
    builder.require(flag);
    let harness = Harness::new();
    let template = upload(&harness, 4, &builder.build().unwrap());

    let account = Pubkey::new_from_array([0x7a; 32]);
    let wrong = Account::new(1, 0, &system_program::id());
    let result = run(&harness, &template, &[(account, false, false, wrong)]);
    assert_eq!(custom(&result), Some((ACCOUNT_CONSTRAINT_FAILED, 0)));
    let right = Account::new(1, 0, &owner);
    let ok = run(&harness, &template, &[(account, false, false, right)]);
    assert!(ok.program_result.is_ok(), "{ok:?}");
}

#[test]
fn add_overflow_fails_and_a_sum_is_exact() {
    let mut builder = ProgramBuilder::new();
    let input = builder.input(INPUT_U64, 0);
    let value = builder.load_input(input);
    let max = builder.const_u64(u64::MAX);
    let add_pc = builder.pc() as u32;
    let sum = builder.alu64(ALU64_ADD_U64, value, max);
    builder.set_return_data(&[Segment::Register(DATA_REG_U64, sum)]);
    let harness = Harness::new();
    let template = upload(&harness, 5, &builder.build().unwrap());

    let overflow = run_with_input(&harness, &template, 1);
    assert_eq!(custom(&overflow), Some((ARITHMETIC_OVERFLOW, add_pc)));

    let exact = run_with_input(&harness, &template, 0);
    assert!(exact.program_result.is_ok(), "{exact:?}");
    assert_eq!(exact.return_data, u64::MAX.to_le_bytes());
}

fn run_with_input(
    harness: &Harness,
    template: &Pubkey,
    input: u64,
) -> mollusk_svm::result::types::InstructionResult {
    harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: vec![AccountMeta::new_readonly(*template, false)],
        data: encode_run(RunFlags::NONE, &input.to_le_bytes()),
    })
}

#[test]
fn require_false_stops_the_run() {
    let mut builder = ProgramBuilder::new();
    let input = builder.input(INPUT_U64, 0);
    let value = builder.load_input(input);
    let zero = builder.const_u64(0);
    let is_zero = builder.cmp64(CMP_EQ, value, zero);
    let req_pc = builder.pc() as u32;
    builder.require(is_zero);
    let harness = Harness::new();
    let template = upload(&harness, 6, &builder.build().unwrap());

    let fails = run_with_input(&harness, &template, 1);
    assert_eq!(custom(&fails), Some((REQUIREMENT_FAILED, req_pc)));
    let ok = run_with_input(&harness, &template, 0);
    assert!(ok.program_result.is_ok(), "{ok:?}");
}

#[test]
fn verifier_rejects_a_cpi_exceeding_the_account_ceiling() {
    let mut builder = ProgramBuilder::new();
    let program = builder.account(ACCOUNT_EXECUTABLE, Some(SYSTEM_PROGRAM_ADDRESS), None, 0);
    let account = builder.account(0, None, None, 0); // declared read-only
    let literal = builder.blob(&[0]);
    let cpi = builder.cpi(
        program,
        &[(account, ACCOUNT_WRITABLE)],
        &[Segment::Literal(literal)],
    );
    builder.invoke(cpi, None);
    let payload = builder.build().unwrap();

    let harness = Harness::new();
    harness.reset();
    let template = template_pda(7);
    let hash = solana_sha256_hasher::hash(&payload).to_bytes();
    let data = encode_create_template(7, 0, &hash, &payload);
    harness
        .context
        .account_store
        .borrow_mut()
        .insert(CREATOR, system_account(10_000_000_000));
    harness
        .context
        .account_store
        .borrow_mut()
        .insert(template, system_account(0));
    let (fee_config, _) =
        Pubkey::find_program_address(&[ballista_common::template::FEE_CONFIG_SEED], &BALLISTA_ID);
    let result = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: vec![
            AccountMeta::new(CREATOR, true),
            AccountMeta::new(template, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new_readonly(fee_config, false),
        ],
        data,
    });
    assert_eq!(custom(&result).map(|(kind, _)| kind), Some(INVALID_CPI_ACCOUNT));
}

#[test]
fn bvm2_guards_pin_immutable_close_run_checked_strict_readonly_and_post_conditions() {
    let mut builder = ProgramBuilder::new();
    let sys = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let payer = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let dst = builder.account(ACCOUNT_WRITABLE, None, None, 0);
    let guarded = builder.account(ACCOUNT_STRICT_READONLY, None, None, 0);
    let _ = guarded;
    let amount = builder.const_u64(500);
    let disc = builder.blob(&[2, 0, 0, 0]);
    let cpi = builder.cpi(
        sys,
        &[
            (payer, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (dst, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(disc),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    let invoke_pc = builder.invoke(cpi, None) as u32;
    let payload = builder.build().unwrap();
    let hash = solana_sha256_hasher::hash(&payload).to_bytes();

    let harness = Harness::new();
    harness.reset();
    let (template, _) = harness
        .upload_with_flags(&CREATOR, 8, TEMPLATE_FLAG_IMMUTABLE, &payload)
        .expect("immutable upload");

    // 1. Immutable close fails with TemplateImmutable (6005).
    let close_res = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: vec![
            AccountMeta::new(CREATOR, true),
            AccountMeta::new(template, false),
        ],
        data: encode_close_template(),
    });
    assert_eq!(custom(&close_res), Some((TEMPLATE_IMMUTABLE, 0)));

    let payer_k = Pubkey::new_from_array([0x91; 32]);
    let dst_k = Pubkey::new_from_array([0x92; 32]);
    let other_k = Pubkey::new_from_array([0x93; 32]);
    {
        let mut store = harness.context.account_store.borrow_mut();
        store.insert(payer_k, system_account(10_000_000));
        store.insert(dst_k, system_account(1_000_000));
        store.insert(other_k, system_account(1_000_000));
    }
    let metas = vec![
        AccountMeta::new_readonly(template, false),
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(payer_k, true),
        AccountMeta::new(dst_k, false),
        AccountMeta::new_readonly(other_k, false),
    ];

    // 2. RunChecked rejects wrong hash (6008) and unsatisfied cap_flags (6009).
    let mut bad_hash = hash;
    bad_hash[0] ^= 1;
    let res_hash = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: metas.clone(),
        data: encode_run_checked(RunFlags::NONE, &bad_hash, 0, &[]),
    });
    assert_eq!(custom(&res_hash), Some((HASH_MISMATCH, 0)));

    let res_cap = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: metas.clone(),
        data: encode_run_checked(
            RunFlags::NONE,
            &hash,
            ballista_common::template::CAP_ZERO_CPI,
            &[],
        ),
    });
    assert_eq!(custom(&res_cap), Some((CAPABILITY_MISMATCH, 0)));

    // 3. Aliasing strict-readonly slot with writable dst fails with StrictReadonlyViolation (6029).
    let mut aliased = metas.clone();
    aliased[4] = AccountMeta::new(dst_k, false);
    let res_strict = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: aliased,
        data: encode_run(RunFlags::NONE, &[]),
    });
    assert_eq!(
        custom(&res_strict),
        Some((STRICT_READONLY_VIOLATION, invoke_pc))
    );

    // 4. Failing post-condition index 1 reports (6032, 1).
    let trailer = encode_post_conditions(&[
        PostCondition::SolMaxDebit {
            account_index: 1,
            max_debit: 500,
        },
        PostCondition::SolMinDelta {
            account_index: 2,
            min_delta: 501, // actual delta is 500 -> fails index 1
        },
    ])
    .unwrap();
    let res_pc = harness.context.process_instruction(&Instruction {
        program_id: BALLISTA_ID,
        accounts: metas,
        data: encode_run(RunFlags::HAS_TRAILER, &trailer),
    });
    assert_eq!(custom(&res_pc), Some((POST_CONDITION_FAILED, 1)));
}
