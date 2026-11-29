//! Phase 2 Ballista Capabilities (`PolicyVault` + `Grant` + `VaultOwnerInvoke` +
//! `OP_INVOKE_VAULT_SIGNED` + `OP_DUTCH_BOUNTY`) End-to-End SBF Integration Suite.
//!
//! Exercises instructions `9..=13`, opcodes `38..=42`, `OP_ACCOUNT_META` grant sub-ops `8..=14`,
//! `ACCOUNT_VAULT_SIGNER`, Strict Vault Gate (`6138`), `BEV2` `origin = 2` + 64B `OP_EMIT`,
//! Lighthouse post-conditions with `AUTO_CLOSE_ON_EXHAUST`, and adversarial vault security
//! invariants against the real compiled `target/deploy/ballista.so` SBF binary.

use super::*;
use ballista_common::{
    instruction::{
        encode_close_grant, encode_create_grant, encode_post_conditions, encode_revoke_grant,
        encode_run_as_grant, encode_vault_owner_invoke, PostCondition, RunFlags,
    },
    template::{
        GrantAccount, ACCOUNT_EXECUTABLE, ACCOUNT_STRICT_READONLY,
        ACCOUNT_VAULT_SIGNER, ACCOUNT_WRITABLE, CAP_ALL_PROGRAMS_PINNED,
        CAP_IMMUTABLE, CAP_NO_CLOCK_BRANCH, CAP_USES_DUTCH_BOUNTY,
        CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING, CAP_VAULT_ELIGIBLE, CLOCK_UNIX_TIMESTAMP,
        CMP_EQ, CMP_FLAG_SIGNED, DATA_REG_U64, EMPTY_BOUND_PARAMS_HASH,
        GRANT_ACCOUNT_HEADER_LEN, GRANT_EMIT_ORIGIN_LEN, GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED, GRANT_SEED, INPUT_U64,
        PROGRAM_FLAG_EMIT_EVENT, READ_I64, READ_U64, RUN_EVENT_ORIGIN_GRANT,
        SYSTEM_PROGRAM_ADDRESS, TEMPLATE_FLAG_IMMUTABLE, VAULT_SEED,
    },
};
use ballista_fuzz_gen::template::probe;
use mollusk_svm::result::ProgramResult;
use solana_program_error::ProgramError;

const PROBE_ID: Pubkey = pubkey!("6QYQq7JmVu6vjCGkfovra3pBH5zv8o9HiC5uMrEW7PsF");
const PYTH_RECEIVER_ID: Pubkey = pubkey!("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");

// Runtime errors (6000..=6051)
const INVALID_INSTRUCTION_DATA: u32 = 6000;
const TEMPLATE_NOT_FINALIZED: u32 = 6004;
const REQUIREMENT_FAILED: u32 = 6018;
const ACCOUNT_CONSTRAINT_FAILED: u32 = 6023;
const STRICT_READONLY_VIOLATION: u32 = 6029;
const POST_CONDITION_FAILED: u32 = 6032;
const ACCOUNT_NOT_WRITABLE: u32 = 6033;
const INVALID_GRANT_ACCOUNT: u32 = 6034;
const INVALID_GRANT_OWNER: u32 = 6035;
const INVALID_GRANT_DELEGATE: u32 = 6036;
const GRANT_REVOKED: u32 = 6037;
const GRANT_EXPIRED: u32 = 6038;
const GRANT_NOT_READY: u32 = 6039;
const GRANT_EXHAUSTED: u32 = 6040;
const GRANT_NOT_EXPIRED: u32 = 6041;
const INVALID_RENT_RECIPIENT: u32 = 6042;
const BOUND_PARAMS_HASH_MISMATCH: u32 = 6043;
const TEMPLATE_NOT_VAULT_ELIGIBLE: u32 = 6044;
const GRANT_REQUIRED: u32 = 6045;
const INVALID_VAULT_ACCOUNT: u32 = 6046;
const SELF_REENTRY_FORBIDDEN: u32 = 6047;
const BOUND_PARAMS_OUT_OF_RANGE: u32 = 6048;
const GRANT_STATE_OUT_OF_BOUNDS: u32 = 6049;
const INVALID_DUTCH_BOUNTY: u32 = 6050;
const GRANT_TEMPLATE_MISMATCH: u32 = 6051;

// Verifier error (6138)
const VAULT_POLICY_NOT_ELIGIBLE: u32 = 6138;

fn decode_hex_fixture(hex: &str) -> Vec<u8> {
    hex.trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn vault_fixture(name: &str) -> Vec<u8> {
    let hex = match name {
        "ai-agent-payment-vault" => include_str!("../../../../fixtures/ai-agent-payment-vault.hex"),
        "deferred-squads-swap" => include_str!("../../../../fixtures/deferred-squads-swap.hex"),
        "pyth-stop-loss-intent" => include_str!("../../../../fixtures/pyth-stop-loss-intent.hex"),
        other => panic!("unknown vault fixture {other}"),
    };
    let bytes = decode_hex_fixture(hex);
    // All flagship vault fixtures MUST fail Strict Vault Gate when non-immutable and pass when immutable.
    let view = ProgramView::parse(&bytes).expect("fixture parses");
    assert_eq!(
        view.verify(&ID.to_bytes(), 0, None).unwrap_err(),
        ballista_common::template::TemplateError::VaultPolicyNotEligible(CAP_IMMUTABLE as u16),
        "fixture {name} must require CAP_IMMUTABLE"
    );
    let manifest = view
        .verify(&ID.to_bytes(), TEMPLATE_FLAG_IMMUTABLE, None)
        .unwrap_or_else(|e| panic!("fixture {name} failed immutable verify: {e}"));
    assert_ne!(
        manifest.cap_flags() & CAP_VAULT_ELIGIBLE,
        0,
        "fixture {name} must have CAP_VAULT_ELIGIBLE"
    );
    bytes
}

fn find_vault_pda(owner: &Pubkey, policy_template: &Pubkey, salt: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            VAULT_SEED,
            owner.as_ref(),
            &policy_template.to_bytes(),
            &salt.to_le_bytes(),
        ],
        &ID,
    )
}

fn find_grant_pda(vault_pda: &Pubkey, grant_id: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[GRANT_SEED, vault_pda.as_ref(), &grant_id.to_le_bytes()], &ID)
}

fn bound_params_hash(bytes: &[u8]) -> [u8; 32] {
    if bytes.is_empty() {
        EMPTY_BOUND_PARAMS_HASH
    } else {
        solana_sha256_hasher::hash(bytes).to_bytes()
    }
}

fn context_with_clock_and_probe(
    accounts: HashMap<Pubkey, Account>,
    slot: u64,
    unix_timestamp: i64,
) -> MolluskContext<HashMap<Pubkey, Account>> {
    let mut mollusk = Mollusk::default();
    mollusk.sysvars.clock.slot = slot;
    mollusk.sysvars.clock.unix_timestamp = unix_timestamp;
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

#[allow(clippy::too_many_arguments)]
fn create_grant_ix(
    owner: Pubkey,
    payer: Pubkey,
    template: Pubkey,
    salt: u16,
    grant_id: u16,
    flags: u8,
    state_len: u8,
    max_runs: u32,
    expiry_ts: i64,
    ready_slot: u64,
    delegate: [u8; 32],
    bp_hash: [u8; 32],
    initial_state: &[u8],
) -> (Instruction, Pubkey, u8, Pubkey) {
    let (vault_pda, vault_bump) = find_vault_pda(&owner, &template, salt);
    let (grant_pda, _) = find_grant_pda(&vault_pda, grant_id);
    let (fee_config, _) = find_fee_config_pda();
    let owner_meta = if owner == payer {
        AccountMeta::new(owner, true)
    } else {
        // Squads-style: owner is signer-only (NOT writable), payer pays rent.
        AccountMeta::new_readonly(owner, true)
    };
    let ix = Instruction {
        program_id: ID,
        accounts: vec![
            owner_meta,
            AccountMeta::new(payer, true),
            AccountMeta::new_readonly(template, false),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new_readonly(fee_config, false),
        ],
        data: encode_create_grant(
            salt,
            grant_id,
            flags,
            state_len,
            max_runs,
            expiry_ts,
            ready_slot,
            &delegate,
            &bp_hash,
            initial_state,
        ),
    };
    (ix, vault_pda, vault_bump, grant_pda)
}

fn revoke_grant_ix(owner: Pubkey, grant_pda: Pubkey) -> Instruction {
    Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new(grant_pda, false),
        ],
        data: encode_revoke_grant(),
    }
}

fn close_grant_ix(authority: Pubkey, grant_pda: Pubkey, rent_recipient: Pubkey) -> Instruction {
    Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(authority, true),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new(rent_recipient, false),
        ],
        data: encode_close_grant(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_as_grant_ix(
    template: Pubkey,
    grant_pda: Pubkey,
    vault_pda: Pubkey,
    vault_writable: bool,
    caller: Pubkey,
    caller_signer: bool,
    caller_writable: bool,
    rent_recipient: Option<Pubkey>,
    runtime_accounts: Vec<AccountMeta>,
    run_flags: RunFlags,
    bound_params: &[u8],
    run_data: &[u8],
) -> Instruction {
    let mut accounts = vec![
        AccountMeta::new_readonly(template, false),
        AccountMeta::new(grant_pda, false),
        if vault_writable {
            AccountMeta::new(vault_pda, false)
        } else {
            AccountMeta::new_readonly(vault_pda, false)
        },
        if caller_writable {
            AccountMeta::new(caller, caller_signer)
        } else {
            AccountMeta::new_readonly(caller, caller_signer)
        },
    ];
    if let Some(rr) = rent_recipient {
        accounts.push(AccountMeta::new(rr, false));
    }
    accounts.extend(runtime_accounts);
    Instruction {
        program_id: ID,
        accounts,
        data: encode_run_as_grant(run_flags, bound_params, run_data),
    }
}

fn build_pyth_price_update(
    feed_id: [u8; 32],
    price: i64,
    confidence: u64,
    exponent: i32,
    publish_time: i64,
    verification_level: u8,
) -> Account {
    let disc = solana_sha256_hasher::hash(b"account:PriceUpdateV2").to_bytes();
    let mut data = vec![0u8; 134];
    data[0..8].copy_from_slice(&disc[..8]);
    data[40] = verification_level;
    data[41..73].copy_from_slice(&feed_id);
    data[73..81].copy_from_slice(&price.to_le_bytes());
    data[81..89].copy_from_slice(&confidence.to_le_bytes());
    data[89..93].copy_from_slice(&exponent.to_le_bytes());
    data[93..101].copy_from_slice(&publish_time.to_le_bytes());
    let mut acct = Account::new(2_000_000, data.len(), &PYTH_RECEIVER_ID);
    acct.data = data;
    acct
}

fn encode_ai_agent_bound_params(
    per_tx_cap: u64,
    daily_cap: u64,
    window_seconds: i64,
    allowed_recipient: &Pubkey,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(56);
    out.extend_from_slice(&per_tx_cap.to_le_bytes());
    out.extend_from_slice(&daily_cap.to_le_bytes());
    out.extend_from_slice(&window_seconds.to_le_bytes());
    out.extend_from_slice(allowed_recipient.as_ref());
    out
}

#[allow(clippy::too_many_arguments)]
fn encode_pyth_stop_loss_bound_params(
    feed_id: [u8; 32],
    trigger_price: i64,
    max_oracle_age: i64,
    min_output_amount: u64,
    min_bounty_lamports: u64,
    max_bounty_lamports: u64,
    bounty_duration_slots: u64,
    sell_amount: u64,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(88);
    out.extend_from_slice(&feed_id);
    out.extend_from_slice(&trigger_price.to_le_bytes());
    out.extend_from_slice(&max_oracle_age.to_le_bytes());
    out.extend_from_slice(&min_output_amount.to_le_bytes());
    out.extend_from_slice(&min_bounty_lamports.to_le_bytes());
    out.extend_from_slice(&max_bounty_lamports.to_le_bytes());
    out.extend_from_slice(&bounty_duration_slots.to_le_bytes());
    out.extend_from_slice(&sell_amount.to_le_bytes());
    out
}

/// Simple immutable vault-signed SOL transfer template with `PROGRAM_FLAG_EMIT_EVENT`,
/// `OP_EMIT`, and full `META_GRANT_*` assertions (owner, delegate, caller, ready_slot,
/// expiry_ts, runs_used, max_runs).
fn deferred_escrow_template(
    expected_owner: Pubkey,
    expected_delegate: Pubkey,
    expected_ready_slot: u64,
    expected_expiry_ts: i64,
    expected_max_runs: u64,
) -> Vec<u8> {
    let mut b = ProgramBuilder::new();
    b.flags(PROGRAM_FLAG_EMIT_EVENT);
    let sys = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(SYSTEM_PROGRAM_ADDRESS),
        None,
        0,
    );
    let vault = b.account(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let recipient = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let caller_acct = b.account(ACCOUNT_STRICT_READONLY, None, None, 0);

    let g_owner = b.grant_owner();
    let exp_owner = b.const_pubkey(expected_owner.to_bytes());
    let c_owner = b.eq_fixed(false, false, g_owner, exp_owner);
    b.require(c_owner);

    let g_delegate = b.grant_delegate();
    let exp_del = b.const_pubkey(expected_delegate.to_bytes());
    let c_del = b.eq_fixed(false, false, g_delegate, exp_del);
    b.require(c_del);

    let g_caller = b.grant_caller();
    let caller_k = b.account_key(caller_acct);
    let c_caller = b.eq_fixed(false, false, g_caller, caller_k);
    b.require(c_caller);

    let g_ready = b.grant_ready_slot();
    let exp_ready = b.const_u64(expected_ready_slot);
    let c_ready = b.cmp64(CMP_EQ, g_ready, exp_ready);
    b.require(c_ready);

    let g_exp = b.grant_expiry_ts();
    let exp_ts = b.const_i64(expected_expiry_ts);
    let c_exp = b.cmp64(CMP_EQ | CMP_FLAG_SIGNED, g_exp, exp_ts);
    b.require(c_exp);

    let g_runs = b.grant_runs_used();
    let zero = b.const_u64(0);
    let c_runs = b.cmp64(CMP_EQ, g_runs, zero);
    b.require(c_runs);

    let g_max = b.grant_max_runs();
    let exp_max = b.const_u64(expected_max_runs);
    let c_max = b.cmp64(CMP_EQ, g_max, exp_max);
    b.require(c_max);

    let amount = b.read_bound_param_scalar(READ_U64, 0);
    let disc = b.blob(&2u32.to_le_bytes());
    let cpi = b.cpi(
        sys,
        &[
            (vault, ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
            (recipient, ACCOUNT_WRITABLE),
        ],
        &[Segment::Literal(disc), Segment::Register(DATA_REG_U64, amount)],
    );
    b.invoke_vault_signed(cpi, None);

    let tag = b.blob(b"ESCR");
    b.emit_data(&[Segment::Literal(tag), Segment::Register(DATA_REG_U64, amount)]);

    let bytes = b.build().expect("escrow template builds");
    let view = ProgramView::parse(&bytes).expect("parses");
    let manifest = view
        .verify(&ID.to_bytes(), TEMPLATE_FLAG_IMMUTABLE, None)
        .expect("verifies immutable");
    assert_ne!(manifest.cap_flags() & CAP_VAULT_ELIGIBLE, 0);
    bytes
}

// =========================================================================
// 1. Grant Lifecycle: CreateGrant, RevokeGrant, CloseGrant, Strict Vault Gate
// =========================================================================

#[test]
fn grant_lifecycle_create_revoke_close_and_strict_vault_gate() {
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let relayer = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let attacker = Pubkey::new_unique();
    let third_party = Pubkey::new_unique();

    let t0 = 1_800_000_000i64;
    let mut store = funded_accounts(
        [creator, owner, relayer, delegate, attacker, third_party],
        10_000_000_000,
    );

    let ai_payload = vault_fixture("ai-agent-payment-vault");
    let (ai_tpl, _) = find_template_pda(&creator, 1);

    // Pre-fund dust on grant_pda for salt=2, grant_id=7 (owner != payer dust-tolerant PDA test).
    let (vault_dust, _) = find_vault_pda(&owner, &ai_tpl, 2);
    let (grant_dust, _) = find_grant_pda(&vault_dust, 7);
    store.insert(grant_dust, Account::new(1_234, 0, &system_program::id()));

    let mut ctx = context_with_clock_and_probe(store, 100, t0);

    // A. Strict Vault Gate on CreateTemplate: uploading ai-agent-payment-vault WITHOUT
    //    TEMPLATE_FLAG_IMMUTABLE fails on-chain with VaultPolicyNotEligible (6138, ctx = CAP_IMMUTABLE).
    let non_imm_create = ctx.process_instruction(&create_template_instruction(creator, 1, &ai_payload));
    assert_eq!(
        decode_kind(&non_imm_create),
        Some(VAULT_POLICY_NOT_ELIGIBLE),
        "{non_imm_create:#?}"
    );
    assert_eq!(
        custom_code(&non_imm_create).map(|c| c >> 16),
        Some(CAP_IMMUTABLE),
        "missing mask must report CAP_IMMUTABLE"
    );

    // Strict Vault Gate on unpinned program + clock-taint laundering through grant.state:
    let mut bad_unpinned = ProgramBuilder::new();
    let prog = bad_unpinned.account(ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY, None, None, 0);
    let v = bad_unpinned.account(ACCOUNT_VAULT_SIGNER, None, None, 0);
    let cpi = bad_unpinned.cpi(prog, &[(v, ACCOUNT_VAULT_SIGNER)], &[]);
    bad_unpinned.invoke_vault_signed(cpi, None);
    let bad_unpinned_bytes = bad_unpinned.build().unwrap();
    let r_unpinned = ctx.process_instruction(&create_template_instruction_with_flags(
        creator,
        90,
        TEMPLATE_FLAG_IMMUTABLE,
        &bad_unpinned_bytes,
    ));
    assert_eq!(
        decode_kind(&r_unpinned),
        Some(VAULT_POLICY_NOT_ELIGIBLE),
        "{r_unpinned:#?}"
    );
    let missing_unpinned = custom_code(&r_unpinned).unwrap() >> 16;
    assert_ne!(missing_unpinned & CAP_ALL_PROGRAMS_PINNED, 0);

    // Clock-taint laundering: write clock -> grant.state -> read grant.state -> OP_IF -> rejected with 6138!
    let mut bad_launder = ProgramBuilder::new();
    let now = bad_launder.clock(CLOCK_UNIX_TIMESTAMP);
    bad_launder.write_grant_state(READ_I64, 0, now);
    let leaked = bad_launder.read_grant_state(READ_I64, 0);
    let zero = bad_launder.const_i64(0);
    let cond = bad_launder.cmp64(CMP_EQ | CMP_FLAG_SIGNED, leaked, zero);
    bad_launder.if_then(cond, |t| {
        let ok = t.const_bool(true);
        t.require(ok);
    });
    let bad_launder_bytes = bad_launder.build().unwrap();
    let r_launder = ctx.process_instruction(&create_template_instruction_with_flags(
        creator,
        91,
        TEMPLATE_FLAG_IMMUTABLE,
        &bad_launder_bytes,
    ));
    assert_eq!(
        decode_kind(&r_launder),
        Some(VAULT_POLICY_NOT_ELIGIBLE),
        "{r_launder:#?}"
    );
    assert_eq!(
        custom_code(&r_launder).map(|c| c >> 16),
        Some(CAP_NO_CLOCK_BRANCH),
        "clock-taint laundering must fail CAP_NO_CLOCK_BRANCH"
    );

    // Non-vault closable template uploads fine, but CreateGrant rejects it with TemplateNotVaultEligible (6044).
    let non_vault_payload = system_transfer_template(None, false);
    assert!(ctx
        .process_instruction(&create_template_instruction(creator, 2, &non_vault_payload))
        .program_result
        .is_ok());
    let (closable_tpl, _) = find_template_pda(&creator, 2);
    let (cg_ineligible, _, _, _) = create_grant_ix(
        owner,
        owner,
        closable_tpl,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    let r_ineligible = ctx.process_instruction(&cg_ineligible);
    assert_eq!(
        decode_kind(&r_ineligible),
        Some(TEMPLATE_NOT_VAULT_ELIGIBLE),
        "{r_ineligible:#?}"
    );

    // Unfinalized template rejected with TemplateNotFinalized (6004).
    let (unfin_tpl, _) = find_template_pda(&creator, 3);
    assert!(ctx
        .process_instruction(&begin_template_instruction_with_flags(
            creator,
            3,
            TEMPLATE_FLAG_IMMUTABLE,
            ai_payload.len() as u32,
            template_hash(&ai_payload),
        ))
        .program_result
        .is_ok());
    let (cg_unfin, _, _, _) = create_grant_ix(
        owner,
        owner,
        unfin_tpl,
        0,
        0,
        0,
        16,
        0,
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    let r_unfin = ctx.process_instruction(&cg_unfin);
    assert_eq!(
        decode_kind(&r_unfin),
        Some(TEMPLATE_NOT_FINALIZED),
        "{r_unfin:#?}"
    );

    // Upload immutable ai-agent-payment-vault cleanly!
    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            1,
            TEMPLATE_FLAG_IMMUTABLE,
            &ai_payload,
        ))
        .program_result
        .is_ok());

    // B. CreateGrant (owner == payer, zero-initialized 16B state).
    let owner_before = lamports(&ctx, owner);
    let (cg_self, vault_self, vault_self_bump, grant_self) = create_grant_ix(
        owner,
        owner,
        ai_tpl,
        0,
        0,
        0,
        16,
        10,
        t0 + 1_000,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    let res_self = ctx.process_instruction(&cg_self);
    assert!(res_self.program_result.is_ok(), "{res_self:#?}");
    let rent_self = owner_before - lamports(&ctx, owner);
    assert!(rent_self > 0);
    assert_eq!(lamports(&ctx, grant_self), rent_self);
    {
        let store_ref = ctx.account_store.borrow();
        let acct = &store_ref[&grant_self];
        assert_eq!(acct.owner, ID);
        assert_eq!(acct.data.len(), GRANT_ACCOUNT_HEADER_LEN + 16);
        let parsed = GrantAccount::parse(&acct.data).expect("valid grant account");
        assert_eq!(parsed.header().owner(), owner.as_ref());
        assert_eq!(parsed.header().policy_template(), ai_tpl.as_ref());
        assert_eq!(parsed.header().delegate(), delegate.as_ref());
        assert_eq!(parsed.header().vault_bump(), vault_self_bump);
        assert_eq!(parsed.header().max_runs(), 10);
        assert_eq!(parsed.header().runs_used(), 0);
        assert_eq!(parsed.state(), &[0u8; 16]);
    }

    // Duplicate CreateGrant on same grant_pda -> InvalidGrantAccount (6034).
    let dup = ctx.process_instruction(&cg_self);
    assert_eq!(decode_kind(&dup), Some(INVALID_GRANT_ACCOUNT), "{dup:#?}");

    // C. CreateGrant (owner != payer, Squads-style: owner is signer-only, relayer pays rent,
    //    pre-funded dust on grant_pda, explicit initial_state).
    let relayer_before = lamports(&ctx, relayer);
    let owner_before_sq = lamports(&ctx, owner);
    let init_state = [0x42u8; 16];
    let (cg_sq, _vault_sq, _, grant_sq) = create_grant_ix(
        owner,
        relayer,
        ai_tpl,
        2,
        7,
        GRANT_FLAG_PUBLIC_DELEGATE,
        16,
        0,
        t0 + 500,
        0,
        [0u8; 32],
        EMPTY_BOUND_PARAMS_HASH,
        &init_state,
    );
    assert_eq!(grant_sq, grant_dust);
    let res_sq = ctx.process_instruction(&cg_sq);
    assert!(res_sq.program_result.is_ok(), "{res_sq:#?}");
    // Owner paid ZERO lamports; relayer paid rent minus the 1,234 lamports dust already on grant_pda!
    assert_eq!(lamports(&ctx, owner), owner_before_sq);
    let relayer_paid = relayer_before - lamports(&ctx, relayer);
    assert_eq!(lamports(&ctx, grant_sq), relayer_paid + 1_234);
    {
        let store_ref = ctx.account_store.borrow();
        let parsed = GrantAccount::parse(&store_ref[&grant_sq].data).expect("parses");
        assert!(parsed.header().is_public_delegate());
        assert_eq!(parsed.state(), &init_state);
    }

    // Invalid CreateGrant flags/config rejected:
    let (cg_bad_auto, _, _, _) = create_grant_ix(
        owner,
        owner,
        ai_tpl,
        3,
        0,
        GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        0,
        0, // max_runs == 0 forbidden with AUTO_CLOSE!
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cg_bad_auto)),
        Some(INVALID_INSTRUCTION_DATA)
    );
    let (cg_bad_pub, _, _, _) = create_grant_ix(
        owner,
        owner,
        ai_tpl,
        3,
        1,
        GRANT_FLAG_PUBLIC_DELEGATE,
        0,
        0,
        0,
        0,
        delegate.to_bytes(), // non-zero delegate forbidden with PUBLIC_DELEGATE!
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    assert_eq!(
        decode_kind(&ctx.process_instruction(&cg_bad_pub)),
        Some(INVALID_INSTRUCTION_DATA)
    );

    // D. RevokeGrant: non-owner rejected (6035), owner succeeds & is idempotent, immediately blocks RunAsGrant (6037).
    let r_bad_rev = ctx.process_instruction(&revoke_grant_ix(attacker, grant_self));
    assert_eq!(
        decode_kind(&r_bad_rev),
        Some(INVALID_GRANT_OWNER),
        "{r_bad_rev:#?}"
    );
    assert!(ctx
        .process_instruction(&revoke_grant_ix(owner, grant_self))
        .program_result
        .is_ok());
    // Idempotent second RevokeGrant succeeds!
    assert!(ctx
        .process_instruction(&revoke_grant_ix(owner, grant_self))
        .program_result
        .is_ok());
    {
        let store_ref = ctx.account_store.borrow();
        let parsed = GrantAccount::parse(&store_ref[&grant_self].data).expect("parses");
        assert!(parsed.header().is_revoked());
        assert_ne!(parsed.header().flags() & GRANT_FLAG_REVOKED, 0);
    }
    // RunAsGrant on revoked grant -> GrantRevoked (6037).
    let run_revoked = ctx.process_instruction(&run_as_grant_ix(
        ai_tpl,
        grant_self,
        vault_self,
        true,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(vault_self, false),
            AccountMeta::new(third_party, false),
        ],
        RunFlags::NONE,
        &[],
        &1u64.to_le_bytes(),
    ));
    assert_eq!(
        decode_kind(&run_revoked),
        Some(GRANT_REVOKED),
        "{run_revoked:#?}"
    );

    // E. CloseGrant:
    // 1. Self-alias rent_recipient == grant_pda -> InvalidRentRecipient (6042).
    let self_close = ctx.process_instruction(&close_grant_ix(owner, grant_self, grant_self));
    assert_eq!(
        decode_kind(&self_close),
        Some(INVALID_RENT_RECIPIENT),
        "{self_close:#?}"
    );

    // 2. Owner closes grant_self anytime to ANY recipient (third_party): zeroes data & refunds 100% rent.
    let tp_before = lamports(&ctx, third_party);
    assert!(ctx
        .process_instruction(&close_grant_ix(owner, grant_self, third_party))
        .program_result
        .is_ok());
    assert_eq!(lamports(&ctx, third_party), tp_before + rent_self);
    assert_eq!(lamports(&ctx, grant_self), 0);
    assert!(ctx.account_store.borrow()[&grant_self].data.is_empty());

    // 3. Non-owner CloseGrant BEFORE expiry_ts (including exact boundary now == expiry_ts) -> GrantNotExpired (6041).
    let early_sweep = ctx.process_instruction(&close_grant_ix(attacker, grant_sq, owner));
    assert_eq!(
        decode_kind(&early_sweep),
        Some(GRANT_NOT_EXPIRED),
        "{early_sweep:#?}"
    );
    ctx.mollusk.sysvars.clock.unix_timestamp = t0 + 500; // exact boundary: NOT expired (requires now > expiry_ts)
    let boundary_sweep = ctx.process_instruction(&close_grant_ix(attacker, grant_sq, owner));
    assert_eq!(
        decode_kind(&boundary_sweep),
        Some(GRANT_NOT_EXPIRED),
        "{boundary_sweep:#?}"
    );

    // 4. After expiry_ts (now = expiry_ts + 1):
    ctx.mollusk.sysvars.clock.unix_timestamp = t0 + 501;
    // Attacker trying to steal rent to self -> InvalidRentRecipient (6042)!
    let theft = ctx.process_instruction(&close_grant_ix(attacker, grant_sq, attacker));
    assert_eq!(
        decode_kind(&theft),
        Some(INVALID_RENT_RECIPIENT),
        "{theft:#?}"
    );
    // Permissionless sweep to grant.owner succeeds (owner did NOT sign!), zeroes data & refunds 100% rent to owner!
    let sq_rent = lamports(&ctx, grant_sq);
    let owner_before_sweep = lamports(&ctx, owner);
    let ok_sweep = ctx.process_instruction(&close_grant_ix(attacker, grant_sq, owner));
    assert!(ok_sweep.program_result.is_ok(), "{ok_sweep:#?}");
    assert_eq!(lamports(&ctx, owner), owner_before_sweep + sq_rent);
    assert_eq!(lamports(&ctx, grant_sq), 0);
    assert!(ctx.account_store.borrow()[&grant_sq].data.is_empty());

    // 5. Non-expirable grant (expiry_ts == 0): non-owner blocked with InvalidGrantOwner (6035).
    let (cg_no_exp, _, _, grant_no_exp) = create_grant_ix(
        owner,
        owner,
        ai_tpl,
        4,
        0,
        0,
        16,
        0,
        0, // no expiry
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    assert!(ctx.process_instruction(&cg_no_exp).program_result.is_ok());
    let non_owner_no_exp = ctx.process_instruction(&close_grant_ix(attacker, grant_no_exp, owner));
    assert_eq!(
        decode_kind(&non_owner_no_exp),
        Some(INVALID_GRANT_OWNER),
        "{non_owner_no_exp:#?}"
    );
}

// =========================================================================
// 2. Use Case 1: AI Agent Payment Vault (ai-agent-payment-vault.hex) on SBF
// =========================================================================

#[test]
fn ai_agent_payment_vault_daily_cap_window_reset_and_guards_on_sbf() {
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let agent = Pubkey::new_unique();
    let wrong_agent = Pubkey::new_unique();
    let allowed_recipient = Pubkey::new_unique();
    let wrong_recipient = Pubkey::new_unique();

    let t0 = 1_800_000_000i64;
    let payload = vault_fixture("ai-agent-payment-vault");
    let (template, _) = find_template_pda(&creator, 10);
    let (vault_pda, _) = find_vault_pda(&owner, &template, 0);

    let mut store = funded_accounts(
        [
            creator,
            owner,
            agent,
            wrong_agent,
            allowed_recipient,
            wrong_recipient,
        ],
        10_000_000_000,
    );
    // Fund System-owned 0-data PolicyVault PDA directly with 1 SOL.
    store.insert(vault_pda, Account::new(1_000_000_000, 0, &system_program::id()));

    let mut ctx = context_with_clock_and_probe(store, 1_000, t0);
    let logger = LogCollector::new_ref();
    ctx.mollusk.logger = Some(logger.clone());

    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            10,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
        ))
        .program_result
        .is_ok());

    // Verify on-chain manifest flags.
    {
        let store_ref = ctx.account_store.borrow();
        let parsed = TemplateAccount::parse(&store_ref[&template].data).expect("parses");
        let caps = parsed.header().manifest().cap_flags();
        assert_ne!(caps & CAP_VAULT_ELIGIBLE, 0);
        assert_ne!(caps & CAP_USES_VAULT_SIGNING, 0);
        assert_ne!(caps & CAP_USES_GRANT_STATE, 0);
    }

    let per_tx_cap = 100_000u64;
    let daily_cap = 150_000u64;
    let window_secs = 86_400i64;
    let bp = encode_ai_agent_bound_params(per_tx_cap, daily_cap, window_secs, &allowed_recipient);
    let bp_hash = bound_params_hash(&bp);

    let (cg_ix, derived_vault, _, grant_pda) = create_grant_ix(
        owner,
        owner,
        template,
        0,
        0,
        0,
        16,
        0, // unlimited runs
        0,
        0,
        agent.to_bytes(),
        bp_hash,
        &[],
    );
    assert_eq!(derived_vault, vault_pda);
    assert!(ctx.process_instruction(&cg_ix).program_result.is_ok());

    let make_run = |caller: Pubkey, caller_signer: bool, recipient: Pubkey, bound: &[u8], amount: u64| {
        run_as_grant_ix(
            template,
            grant_pda,
            vault_pda,
            true,
            caller,
            caller_signer,
            false,
            None,
            vec![
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(recipient, false),
            ],
            RunFlags::NONE,
            bound,
            &amount.to_le_bytes(),
        )
    };

    // Run 1: 80,000 lamports -> succeeds, updates grant.state = [t0, 80_000], emits BEV2 origin=2!
    let vault_before = lamports(&ctx, vault_pda);
    let rec_before = lamports(&ctx, allowed_recipient);
    {
        let mut l = logger.borrow_mut();
        l.messages.clear();
        l.bytes_written = 0;
    }
    let r1 = ctx.process_instruction(&make_run(agent, true, allowed_recipient, &bp, 80_000));
    assert!(r1.program_result.is_ok(), "{r1:#?}");
    assert_eq!(lamports(&ctx, vault_pda), vault_before - 80_000);
    assert_eq!(lamports(&ctx, allowed_recipient), rec_before + 80_000);
    {
        let store_ref = ctx.account_store.borrow();
        let g = GrantAccount::parse(&store_ref[&grant_pda].data).expect("parses");
        assert_eq!(g.header().runs_used(), 1);
        assert_eq!(&g.state()[0..8], &t0.to_le_bytes());
        assert_eq!(&g.state()[8..16], &80_000u64.to_le_bytes());
    }
    // Check BEV2 log event (origin = 2, origin_id = grant_pda).
    let mut expected_bev2 = b"BEV2".to_vec();
    expected_bev2.extend_from_slice(&[2, RUN_EVENT_ORIGIN_GRANT, 0, 1]);
    expected_bev2.extend_from_slice(&1u64.to_le_bytes());
    expected_bev2.extend_from_slice(grant_pda.as_ref());
    assert_eq!(program_data_slices(&logger), vec![vec![expected_bev2]]);

    // Run 2 (1 hour later, same 24h window): 70,000 lamports -> total 150,000 == daily_cap -> succeeds!
    ctx.mollusk.sysvars.clock.unix_timestamp = t0 + 3_600;
    let r2 = ctx.process_instruction(&make_run(agent, true, allowed_recipient, &bp, 70_000));
    assert!(r2.program_result.is_ok(), "{r2:#?}");
    assert_eq!(lamports(&ctx, allowed_recipient), rec_before + 150_000);
    {
        let store_ref = ctx.account_store.borrow();
        let g = GrantAccount::parse(&store_ref[&grant_pda].data).expect("parses");
        assert_eq!(g.header().runs_used(), 2);
        assert_eq!(&g.state()[0..8], &t0.to_le_bytes());
        assert_eq!(&g.state()[8..16], &150_000u64.to_le_bytes());
    }

    // Run 3 (same window): even 1 lamport over daily cap -> fails RequirementFailed (6018)!
    let r3 = ctx.process_instruction(&make_run(agent, true, allowed_recipient, &bp, 1));
    assert_eq!(decode_kind(&r3), Some(REQUIREMENT_FAILED), "{r3:#?}");

    // Over per-tx cap -> fails RequirementFailed (6018)!
    let r_pertx = ctx.process_instruction(&make_run(agent, true, allowed_recipient, &bp, 100_001));
    assert_eq!(
        decode_kind(&r_pertx),
        Some(REQUIREMENT_FAILED),
        "{r_pertx:#?}"
    );

    // Wrong recipient -> fails RequirementFailed (6018)!
    let r_rec = ctx.process_instruction(&make_run(agent, true, wrong_recipient, &bp, 1_000));
    assert_eq!(decode_kind(&r_rec), Some(REQUIREMENT_FAILED), "{r_rec:#?}");

    // Advance clock +24h (t0 + 86_400): branchless OP_SELECT resets window & allows 90,000!
    let t1 = t0 + window_secs;
    ctx.mollusk.sysvars.clock.unix_timestamp = t1;
    let r4 = ctx.process_instruction(&make_run(agent, true, allowed_recipient, &bp, 90_000));
    assert!(r4.program_result.is_ok(), "{r4:#?}");
    assert_eq!(lamports(&ctx, allowed_recipient), rec_before + 240_000);
    {
        let store_ref = ctx.account_store.borrow();
        let g = GrantAccount::parse(&store_ref[&grant_pda].data).expect("parses");
        assert_eq!(g.header().runs_used(), 3);
        assert_eq!(&g.state()[0..8], &t1.to_le_bytes());
        assert_eq!(&g.state()[8..16], &90_000u64.to_le_bytes());
    }

    // Wrong delegate -> InvalidGrantDelegate (6036).
    let r_wrong_del = ctx.process_instruction(&make_run(
        wrong_agent,
        true,
        allowed_recipient,
        &bp,
        1_000,
    ));
    assert_eq!(
        decode_kind(&r_wrong_del),
        Some(INVALID_GRANT_DELEGATE),
        "{r_wrong_del:#?}"
    );

    // Missing delegate signature -> MissingRequiredSignature.
    let r_nosig = ctx.process_instruction(&make_run(agent, false, allowed_recipient, &bp, 1_000));
    assert_eq!(
        r_nosig.program_result,
        ProgramResult::Failure(ProgramError::MissingRequiredSignature)
    );

    // Tampered bound_params (trying to raise daily_cap) -> BoundParamsHashMismatch (6043).
    let tampered_bp =
        encode_ai_agent_bound_params(per_tx_cap, 999_999_999, window_secs, &allowed_recipient);
    let r_tamper = ctx.process_instruction(&make_run(
        agent,
        true,
        allowed_recipient,
        &tampered_bp,
        1_000,
    ));
    assert_eq!(
        decode_kind(&r_tamper),
        Some(BOUND_PARAMS_HASH_MISMATCH),
        "{r_tamper:#?}"
    );

    // Calling vault template via plain Run / RunChecked / RunInline -> GrantRequired (6045).
    let runtime_metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(vault_pda, false),
        AccountMeta::new(allowed_recipient, false),
    ];
    let r_plain = ctx.process_instruction(&run_instruction(
        template,
        runtime_metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(decode_kind(&r_plain), Some(GRANT_REQUIRED), "{r_plain:#?}");

    let r_checked = ctx.process_instruction(&run_checked_instruction(
        template,
        template_hash(&payload),
        CAP_VAULT_ELIGIBLE,
        runtime_metas.clone(),
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(
        decode_kind(&r_checked),
        Some(GRANT_REQUIRED),
        "{r_checked:#?}"
    );

    // Also test wrong template passed to RunAsGrant -> GrantTemplateMismatch (6051).
    let other_payload = deferred_escrow_template(owner, [0u8; 32].into(), 0, 0, 1);
    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            11,
            TEMPLATE_FLAG_IMMUTABLE,
            &other_payload,
        ))
        .program_result
        .is_ok());
    let (other_tpl, _) = find_template_pda(&creator, 11);
    let r_wrong_tpl = ctx.process_instruction(&run_as_grant_ix(
        other_tpl,
        grant_pda,
        vault_pda,
        true,
        agent,
        true,
        false,
        None,
        runtime_metas,
        RunFlags::NONE,
        &bp,
        &1_000u64.to_le_bytes(),
    ));
    assert_eq!(
        decode_kind(&r_wrong_tpl),
        Some(GRANT_TEMPLATE_MISMATCH),
        "{r_wrong_tpl:#?}"
    );
}

// =========================================================================
// 3. Use Case 2: Deferred Squads Escrow + Lighthouse Trailer + Auto-Close + OP_EMIT
// =========================================================================

#[test]
fn deferred_squads_escrow_auto_close_lighthouse_trailer_and_emit_origin() {
    let creator = Pubkey::new_unique();
    let squads_vault = Pubkey::new_unique();
    let relayer_payer = Pubkey::new_unique();
    let keeper = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let attacker = Pubkey::new_unique();

    let t0 = 1_800_000_000i64;
    let ready_slot = 500u64;
    let expiry_ts = t0 + 3_600;
    let payload = deferred_escrow_template(
        squads_vault,
        Pubkey::default(),
        ready_slot,
        expiry_ts,
        1,
    );
    let (template, _) = find_template_pda(&creator, 20);
    let (vault_pda, _) = find_vault_pda(&squads_vault, &template, 1);

    let mut store = funded_accounts(
        [
            creator,
            squads_vault,
            relayer_payer,
            keeper,
            recipient,
            attacker,
        ],
        10_000_000_000,
    );
    store.insert(vault_pda, Account::new(2_000_000_000, 0, &system_program::id()));

    let mut ctx = context_with_clock_and_probe(store, 499, t0);
    let logger = LogCollector::new_ref();
    ctx.mollusk.logger = Some(logger.clone());

    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            20,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
        ))
        .program_result
        .is_ok());

    let escrow_amount = 500_000u64;
    let bp = escrow_amount.to_le_bytes().to_vec();
    let (cg_ix, derived_vault, _, grant_pda) = create_grant_ix(
        squads_vault,  // owner != payer!
        relayer_payer, // relayer pays rent!
        template,
        1,
        0,
        GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        0,
        1, // max_runs = 1
        expiry_ts,
        ready_slot,
        [0u8; 32],
        bound_params_hash(&bp),
        &[],
    );
    assert_eq!(derived_vault, vault_pda);
    assert!(ctx.process_instruction(&cg_ix).program_result.is_ok());
    let grant_rent = lamports(&ctx, grant_pda);
    assert!(grant_rent > 0);

    let runtime_metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new(vault_pda, false),
        AccountMeta::new(recipient, false),
        AccountMeta::new_readonly(keeper, false),
    ];

    // Before ready_slot (499 < 500) -> GrantNotReady (6039).
    let r_early = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        true,
        keeper,
        false, // public delegate does NOT need to sign!
        false,
        Some(squads_vault),
        runtime_metas.clone(),
        RunFlags::NONE,
        &bp,
        &[],
    ));
    assert_eq!(decode_kind(&r_early), Some(GRANT_NOT_READY), "{r_early:#?}");

    // After expiry_ts -> GrantExpired (6038).
    ctx.mollusk.sysvars.clock.slot = ready_slot;
    ctx.mollusk.sysvars.clock.unix_timestamp = expiry_ts + 1;
    let r_exp = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        true,
        keeper,
        false,
        false,
        Some(squads_vault),
        runtime_metas.clone(),
        RunFlags::NONE,
        &bp,
        &[],
    ));
    assert_eq!(decode_kind(&r_exp), Some(GRANT_EXPIRED), "{r_exp:#?}");

    // Back inside valid window (slot = 500, ts = t0 + 1000).
    ctx.mollusk.sysvars.clock.unix_timestamp = t0 + 1_000;

    // Wrong rent_recipient (!= squads_vault) -> InvalidRentRecipient (6042).
    let r_bad_rr = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        true,
        keeper,
        false,
        false,
        Some(attacker),
        runtime_metas.clone(),
        RunFlags::NONE,
        &bp,
        &[],
    ));
    assert_eq!(
        decode_kind(&r_bad_rr),
        Some(INVALID_RENT_RECIPIENT),
        "{r_bad_rr:#?}"
    );

    // Failing Lighthouse Post-Condition Trailer aborts BEFORE auto-close (grant stays open!).
    let bad_trailer = encode_post_conditions(&[PostCondition::SolMinDelta {
        account_index: 2, // recipient
        min_delta: (escrow_amount + 1) as i64,
    }])
    .expect("trailer");
    let r_bad_pc = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        true,
        keeper,
        false,
        false,
        Some(squads_vault),
        runtime_metas.clone(),
        RunFlags::HAS_TRAILER,
        &bp,
        &bad_trailer,
    ));
    assert_eq!(
        decode_kind(&r_bad_pc),
        Some(POST_CONDITION_FAILED),
        "{r_bad_pc:#?}"
    );
    assert_eq!(lamports(&ctx, grant_pda), grant_rent);

    // Passing Lighthouse Post-Condition Trailer executes, auto-closes grant, refunds rent to
    // squads_vault (owner), and emits 64B OP_EMIT (template || grant_pda) + BEV2 (origin = 2)!
    let good_trailer = encode_post_conditions(&[
        PostCondition::SolMaxDebit {
            account_index: 1, // vault
            max_debit: escrow_amount,
        },
        PostCondition::SolMinDelta {
            account_index: 2, // recipient
            min_delta: escrow_amount as i64,
        },
    ])
    .expect("trailer");
    let squads_before = lamports(&ctx, squads_vault);
    let rec_before = lamports(&ctx, recipient);
    {
        let mut l = logger.borrow_mut();
        l.messages.clear();
        l.bytes_written = 0;
    }
    let ok_ix = run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        true,
        keeper,
        false,
        false,
        Some(squads_vault),
        runtime_metas,
        RunFlags::HAS_TRAILER,
        &bp,
        &good_trailer,
    );
    let r_ok = ctx.process_instruction(&ok_ix);
    assert!(r_ok.program_result.is_ok(), "{r_ok:#?}");
    assert_eq!(lamports(&ctx, recipient), rec_before + escrow_amount);
    assert_eq!(lamports(&ctx, squads_vault), squads_before + grant_rent);
    assert_eq!(lamports(&ctx, grant_pda), 0);
    assert!(ctx.account_store.borrow()[&grant_pda].data.is_empty());

    // Verify 64-byte OP_EMIT origin (template || grant_pda) AND 48-byte BEV2 (origin = 2).
    let mut emit_origin = Vec::with_capacity(GRANT_EMIT_ORIGIN_LEN);
    emit_origin.extend_from_slice(template.as_ref());
    emit_origin.extend_from_slice(grant_pda.as_ref());
    let mut emit_payload = b"ESCR".to_vec();
    emit_payload.extend_from_slice(&escrow_amount.to_le_bytes());

    let mut expected_bev2 = b"BEV2".to_vec();
    expected_bev2.extend_from_slice(&[2, RUN_EVENT_ORIGIN_GRANT, 0, 1]);
    expected_bev2.extend_from_slice(&1u64.to_le_bytes());
    expected_bev2.extend_from_slice(grant_pda.as_ref());
    assert_eq!(
        program_data_slices(&logger),
        vec![vec![emit_origin, emit_payload], vec![expected_bev2]]
    );

    // Replay immediately fails with InvalidGrantAccount (6034)!
    let replay = ctx.process_instruction(&ok_ix);
    assert_eq!(
        decode_kind(&replay),
        Some(INVALID_GRANT_ACCOUNT),
        "{replay:#?}"
    );

    // Also verify GrantExhausted (6040) on a non-auto-close max_runs=1 grant.
    let (cg_no_ac, _, _, grant_no_ac) = create_grant_ix(
        squads_vault,
        relayer_payer,
        template,
        1,
        1,
        GRANT_FLAG_PUBLIC_DELEGATE,
        0,
        1,
        expiry_ts,
        ready_slot,
        [0u8; 32],
        bound_params_hash(&bp),
        &[],
    );
    assert!(ctx.process_instruction(&cg_no_ac).program_result.is_ok());
    let run_no_ac = run_as_grant_ix(
        template,
        grant_no_ac,
        vault_pda,
        true,
        keeper,
        false,
        false,
        None,
        vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(recipient, false),
            AccountMeta::new_readonly(keeper, false),
        ],
        RunFlags::NONE,
        &bp,
        &[],
    );
    assert!(ctx.process_instruction(&run_no_ac).program_result.is_ok());
    let exhausted = ctx.process_instruction(&run_no_ac);
    assert_eq!(
        decode_kind(&exhausted),
        Some(GRANT_EXHAUSTED),
        "{exhausted:#?}"
    );
}

// =========================================================================
// 4. Use Case 3: Permissionless Pyth Stop-Loss Intent + OP_DUTCH_BOUNTY
// =========================================================================

#[test]
fn pyth_stop_loss_intent_and_dutch_bounty_ramp_on_sbf() {
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let solver = Pubkey::new_unique();
    let mint_sell = Pubkey::new_unique();
    let mint_buy = Pubkey::new_unique();
    let price_update_key = Pubkey::new_unique();
    let vault_src_ata = Pubkey::new_unique();
    let vault_dst_ata = Pubkey::new_unique();
    let solver_src_ata = Pubkey::new_unique();
    let solver_dst_ata = Pubkey::new_unique();

    let t0 = 1_800_000_000i64;
    let ready_slot = 1_000u64;
    let duration_slots = 100u64;
    let min_bounty = 10_000u64;
    let max_bounty = 50_000u64;
    let sell_amount = 1_000_000u64;
    let min_output = 2_500_000u64;
    let feed_id = [0xABu8; 32];
    let trigger_price = 150_00000000i64;

    let payload = vault_fixture("pyth-stop-loss-intent");
    let (template, _) = find_template_pda(&creator, 30);
    let (vault_pda, _) = find_vault_pda(&owner, &template, 0);

    let mut store = funded_accounts([creator, owner, solver], 10_000_000_000);
    store.insert(vault_pda, Account::new(1_000_000_000, 0, &system_program::id()));
    store.insert(
        mint_sell,
        token::create_account_for_mint(Mint {
            mint_authority: COption::Some(creator),
            supply: 100_000_000,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        }),
    );
    store.insert(
        mint_buy,
        token::create_account_for_mint(Mint {
            mint_authority: COption::Some(creator),
            supply: 100_000_000,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        }),
    );
    store.insert(
        vault_src_ata,
        token::create_account_for_token_account(token_account_state(
            mint_sell,
            vault_pda,
            10 * sell_amount,
        )),
    );
    store.insert(
        vault_dst_ata,
        token::create_account_for_token_account(token_account_state(mint_buy, vault_pda, 0)),
    );
    store.insert(
        solver_src_ata,
        token::create_account_for_token_account(token_account_state(
            mint_buy,
            solver,
            10 * min_output,
        )),
    );
    store.insert(
        solver_dst_ata,
        token::create_account_for_token_account(token_account_state(mint_sell, solver, 0)),
    );
    store.insert(
        price_update_key,
        build_pyth_price_update(feed_id, trigger_price - 500, 100, -8, t0 - 5, 1),
    );

    let mut ctx = context_with_clock_and_probe(store, ready_slot, t0);
    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            30,
            TEMPLATE_FLAG_IMMUTABLE,
            &payload,
        ))
        .program_result
        .is_ok());

    {
        let store_ref = ctx.account_store.borrow();
        let parsed = TemplateAccount::parse(&store_ref[&template].data).expect("parses");
        let caps = parsed.header().manifest().cap_flags();
        assert_ne!(caps & CAP_VAULT_ELIGIBLE, 0);
        assert_ne!(caps & CAP_USES_VAULT_SIGNING, 0);
        assert_ne!(caps & CAP_USES_GRANT_STATE, 0);
        assert_ne!(caps & CAP_USES_DUTCH_BOUNTY, 0);
    }

    let bp = encode_pyth_stop_loss_bound_params(
        feed_id,
        trigger_price,
        60,
        min_output,
        min_bounty,
        max_bounty,
        duration_slots,
        sell_amount,
    );
    let bp_hash = bound_params_hash(&bp);

    let runtime_metas = vec![
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new_readonly(token::ID, false),
        AccountMeta::new_readonly(price_update_key, false),
        AccountMeta::new(vault_pda, false),
        AccountMeta::new(vault_src_ata, false),
        AccountMeta::new(vault_dst_ata, false),
        AccountMeta::new(solver, true),
        AccountMeta::new(solver_src_ata, false),
        AccountMeta::new(solver_dst_ata, false),
    ];

    // Check 3 Dutch-auction points: at ready_slot (min), midpoint (avg), and >= ready + duration (max).
    let checkpoints = [
        (0u16, ready_slot, min_bounty),
        (1u16, ready_slot + duration_slots / 2, (min_bounty + max_bounty) / 2),
        (2u16, ready_slot + duration_slots + 25, max_bounty),
    ];
    for (grant_id, slot, expected_bounty) in checkpoints {
        let (cg_ix, _, _, grant_pda) = create_grant_ix(
            owner,
            owner,
            template,
            0,
            grant_id,
            GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            0,
            1,
            t0 + 3_600,
            ready_slot,
            [0u8; 32],
            bp_hash,
            &[],
        );
        assert!(ctx.process_instruction(&cg_ix).program_result.is_ok());

        // On first grant, verify price above trigger fails RequirementFailed (6018).
        if grant_id == 0 {
            ctx.account_store.borrow_mut().insert(
                price_update_key,
                build_pyth_price_update(feed_id, trigger_price + 1, 100, -8, t0 - 5, 1),
            );
            ctx.mollusk.sysvars.clock.slot = slot;
            let above_trigger = ctx.process_instruction(&run_as_grant_ix(
                template,
                grant_pda,
                vault_pda,
                true,
                solver,
                true,
                true,
                Some(owner),
                runtime_metas.clone(),
                RunFlags::NONE,
                &bp,
                &[],
            ));
            assert_eq!(
                decode_kind(&above_trigger),
                Some(REQUIREMENT_FAILED),
                "{above_trigger:#?}"
            );
            // Restore triggered price.
            ctx.account_store.borrow_mut().insert(
                price_update_key,
                build_pyth_price_update(feed_id, trigger_price - 500, 100, -8, t0 - 5, 1),
            );
        }

        ctx.mollusk.sysvars.clock.slot = slot;
        let vault_sol_before = lamports(&ctx, vault_pda);
        let solver_sol_before = lamports(&ctx, solver);
        let vault_src_before = token_amount(&ctx, vault_src_ata);
        let vault_dst_before = token_amount(&ctx, vault_dst_ata);
        let solver_src_before = token_amount(&ctx, solver_src_ata);
        let solver_dst_before = token_amount(&ctx, solver_dst_ata);

        let r = ctx.process_instruction(&run_as_grant_ix(
            template,
            grant_pda,
            vault_pda,
            true,
            solver,
            true,
            true,
            Some(owner),
            runtime_metas.clone(),
            RunFlags::NONE,
            &bp,
            &[],
        ));
        assert!(r.program_result.is_ok(), "grant {grant_id} slot {slot}: {r:#?}");
        assert_eq!(lamports(&ctx, vault_pda), vault_sol_before - expected_bounty);
        assert_eq!(lamports(&ctx, solver), solver_sol_before + expected_bounty);
        assert_eq!(token_amount(&ctx, vault_src_ata), vault_src_before - sell_amount);
        assert_eq!(token_amount(&ctx, vault_dst_ata), vault_dst_before + min_output);
        assert_eq!(token_amount(&ctx, solver_src_ata), solver_src_before - min_output);
        assert_eq!(token_amount(&ctx, solver_dst_ata), solver_dst_before + sell_amount);
        // Auto-closed cleanly!
        assert_eq!(lamports(&ctx, grant_pda), 0);
    }

    // InvalidDutchBounty (6050) when min_bounty > max_bounty.
    let bad_bp = encode_pyth_stop_loss_bound_params(
        feed_id,
        trigger_price,
        60,
        min_output,
        max_bounty + 1,
        max_bounty,
        duration_slots,
        sell_amount,
    );
    let (cg_bad, _, _, grant_bad) = create_grant_ix(
        owner,
        owner,
        template,
        0,
        99,
        GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        0,
        1,
        t0 + 3_600,
        ready_slot,
        [0u8; 32],
        bound_params_hash(&bad_bp),
        &[],
    );
    assert!(ctx.process_instruction(&cg_bad).program_result.is_ok());
    let r_bad_bounty = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_bad,
        vault_pda,
        true,
        solver,
        true,
        true,
        Some(owner),
        runtime_metas,
        RunFlags::NONE,
        &bad_bp,
        &[],
    ));
    assert_eq!(
        decode_kind(&r_bad_bounty),
        Some(INVALID_DUTCH_BOUNTY),
        "{r_bad_bounty:#?}"
    );
}

// =========================================================================
// 5. Adversarial Vault Security Tests (Writable Alias Blocking, Wrong Vault,
//    OOB Bound Params / Grant State)
// =========================================================================

#[test]
fn adversarial_vault_cpi_aliases_wrong_vault_and_oob_checks() {
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let other_owner = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let ro_target = Pubkey::new_unique();
    let normal_target = Pubkey::new_unique();

    // Template with `OP_INVOKE_VAULT_SIGNED` to PROBE_ID passing `(vault[VS], target[W])`, plus a
    // `strict_ro` account slot so we can test aliasing `grant_pda`, `template_pda`, and `strict_ro`
    // into `target[W]`.
    let mut b = ProgramBuilder::new();
    let probe_acct = b.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(PROBE_ID.to_bytes()),
        None,
        0,
    );
    let vault_acct = b.account(ACCOUNT_VAULT_SIGNER, None, None, 0);
    let target_acct = b.account(ACCOUNT_WRITABLE, None, None, 0);
    let _sro_acct = b.account(ACCOUNT_STRICT_READONLY, None, None, 0);
    let noop_data = b.blob(&[probe::NOOP]);
    let cpi = b.cpi(
        probe_acct,
        &[
            (vault_acct, ACCOUNT_VAULT_SIGNER),
            (target_acct, ACCOUNT_WRITABLE),
        ],
        &[Segment::Literal(noop_data)],
    );
    b.invoke_vault_signed(cpi, None);
    let probe_tpl_bytes = b.build().unwrap();

    let (template, _) = find_template_pda(&creator, 40);
    let (vault_pda, _) = find_vault_pda(&owner, &template, 0);
    let (other_vault_pda, _) = find_vault_pda(&other_owner, &template, 0);
    let (ballista_owned_vault, _) = find_vault_pda(&owner, &template, 9);

    let mut store = funded_accounts(
        [creator, owner, other_owner, delegate, ro_target, normal_target],
        10_000_000_000,
    );
    store.insert(vault_pda, Account::new(1_000_000, 0, &system_program::id()));
    store.insert(
        other_vault_pda,
        Account::new(1_000_000, 0, &system_program::id()),
    );
    // Maliciously Ballista-owned vault account (must be rejected!).
    store.insert(ballista_owned_vault, Account::new(1_000_000, 8, &ID));

    let ctx = context_with_clock_and_probe(store, 100, 1_800_000_000);
    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            40,
            TEMPLATE_FLAG_IMMUTABLE,
            &probe_tpl_bytes,
        ))
        .program_result
        .is_ok());

    let (cg_ix, _, _, grant_pda) = create_grant_ix(
        owner,
        owner,
        template,
        0,
        0,
        0,
        8,
        0,
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    assert!(ctx.process_instruction(&cg_ix).program_result.is_ok());

    // Baseline: passing normal_target writable succeeds!
    let ok = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new(normal_target, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert!(ok.program_result.is_ok(), "{ok:#?}");

    // 1. Passing grant_pda as writable CPI target -> StrictReadonlyViolation (6029)!
    let alias_grant = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new(grant_pda, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert_eq!(
        decode_kind(&alias_grant),
        Some(STRICT_READONLY_VIOLATION),
        "{alias_grant:#?}"
    );

    // 2. Passing template_pda as writable CPI target -> StrictReadonlyViolation (6029)!
    let mut tpl_w_ix = run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new(template, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    );
    tpl_w_ix.accounts[0].is_writable = true; // promote template writable at tx level
    let alias_tpl = ctx.process_instruction(&tpl_w_ix);
    assert_eq!(
        decode_kind(&alias_tpl),
        Some(STRICT_READONLY_VIOLATION),
        "{alias_tpl:#?}"
    );

    // 3. Passing strict_ro account aliased as writable CPI target -> StrictReadonlyViolation (6029)!
    let alias_sro = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new(ro_target, false),
            AccountMeta::new(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert_eq!(
        decode_kind(&alias_sro),
        Some(STRICT_READONLY_VIOLATION),
        "{alias_sro:#?}"
    );

    // 4. Attempting to sign for a different vault PDA in runtime ACCOUNT_VAULT_SIGNER slot -> AccountConstraintFailed (6023)!
    let wrong_vault_slot = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(other_vault_pda, false),
            AccountMeta::new(normal_target, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert_eq!(
        decode_kind(&wrong_vault_slot),
        Some(ACCOUNT_CONSTRAINT_FAILED),
        "{wrong_vault_slot:#?}"
    );

    // 5. Passing wrong vault_pda in prefix account 2 -> InvalidVaultAccount (6046)!
    let wrong_prefix_vault = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_pda,
        other_vault_pda,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(other_vault_pda, false),
            AccountMeta::new(normal_target, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert_eq!(
        decode_kind(&wrong_prefix_vault),
        Some(INVALID_VAULT_ACCOUNT),
        "{wrong_prefix_vault:#?}"
    );

    // 6. Ballista-owned vault_pda in RunAsGrant -> InvalidVaultAccount (6046)!
    let (cg_bo, _, _, grant_bo) = create_grant_ix(
        owner,
        owner,
        template,
        9,
        0,
        0,
        0,
        0,
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    assert!(ctx.process_instruction(&cg_bo).program_result.is_ok());
    let bo_run = ctx.process_instruction(&run_as_grant_ix(
        template,
        grant_bo,
        ballista_owned_vault,
        false,
        delegate,
        true,
        false,
        None,
        vec![
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(ballista_owned_vault, false),
            AccountMeta::new(normal_target, false),
            AccountMeta::new_readonly(ro_target, false),
        ],
        RunFlags::NONE,
        &[],
        &[],
    ));
    assert_eq!(
        decode_kind(&bo_run),
        Some(INVALID_VAULT_ACCOUNT),
        "{bo_run:#?}"
    );

    // 7. BoundParamsOutOfRange (6048) & GrantStateOutOfBounds (6049).
    let mut b_oob = ProgramBuilder::new();
    let mode_in = b_oob.input(INPUT_U64, 0);
    let mode = b_oob.load_input(mode_in);
    let zero = b_oob.const_u64(0);
    let is_bp = b_oob.cmp64(CMP_EQ, mode, zero);
    b_oob.if_else(
        is_bp,
        |t| {
            let v = t.read_bound_param_scalar(READ_U64, 0);
            let ok = t.cmp64(CMP_EQ, v, v);
            t.require(ok);
        },
        |e| {
            let v = e.read_grant_state(READ_U64, 8);
            let ok = e.cmp64(CMP_EQ, v, v);
            e.require(ok);
        },
    );
    let oob_bytes = b_oob.build().unwrap();
    assert!(ctx
        .process_instruction(&create_template_instruction_with_flags(
            creator,
            41,
            TEMPLATE_FLAG_IMMUTABLE,
            &oob_bytes,
        ))
        .program_result
        .is_ok());
    let (oob_tpl, _) = find_template_pda(&creator, 41);
    let (cg_oob, oob_vault, _, oob_grant) = create_grant_ix(
        owner,
        owner,
        oob_tpl,
        0,
        0,
        0,
        8, // only 8B state; reading u64 at off=8 is OOB!
        0,
        0,
        0,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH, // 0B bound params; reading u64 at off=0 is OOB!
        &[],
    );
    assert!(ctx.process_instruction(&cg_oob).program_result.is_ok());

    let r_bp_oob = ctx.process_instruction(&run_as_grant_ix(
        oob_tpl,
        oob_grant,
        oob_vault,
        false,
        delegate,
        true,
        false,
        None,
        vec![],
        RunFlags::NONE,
        &[],
        &0u64.to_le_bytes(),
    ));
    assert_eq!(
        decode_kind(&r_bp_oob),
        Some(BOUND_PARAMS_OUT_OF_RANGE),
        "{r_bp_oob:#?}"
    );

    let r_gs_oob = ctx.process_instruction(&run_as_grant_ix(
        oob_tpl,
        oob_grant,
        oob_vault,
        false,
        delegate,
        true,
        false,
        None,
        vec![],
        RunFlags::NONE,
        &[],
        &1u64.to_le_bytes(),
    ));
    assert_eq!(
        decode_kind(&r_gs_oob),
        Some(GRANT_STATE_OUT_OF_BOUNDS),
        "{r_gs_oob:#?}"
    );
}

// =========================================================================
// 6. VaultOwnerInvoke Escape Hatch (SOL, SPL Token, Arbitrary CPI, Security)
// =========================================================================

#[test]
fn vault_owner_invoke_escape_hatch_sol_spl_probe_and_security() {
    let owner = Pubkey::new_unique();
    let non_owner = Pubkey::new_unique();
    let rescue_dest = Pubkey::new_unique();
    let policy_template = Pubkey::new_unique(); // need NOT exist on-chain!
    let salt = 42u16;
    let (vault_pda, vault_bump) = find_vault_pda(&owner, &policy_template, salt);
    let (bo_vault, bo_bump) = find_vault_pda(&owner, &policy_template, 99);

    let mint = Pubkey::new_unique();
    let vault_ata = Pubkey::new_unique();
    let owner_ata = Pubkey::new_unique();

    let mut store = funded_accounts([owner, non_owner, rescue_dest], 10_000_000_000);
    store.insert(vault_pda, Account::new(2_000_000_000, 0, &system_program::id()));
    store.insert(bo_vault, Account::new(1_000_000, 8, &ID));
    store.insert(
        mint,
        token::create_account_for_mint(Mint {
            mint_authority: COption::Some(owner),
            supply: 10_000_000,
            decimals: 6,
            is_initialized: true,
            freeze_authority: COption::None,
        }),
    );
    store.insert(
        vault_ata,
        token::create_account_for_token_account(token_account_state(mint, vault_pda, 5_000_000)),
    );
    store.insert(
        owner_ata,
        token::create_account_for_token_account(token_account_state(mint, owner, 0)),
    );

    let ctx = context_with_clock_and_probe(store, 200, 1_800_000_000);

    // 1. Rescue native SOL via System::Transfer (passthrough mode).
    let mut sys_xfer = vec![2u8, 0, 0, 0];
    sys_xfer.extend_from_slice(&750_000u64.to_le_bytes());
    let dest_before = lamports(&ctx, rescue_dest);
    let vault_before = lamports(&ctx, vault_pda);
    let r_sol = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(system_program::id(), false),
            // CPI accounts for System::Transfer: [from(vault_pda), to(rescue_dest)]
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(&policy_template.to_bytes(), salt, vault_bump, None, &sys_xfer),
    });
    assert!(r_sol.program_result.is_ok(), "{r_sol:#?}");
    assert_eq!(lamports(&ctx, vault_pda), vault_before - 750_000);
    assert_eq!(lamports(&ctx, rescue_dest), dest_before + 750_000);

    // 2. Rescue SPL Token via spl_token::Transfer (explicit masks mode: writable=0b011, signer=0b100).
    let mut tok_xfer = vec![3u8];
    tok_xfer.extend_from_slice(&3_000_000u64.to_le_bytes());
    let r_tok = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(token::ID, false),
            // CPI accounts: [0: vault_ata(w), 1: owner_ata(w), 2: vault_pda(s)]
            AccountMeta::new(vault_ata, false),
            AccountMeta::new(owner_ata, false),
            AccountMeta::new_readonly(vault_pda, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            salt,
            vault_bump,
            Some((0b011, 0b100)),
            &tok_xfer,
        ),
    });
    assert!(r_tok.program_result.is_ok(), "{r_tok:#?}");
    assert_eq!(token_amount(&ctx, vault_ata), 2_000_000);
    assert_eq!(token_amount(&ctx, owner_ata), 3_000_000);

    // 3. Arbitrary CPI to PROBE_ID: probe returns bitmask of signer/writable flags it received!
    let r_probe = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            salt,
            vault_bump,
            None,
            &[probe::NOOP],
        ),
    });
    assert!(r_probe.program_result.is_ok(), "{r_probe:#?}");

    // 4. Security rejections:
    // a. Non-owner rejected with InvalidVaultAccount (6046) (PDA mismatch).
    let r_non_owner = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(non_owner, true),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(&policy_template.to_bytes(), salt, vault_bump, None, &sys_xfer),
    });
    assert_eq!(
        decode_kind(&r_non_owner),
        Some(INVALID_VAULT_ACCOUNT),
        "{r_non_owner:#?}"
    );

    // b. Missing owner signature -> MissingRequiredSignature.
    let r_nosig = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, false),
            AccountMeta::new(vault_pda, false),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
        data: encode_vault_owner_invoke(&policy_template.to_bytes(), salt, vault_bump, None, &[]),
    });
    assert_eq!(
        r_nosig.program_result,
        ProgramResult::Failure(ProgramError::MissingRequiredSignature)
    );

    // c. target_program == BALLISTA_ID -> SelfReentryForbidden (6047)!
    let r_self = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(ID, false),
        ],
        data: encode_vault_owner_invoke(&policy_template.to_bytes(), salt, vault_bump, None, &[]),
    });
    assert_eq!(
        decode_kind(&r_self),
        Some(SELF_REENTRY_FORBIDDEN),
        "{r_self:#?}"
    );

    // d. Ballista-owned vault_pda -> InvalidVaultAccount (6046)!
    let r_bo = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(bo_vault, false),
            AccountMeta::new_readonly(PROBE_ID, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            99,
            bo_bump,
            None,
            &[probe::NOOP],
        ),
    });
    assert_eq!(decode_kind(&r_bo), Some(INVALID_VAULT_ACCOUNT), "{r_bo:#?}");

    // e. Explicit mask privilege escalations: writable on ro -> AccountNotWritable (6033);
    //    signer on non-signer non-vault -> MissingRequiredSignature; out-of-range mask -> 6000.
    let r_esc_w = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            salt,
            vault_bump,
            Some((0b1, 0)),
            &[probe::NOOP],
        ),
    });
    assert_eq!(
        decode_kind(&r_esc_w),
        Some(ACCOUNT_NOT_WRITABLE),
        "{r_esc_w:#?}"
    );

    let r_esc_s = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            salt,
            vault_bump,
            Some((0, 0b1)),
            &[probe::NOOP],
        ),
    });
    assert_eq!(
        r_esc_s.program_result,
        ProgramResult::Failure(ProgramError::MissingRequiredSignature)
    );

    let r_oob_mask = ctx.process_instruction(&Instruction {
        program_id: ID,
        accounts: vec![
            AccountMeta::new_readonly(owner, true),
            AccountMeta::new_readonly(vault_pda, false),
            AccountMeta::new_readonly(PROBE_ID, false),
            AccountMeta::new_readonly(rescue_dest, false),
        ],
        data: encode_vault_owner_invoke(
            &policy_template.to_bytes(),
            salt,
            vault_bump,
            Some((0b10, 0)),
            &[probe::NOOP],
        ),
    });
    assert_eq!(
        decode_kind(&r_oob_mask),
        Some(INVALID_INSTRUCTION_DATA),
        "{r_oob_mask:#?}"
    );
}
