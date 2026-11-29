//! The compute-unit cases, shared by the bencher and the ceiling test.
//!
//! Each case is one instruction against a fixed account set, built from the same `ProgramBuilder`
//! the SDK compiles to. `benches/compute_units.rs` benches them; `ceilings.rs` asserts none of
//! them costs more than the committed ceiling.
use ballista_common::instruction::{
    encode_close_grant, encode_create_grant, encode_create_template, encode_post_conditions,
    encode_revoke_grant, encode_run, encode_run_as_grant, encode_run_inline,
    encode_vault_owner_invoke, PostCondition, RunFlags, IX_RUN,
};
use ballista_common::template::{
    GrantAccountHeader, ProgramBuilder, ProgramView, Segment, TemplateAccountHeader,
    ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_STRICT_READONLY, ACCOUNT_WRITABLE,
    ALU128_CAST_U64_TO_U128, ALU64_ADD_U64, ALU64_BIT_AND_U64, ALU64_BIT_OR_U64,
    ALU64_BIT_XOR_U64, ALU64_BOOL_AND, ALU64_CAST_I64_TO_U64, ALU64_REM_U64, ALU64_SHL_U64,
    ALU64_SHR_U64, BANK_W64, CMP_EQ, CMP_GTE, CMP_LT, CMP_LTE, DATA_REG_U64,
    EMPTY_BOUND_PARAMS_HASH, FEE_CONFIG_SEED, GRANT_SEED, INPUT_BYTES, INPUT_U64,
    INSTRUCTIONS_SYSVAR_ID,
    IX_META_ACCT_COUNT, IX_META_ACCT_FLAGS, IX_META_ACCT_KEY, IX_META_COUNT, IX_META_CURRENT_IDX,
    IX_META_DATA_LEN, IX_META_PROGRAM, MUL_DIV_FLAG_IS_U128, MUL_DIV_FLAG_ROUND_UP, READ_I32,
    READ_U64, READ_U8, TEMPLATE_FLAG_IMMUTABLE, VAULT_SEED,
};
use mollusk_svm::{program::loader_keys::LOADER_V3, Mollusk};
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::{pubkey, Pubkey};
use solana_sdk_ids::{system_program, sysvar};

pub const BALLISTA_ELF: &[u8] = include_bytes!("../../../target/deploy/ballista.so");
pub const ID: Pubkey = pubkey!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");
const TEMPLATE_SEED: &[u8] = b"template";

/// Critic tooling. `Mollusk::default()` turns on every SVM feature, 15 of which mainnet does not
/// have (LiteSVM's `MAINNET_ACTIVE_FEATURES`, sourced 2026-09-15), and allows SIMD-0268's CPI depth
/// of 9 where mainnet allows 5. With `BALLISTA_MAINNET_FEATURES=1` this rebuilds the feature set,
/// the compute budget and the program cache to match mainnet; otherwise it is `Mollusk::default()`.
pub fn base_mollusk() -> Mollusk {
    let mut mollusk = Mollusk::default();
    if std::env::var("BALLISTA_MAINNET_FEATURES").as_deref() == Ok("1") {
        let mut features = solana_svm_feature_set::SVMFeatureSet::all_enabled();
        features.account_data_direct_mapping = false;
        features.blake3_syscall_enabled = false;
        features.block_revenue_sharing = false;
        features.deprecate_legacy_vote_ixs = false;
        features.direct_account_pointers_in_program_input = false;
        features.disable_sbpf_v0_execution = false;
        features.disable_sbpf_v0_v1_v2_deployment = false;
        features.enable_big_mod_exp_syscall = false;
        features.enable_sha512_syscall = false;
        features.increase_tx_account_lock_limit = false;
        features.raise_cpi_nesting_limit_to_8 = false;
        features.reenable_sbpf_v0_execution = false;
        features.remaining_compute_units_syscall_enabled = false;
        features.virtual_address_space_adjustments = false;
        features.vote_account_initialize_v2 = false;
        let budget = solana_compute_budget::compute_budget::ComputeBudget::new_with_defaults(false);
        mollusk.program_cache = mollusk_svm::program::ProgramCache::new(&features, &budget, false);
        mollusk.feature_set = features;
        mollusk.compute_budget = budget;
    }
    mollusk
}

/// A Mollusk instance with the program and a late clock, matching the other harnesses.
pub fn mollusk() -> Mollusk {
    let mut mollusk = Mollusk::default();
    mollusk.sysvars.clock.slot = 1_050;
    mollusk.sysvars.clock.unix_timestamp = 1_800_000_000;
    mollusk.add_program_with_loader_and_elf(&ID, &LOADER_V3, BALLISTA_ELF);
    mollusk
}

/// Distinct addresses drawn from a fixed sequence. `Pubkey::new_unique` counts globally and is
/// shared between parallel tests, which would make a template's PDA bump — and so its compute
/// cost — depend on what else ran first. These cases are compared against a recorded ceiling, so
/// they have to be reproducible.
fn key(index: u16) -> Pubkey {
    let mut bytes = [7u8; 32];
    bytes[..2].copy_from_slice(&index.to_le_bytes());
    Pubkey::new_from_array(bytes)
}

/// Every case, in a stable order.
pub fn cases() -> Vec<(&'static str, Case)> {
    let creator = key(0);
    vec![
        ("run, empty template", empty_run(creator)),
        ("run, inline empty template", inline_empty_run()),
        ("run, one system transfer", one_transfer(creator, 2)),
        ("run, inline one system transfer", inline_one_transfer()),
        (
            "run, one system transfer with post-condition",
            one_transfer_with_post_condition(creator, 16),
        ),
        ("run, payroll 8 rows", payroll(creator, 3, 8)),
        ("run, payroll 30 rows", payroll(creator, 4, 30)),
        ("run, sum 30 rows, no cpi", sum_rows(creator, 5, 30)),
        ("run, oracle band, no cpi", oracle_band(creator, 6)),
        ("run, pda derivation, bump search", pda_case(creator, 7, false)),
        ("run, pda derivation, bump supplied", pda_case(creator, 8, true)),
        ("run, log and return 16 bytes", output_case(creator, 12)),
        ("create template, payroll 30 rows", upload(9)),
        ("run, math opcodes, no cpi", math_ops(creator, 10)),
        ("run, count loop 30 passes, no cpi", count_loop(creator, 11, 30)),
        ("run, introspection, no cpi", introspection(creator, 13)),
        (
            "run, guard signer group over 8 token accounts, no cpi",
            guard_signer_group_case(creator, 14),
        ),
        (
            "run, merkle allowlist 4-level proof, no cpi",
            merkle_allowlist_case(creator, 15),
        ),
        (
            "create grant, ai agent vault",
            create_grant_ai_agent_case(creator, 17),
        ),
        (
            "run as grant, ai agent payment vault",
            run_as_grant_ai_agent_case(creator, 18),
        ),
        (
            "run as grant, dutch bounty, no cpi",
            run_as_grant_dutch_bounty_case(creator, 19),
        ),
        (
            "vault owner invoke, system transfer",
            vault_owner_invoke_case(creator, 20),
        ),
        ("revoke grant", revoke_grant_case(creator, 21)),
        ("close grant, owner", close_grant_case(creator, 22)),
    ]
}

/// One benchmark case: the instruction to run and the accounts it runs against.
pub struct Case {
    pub instruction: Instruction,
    pub accounts: Vec<(Pubkey, Account)>,
}

fn hashv(slices: &[&[u8]]) -> [u8; 32] {
    solana_sha256_hasher::hashv(slices).to_bytes()
}

/// Builds the finalized template account directly, so each case measures the run alone.
pub fn finalized_template(creator: &Pubkey, template_id: u16, payload: &[u8]) -> (Pubkey, Account) {
    let (address, bump) = Pubkey::find_program_address(
        &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
        &ID,
    );
    let hash = solana_sha256_hasher::hash(payload).to_bytes();
    let view = ProgramView::parse(payload).expect("valid BVM2 payload");
    let manifest = view
        .verify(&ID.to_bytes(), 0, Some(&hashv))
        .expect("payload verifies");
    let header = TemplateAccountHeader::new_finalized(
        creator.to_bytes(),
        template_id,
        bump,
        0,
        payload.len(),
        hash,
        manifest,
    )
    .expect("header");
    let mut data = header.as_bytes().to_vec();
    data.extend_from_slice(payload);
    let mut account = Account::new(10_000_000, data.len(), &ID);
    account.data = data;
    (address, account)
}

fn run_case(
    creator: Pubkey,
    template_id: u16,
    payload: Vec<u8>,
    runtime: Vec<(AccountMeta, Account)>,
    inputs: Vec<u8>,
) -> Case {
    run_case_with_flags(creator, template_id, payload, runtime, RunFlags::NONE, inputs)
}

fn run_case_with_flags(
    creator: Pubkey,
    template_id: u16,
    payload: Vec<u8>,
    runtime: Vec<(AccountMeta, Account)>,
    run_flags: RunFlags,
    run_data: Vec<u8>,
) -> Case {
    let (template, template_account) = finalized_template(&creator, template_id, &payload);
    let mut metas = vec![AccountMeta::new_readonly(template, false)];
    let mut accounts = vec![(template, template_account)];
    for (meta, account) in runtime {
        accounts.push((meta.pubkey, account));
        metas.push(meta);
    }
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: metas,
            data: encode_run(run_flags, &run_data),
        },
        accounts,
    }
}

fn inline_case(
    payload: Vec<u8>,
    runtime: Vec<(AccountMeta, Account)>,
    inputs: Vec<u8>,
) -> Case {
    let mut metas = Vec::with_capacity(runtime.len());
    let mut accounts = Vec::with_capacity(runtime.len());
    for (meta, account) in runtime {
        accounts.push((meta.pubkey, account));
        metas.push(meta);
    }
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: metas,
            data: encode_run_inline(RunFlags::NONE, &payload, &inputs),
        },
        accounts,
    }
}

fn system_program_account() -> Account {
    mollusk_svm::program::keyed_account_for_system_program().1
}

fn funded(index: u16) -> (Pubkey, Account) {
    (
        key(index),
        Account::new(1_000_000_000, 0, &system_program::id()),
    )
}

fn with_data(index: u16) -> (Pubkey, Account) {
    let mut account = Account::new(1_000_000_000, 128, &system_program::id());
    account.data[64..72].copy_from_slice(&7u64.to_le_bytes());
    (key(index), account)
}

fn empty_payload() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let flag = builder.const_bool(true);
    builder.require(flag);
    builder.build().expect("builds")
}

/// A template that asserts a constant: the floor any run pays before doing work.
fn empty_run(creator: Pubkey) -> Case {
    run_case(creator, 1, empty_payload(), Vec::new(), Vec::new())
}

/// Zero-rent ephemeral inline execution of the empty template.
fn inline_empty_run() -> Case {
    inline_case(empty_payload(), Vec::new(), Vec::new())
}

fn one_transfer_payload() -> Vec<u8> {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(system_program::id().to_bytes()),
        None,
        0,
    );
    let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let to = builder.account(ACCOUNT_WRITABLE, None, None, 0);
    let amount_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    let selector = builder.blob(&2u32.to_le_bytes());
    let cpi = builder.cpi(
        system,
        &[
            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (to, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(selector),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.invoke(cpi, None);
    builder.build().expect("builds")
}

/// One System transfer of an input amount: the smallest useful template.
fn one_transfer(creator: Pubkey, template_id: u16) -> Case {
    let (signer, signer_account) = funded(template_id * 100 + 1);
    let (recipient, recipient_account) = funded(template_id * 100 + 2);
    run_case(
        creator,
        template_id,
        one_transfer_payload(),
        vec![
            (
                AccountMeta::new_readonly(system_program::id(), false),
                system_program_account(),
            ),
            (AccountMeta::new(signer, true), signer_account),
            (AccountMeta::new(recipient, false), recipient_account),
        ],
        1_000u64.to_le_bytes().to_vec(),
    )
}

/// One System transfer executed ephemerally via `RunInline` with zero template rent.
fn inline_one_transfer() -> Case {
    let (signer, signer_account) = funded(2501);
    let (recipient, recipient_account) = funded(2502);
    inline_case(
        one_transfer_payload(),
        vec![
            (
                AccountMeta::new_readonly(system_program::id(), false),
                system_program_account(),
            ),
            (AccountMeta::new(signer, true), signer_account),
            (AccountMeta::new(recipient, false), recipient_account),
        ],
        1_000u64.to_le_bytes().to_vec(),
    )
}

/// One System transfer with a caller-attached Lighthouse v2 post-condition trailer verifying the
/// sender's maximum debit and recipient's minimum SOL delta.
fn one_transfer_with_post_condition(creator: Pubkey, template_id: u16) -> Case {
    let (signer, signer_account) = funded(template_id * 100 + 1);
    let (recipient, recipient_account) = funded(template_id * 100 + 2);
    let mut run_data = 1_000u64.to_le_bytes().to_vec();
    let trailer = encode_post_conditions(&[
        PostCondition::SolMaxDebit {
            account_index: 1,
            max_debit: 1_000,
        },
        PostCondition::SolMinDelta {
            account_index: 2,
            min_delta: 1_000,
        },
    ])
    .expect("trailer");
    run_data.extend_from_slice(&trailer);
    run_case_with_flags(
        creator,
        template_id,
        one_transfer_payload(),
        vec![
            (
                AccountMeta::new_readonly(system_program::id(), false),
                system_program_account(),
            ),
            (AccountMeta::new(signer, true), signer_account),
            (AccountMeta::new(recipient, false), recipient_account),
        ],
        RunFlags::HAS_TRAILER,
        run_data,
    )
}

/// A batch of `rows` System transfers, the payroll shape from the cookbook.
fn payroll(creator: Pubkey, template_id: u16, rows: u8) -> Case {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(system_program::id().to_bytes()),
        None,
        0,
    );
    let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let to = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
    builder.batch(rows, 1);
    let amount_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    builder.mark_carry_limits();
    let selector = builder.blob(&2u32.to_le_bytes());
    let cpi = builder.cpi(
        system,
        &[
            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (to, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(selector),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.for_each(|body| {
        body.invoke(cpi, None);
    });
    let (signer, signer_account) = funded(template_id * 100 + 1);
    let mut runtime = vec![
        (
            AccountMeta::new_readonly(system_program::id(), false),
            system_program_account(),
        ),
        (AccountMeta::new(signer, true), signer_account),
    ];
    for row in 0..rows {
        let (recipient, account) = funded(template_id * 100 + 2 + row as u16);
        runtime.push((AccountMeta::new(recipient, false), account));
    }
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        runtime,
        1_000u64.to_le_bytes().to_vec(),
    )
}

/// An account-data read and a band check: guardrails with no CPI at all.
fn oracle_band(creator: Pubkey, template_id: u16) -> Case {
    let mut builder = ProgramBuilder::new();
    let oracle = builder.account(ACCOUNT_STRICT_READONLY, None, None, 128);
    let price = builder.read_account_scalar(READ_U64, oracle, 64);
    let low_input = builder.input(INPUT_U64, 0);
    let high_input = builder.input(INPUT_U64, 0);
    let low = builder.load_input(low_input);
    let high = builder.load_input(high_input);
    let above = builder.cmp64(CMP_GTE, price, low);
    let below = builder.cmp64(CMP_LTE, price, high);
    let within = builder.alu64(ALU64_BOOL_AND, above, below);
    builder.require(within);
    let (account_key, account) = with_data(template_id * 100 + 1);
    let mut inputs = 1u64.to_le_bytes().to_vec();
    inputs.extend_from_slice(&1_000u64.to_le_bytes());
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(AccountMeta::new_readonly(account_key, false), account)],
        inputs,
    )
}

/// Wide arithmetic, `MUL_DIV`, `POW10`, bitwise ops, and signed reads.
fn math_ops(creator: Pubkey, template_id: u16) -> Case {
    let mut builder = ProgramBuilder::new();
    let oracle = builder.account(ACCOUNT_STRICT_READONLY, None, None, 128);
    // `with_data` stores 7 at offset 64: read as the oracle's i32 exponent, a scale of 10^7.
    let exponent_i64 = builder.read_account_scalar(READ_I32, oracle, 64);
    let exponent = builder.alu64_unary(ALU64_CAST_I64_TO_U64, exponent_i64);
    let scale = builder.pow10(false, exponent);
    // 3.0 units at that scale, priced at 12,345 each: 37,035.
    let amount = builder.const_u128(3 * 10u128.pow(7));
    let price = builder.const_u128(12_345);
    let value = builder.mul_div(MUL_DIV_FLAG_IS_U128, amount, price, scale);
    // A 30 basis-point fee on 1,000,003, rounded down and up: 3,000 and 3,001.
    let gross = builder.const_u64(1_000_003);
    let bps = builder.const_u64(30);
    let basis = builder.const_u64(10_000);
    let fee_floor = builder.mul_div(0, gross, bps, basis);
    let fee_ceiling = builder.mul_div(MUL_DIV_FLAG_ROUND_UP, gross, bps, basis);
    // What is left over past whole lots of 1,000: 3.
    let lot = builder.const_u64(1_000);
    let odd_lot = builder.alu64(ALU64_REM_U64, gross, lot);
    // A flag byte taken out of a word and put back: 0xab00 twice, which cancel.
    let flags = builder.const_u64(0xabcd);
    let mask = builder.const_u64(0xff00);
    let eight = builder.const_u64(8);
    let high = builder.alu64(ALU64_BIT_AND_U64, flags, mask);
    let byte = builder.alu64(ALU64_SHR_U64, high, eight);
    let back = builder.alu64(ALU64_SHL_U64, byte, eight);
    let cancelled = builder.alu64(ALU64_BIT_XOR_U64, back, high);
    let merged = builder.alu64(ALU64_BIT_OR_U64, cancelled, odd_lot);
    let expected_value = builder.const_u128(37_035);
    let value_right = builder.cmp128(CMP_EQ, value, expected_value);
    let rounded_up = builder.cmp64(CMP_LT, fee_floor, fee_ceiling);
    let three = builder.const_u64(3);
    let bits_right = builder.cmp64(CMP_EQ, merged, three);
    let both = builder.alu64(ALU64_BOOL_AND, value_right, rounded_up);
    let all = builder.alu64(ALU64_BOOL_AND, both, bits_right);
    builder.require(all);
    let _wide = builder.alu128_unary(ALU128_CAST_U64_TO_U128, three);
    let (account_key, account) = with_data(template_id * 100 + 1);
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(AccountMeta::new_readonly(account_key, false), account)],
        Vec::new(),
    )
}

/// The canonical-bump search against a single derivation with the bump supplied.
fn pda_case(creator: Pubkey, template_id: u16, supply_bump: bool) -> Case {
    let mut builder = ProgramBuilder::new();
    let program = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(system_program::id().to_bytes()),
        None,
        0,
    );
    let seed = builder.blob(b"seed");
    let derived = if supply_bump {
        let canonical = Pubkey::find_program_address(&[b"seed"], &system_program::id()).1;
        let bump = builder.const_u64(canonical as u64);
        builder.create_pda(program, bump, &[Segment::Literal(seed)])
    } else {
        builder.derive_pda(program, &[Segment::Literal(seed)])
    };
    let same = builder.eq_fixed(false, false, derived, derived);
    builder.require(same);
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(
            AccountMeta::new_readonly(system_program::id(), false),
            system_program_account(),
        )],
        Vec::new(),
    )
}

/// A read and an input, logged with a tag and then returned: the two output opcodes and their
/// syscalls, `sol_log_data` (2-slice template-attributed) and `sol_set_return_data`.
fn output_case(creator: Pubkey, template_id: u16) -> Case {
    let mut builder = ProgramBuilder::new();
    let oracle = builder.account(ACCOUNT_STRICT_READONLY, None, None, 128);
    let price = builder.read_account_scalar(READ_U64, oracle, 64);
    let amount_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    let tag = builder.blob(b"BOUT");
    builder.emit_data(&[
        Segment::Literal(tag),
        Segment::Register(DATA_REG_U64, price),
        Segment::Register(DATA_REG_U64, amount),
    ]);
    builder.set_return_data(&[
        Segment::Register(DATA_REG_U64, price),
        Segment::Register(DATA_REG_U64, amount),
    ]);
    let (account_key, account) = with_data(template_id * 100 + 1);
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(AccountMeta::new_readonly(account_key, false), account)],
        1_000u64.to_le_bytes().to_vec(),
    )
}

/// Reading and accumulating lamports on every row, with no CPI: the cost of iteration by itself.
fn sum_rows(creator: Pubkey, template_id: u16, rows: u8) -> Case {
    let mut builder = ProgramBuilder::new();
    let row = builder.row_account(ACCOUNT_STRICT_READONLY, None, None, 0);
    builder.batch(rows, 1);
    let total = builder.const_u64(0);
    builder.mark_carry_limits();
    builder.for_each(|body| {
        let lamports = body.account_lamports(row);
        let next = body.alu64(ALU64_ADD_U64, total, lamports);
        body.mov(BANK_W64, total, next);
    });
    let limit = builder.const_u64(u64::MAX);
    let under = builder.cmp64(CMP_LTE, total, limit);
    builder.require(under);
    let mut runtime = Vec::new();
    for row in 0..rows {
        let (address, account) = funded(template_id * 100 + 1 + row as u16);
        runtime.push((AccountMeta::new_readonly(address, false), account));
    }
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        runtime,
        Vec::new(),
    )
}

/// Adding up the pass index over thirty passes of a count loop: what a pass costs without rows.
fn count_loop(creator: Pubkey, template_id: u16, passes: u8) -> Case {
    let mut builder = ProgramBuilder::new();
    let count_input = builder.input(INPUT_U64, 0);
    let total = builder.const_u64(0);
    let count = builder.load_input(count_input);
    builder.mark_carry_limits();
    builder.repeat(count, passes, |body| {
        let index = body.loop_index();
        let next = body.alu64(ALU64_ADD_U64, total, index);
        body.mov(BANK_W64, total, next);
    });
    let limit = builder.const_u64(u64::MAX);
    let under = builder.cmp64(CMP_LTE, total, limit);
    builder.require(under);
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        Vec::new(),
        (passes as u64).to_le_bytes().to_vec(),
    )
}

/// Uploading a template in one instruction: the one-time cost a template pays before any run.
fn upload(template_id: u16) -> Case {
    let mut builder = ProgramBuilder::new();
    let system = builder.account(
        ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY,
        Some(system_program::id().to_bytes()),
        None,
        0,
    );
    let from = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
    let to = builder.row_account(ACCOUNT_WRITABLE, None, None, 0);
    builder.batch(30, 1);
    let amount_input = builder.input(INPUT_U64, 0);
    let amount = builder.load_input(amount_input);
    builder.mark_carry_limits();
    let selector = builder.blob(&2u32.to_le_bytes());
    let cpi = builder.cpi(
        system,
        &[
            (from, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
            (to, ACCOUNT_WRITABLE),
        ],
        &[
            Segment::Literal(selector),
            Segment::Register(DATA_REG_U64, amount),
        ],
    );
    builder.for_each(|body| {
        body.invoke(cpi, None);
    });
    let bytes = builder.build().expect("builds");
    let (signer, signer_account) = funded(template_id * 100 + 1);
    let (template, _) = Pubkey::find_program_address(
        &[TEMPLATE_SEED, signer.as_ref(), &template_id.to_le_bytes()],
        &ID,
    );
    let (fee_config, _) = Pubkey::find_program_address(&[FEE_CONFIG_SEED], &ID);
    let hash = solana_sha256_hasher::hash(&bytes).to_bytes();
    let data = encode_create_template(template_id, 0, &hash, &bytes);
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(signer, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data,
        },
        accounts: vec![
            (signer, signer_account),
            (template, Account::new(0, 0, &system_program::id())),
            mollusk_svm::program::keyed_account_for_system_program(),
            (fee_config, Account::new(0, 0, &system_program::id())),
        ],
    }
}

/// Every introspection and byte opcode once, against the run's own instruction. Alone in its
/// transaction it is instruction 0, the template is its first account, and its data is `[IX_RUN,
/// run_flags]` (2 bytes) followed by the one `u64` input (10 bytes total), which the template
/// compares with the same eight bytes read from an account.
fn introspection(creator: Pubkey, template_id: u16) -> Case {
    let (template, _) = Pubkey::find_program_address(
        &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
        &ID,
    );
    let mut builder = ProgramBuilder::new();
    let instructions = builder.account(
        ACCOUNT_STRICT_READONLY,
        Some(INSTRUCTIONS_SYSVAR_ID),
        None,
        0,
    );
    let oracle = builder.account(ACCOUNT_STRICT_READONLY, None, None, 128);
    builder.input(INPUT_U64, 0);
    let zero = builder.const_u64(0);
    let two = builder.const_u64(2);
    let at_price = builder.const_u64(64);
    let current = builder.ix_meta(IX_META_CURRENT_IDX, instructions, 0, 0);
    let input = builder.ix_read_bytes(instructions, current, two, 8);
    let ix_count = builder.ix_meta(IX_META_COUNT, instructions, 0, 0);
    let one_c = builder.const_u64(1);
    let c0 = builder.cmp64(CMP_EQ, ix_count, one_c);
    builder.require(c0);

    let ix_prog = builder.ix_meta(IX_META_PROGRAM, instructions, current, 0);
    let ballista_pk = builder.const_pubkey(ID.to_bytes());
    let c1 = builder.eq_fixed(false, false, ix_prog, ballista_pk);
    builder.require(c1);

    let acct_count = builder.ix_meta(IX_META_ACCT_COUNT, instructions, current, 0);
    let three_c = builder.const_u64(3);
    let c2 = builder.cmp64(CMP_EQ, acct_count, three_c);
    builder.require(c2);

    let first_acct = builder.ix_meta(IX_META_ACCT_KEY, instructions, current, zero);
    let tpl_pk = builder.const_pubkey(template.to_bytes());
    let c3 = builder.eq_fixed(false, false, first_acct, tpl_pk);
    builder.require(c3);

    let first_flags = builder.ix_meta(IX_META_ACCT_FLAGS, instructions, current, zero);
    let c4 = builder.cmp64(CMP_EQ, first_flags, zero);
    builder.require(c4);

    let data_len = builder.ix_meta(IX_META_DATA_LEN, instructions, current, 0);
    let ten_c = builder.const_u64(10);
    let c5 = builder.cmp64(CMP_EQ, data_len, ten_c);
    builder.require(c5);

    let disc = builder.ix_read_scalar(READ_U8, instructions, current, zero);
    let ix_run_c = builder.const_u64(IX_RUN as u64);
    let c6 = builder.cmp64(CMP_EQ, disc, ix_run_c);
    builder.require(c6);

    let oracle_bytes = builder.read_account_bytes_dyn(oracle, at_price, Err(8));
    let c7 = builder.eq_fixed(true, false, input, oracle_bytes);
    builder.require(c7);

    let input_len = builder.bytes_len(input);
    let eight_c = builder.const_u64(8);
    let c8 = builder.cmp64(CMP_EQ, input_len, eight_c);
    builder.require(c8);

    let (oracle_key, oracle_account) = with_data(template_id * 100 + 1);
    let mut case = run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(AccountMeta::new_readonly(oracle_key, false), oracle_account)],
        7u64.to_le_bytes().to_vec(),
    );
    // Mollusk builds the Instructions sysvar from the instruction when the case does not supply it.
    case.instruction
        .accounts
        .insert(1, AccountMeta::new_readonly(sysvar::instructions::id(), false));
    case
}

/// First-class anti-drain guard (`GUARD_SIGNER_GROUP`) over 8 writable token accounts: one
/// allowlisted destination owned by the signer plus seven third-party pool vaults.
fn guard_signer_group_case(creator: Pubkey, template_id: u16) -> Case {
    const TOKEN: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
    let mut builder = ProgramBuilder::new();
    let user = builder.account(ACCOUNT_SIGNER, None, None, 0);
    let destination = builder.account(ACCOUNT_WRITABLE, None, Some(TOKEN.to_bytes()), 165);
    builder.account_groups(1);
    builder.guard_signer_group(0, 0, user, 1u64 << destination);

    let token_account = |owner: Pubkey| {
        let mut account = Account::new(2_039_280, 165, &TOKEN);
        account.data[32..64].copy_from_slice(owner.as_ref());
        account
    };
    let (user_key, user_account) = funded(template_id * 100 + 1);
    let destination_key = key(template_id * 100 + 2);
    let mut runtime = vec![
        (AccountMeta::new_readonly(user_key, true), user_account),
        (
            AccountMeta::new(destination_key, false),
            token_account(user_key),
        ),
        // Group 0: the allowlisted destination, then seven pool vaults owned by other addresses.
        (
            AccountMeta::new(destination_key, false),
            token_account(user_key),
        ),
    ];
    for index in 0..7u16 {
        let vault = key(template_id * 100 + 10 + index);
        let pool_authority = key(template_id * 100 + 50 + index);
        runtime.push((AccountMeta::new(vault, false), token_account(pool_authority)));
    }
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        runtime,
        vec![8],
    )
}

/// Zero-rent Merkle allowlist verification: `SHA256` leaf hash + 4-level sorted `VERIFY_MERKLE`.
fn merkle_allowlist_case(creator: Pubkey, template_id: u16) -> Case {
    let member_key = key(template_id * 100 + 1);
    let siblings: [[u8; 32]; 4] = [
        [0x11; 32],
        [0x22; 32],
        [0x33; 32],
        [0x44; 32],
    ];
    let mut cur = solana_sha256_hasher::hash(member_key.as_ref()).to_bytes();
    let mut proof = Vec::with_capacity(128);
    for sib in &siblings {
        proof.extend_from_slice(sib);
        let (a, b) = if cur <= *sib { (&cur, sib) } else { (sib, &cur) };
        cur = solana_sha256_hasher::hashv(&[a, b]).to_bytes();
    }
    let root = cur;

    let mut builder = ProgramBuilder::new();
    let member = builder.account(ACCOUNT_SIGNER, None, None, 0);
    let proof_in = builder.input(INPUT_BYTES, 128);
    let member_pk = builder.account_key(member);
    let leaf = builder.sha256(&[Segment::Register(
        ballista_common::template::DATA_REG_PUBKEY,
        member_pk,
    )]);
    let root_reg = builder.const_pubkey(root);
    let proof_reg = builder.load_input(proof_in);
    let ok = builder.verify_merkle(false, leaf, root_reg, proof_reg);
    builder.require(ok);

    let mut inputs = (proof.len() as u16).to_le_bytes().to_vec();
    inputs.extend_from_slice(&proof);
    run_case(
        creator,
        template_id,
        builder.build().expect("builds"),
        vec![(
            AccountMeta::new_readonly(member_key, true),
            Account::new(1_000_000_000, 0, &system_program::id()),
        )],
        inputs,
    )
}

fn decode_hex_str(hex: &str) -> Vec<u8> {
    hex.trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn finalized_immutable_template(
    creator: &Pubkey,
    template_id: u16,
    payload: &[u8],
) -> (Pubkey, Account, [u8; 32]) {
    let (address, bump) = Pubkey::find_program_address(
        &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
        &ID,
    );
    let hash = solana_sha256_hasher::hash(payload).to_bytes();
    let view = ProgramView::parse(payload).expect("valid BVM2 payload");
    let manifest = view
        .verify(&ID.to_bytes(), TEMPLATE_FLAG_IMMUTABLE, Some(&hashv))
        .expect("immutable payload verifies");
    let header = TemplateAccountHeader::new_finalized(
        creator.to_bytes(),
        template_id,
        bump,
        TEMPLATE_FLAG_IMMUTABLE,
        payload.len(),
        hash,
        manifest,
    )
    .expect("header");
    let mut data = header.as_bytes().to_vec();
    data.extend_from_slice(payload);
    let mut account = Account::new(10_000_000, data.len(), &ID);
    account.data = data;
    (address, account, hash)
}

fn find_vault_pda(owner: &Pubkey, template: &Pubkey, salt: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[
            VAULT_SEED,
            owner.as_ref(),
            template.as_ref(),
            &salt.to_le_bytes(),
        ],
        &ID,
    )
}

fn find_grant_pda(vault: &Pubkey, grant_id: u16) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[GRANT_SEED, vault.as_ref(), &grant_id.to_le_bytes()], &ID)
}

#[allow(clippy::too_many_arguments)]
fn existing_grant_account(
    owner: &Pubkey,
    template: &Pubkey,
    payload_hash: [u8; 32],
    salt: u16,
    grant_id: u16,
    flags: u8,
    state_len: u8,
    delegate: [u8; 32],
    bound_params_hash: [u8; 32],
    max_runs: u32,
    expiry_ts: i64,
    ready_slot: u64,
) -> (Pubkey, u8, Pubkey, Account) {
    let (vault_pda, vault_bump) = find_vault_pda(owner, template, salt);
    let (grant_pda, grant_bump) = find_grant_pda(&vault_pda, grant_id);
    let header = GrantAccountHeader::new(
        grant_bump,
        vault_bump,
        flags,
        state_len,
        salt,
        grant_id,
        owner.to_bytes(),
        template.to_bytes(),
        payload_hash,
        delegate,
        bound_params_hash,
        max_runs,
        expiry_ts,
        ready_slot,
    )
    .expect("grant header");
    let mut data = Vec::with_capacity(header.as_bytes().len() + state_len as usize);
    data.extend_from_slice(header.as_bytes());
    data.resize(data.len() + state_len as usize, 0);
    let mut account = Account::new(3_000_000, data.len(), &ID);
    account.data = data;
    (vault_pda, vault_bump, grant_pda, account)
}

fn ai_agent_payload() -> Vec<u8> {
    decode_hex_str(include_str!("../../../fixtures/ai-agent-payment-vault.hex"))
}

/// Phase 2 `CreateGrant` for the AI Agent Payment Vault (16 B inline state).
fn create_grant_ai_agent_case(creator: Pubkey, template_id: u16) -> Case {
    let payload = ai_agent_payload();
    let (template, template_account, _) =
        finalized_immutable_template(&creator, template_id, &payload);
    let (owner, owner_account) = funded(template_id * 100 + 1);
    let delegate = key(template_id * 100 + 2);
    let (vault_pda, _) = find_vault_pda(&owner, &template, 0);
    let (grant_pda, _) = find_grant_pda(&vault_pda, 0);
    let (fee_config, _) = Pubkey::find_program_address(&[FEE_CONFIG_SEED], &ID);
    let data = encode_create_grant(
        0,
        0,
        0,
        16,
        0,
        0,
        0,
        &delegate.to_bytes(),
        &EMPTY_BOUND_PARAMS_HASH,
        &[],
    );
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new(owner, true),
                AccountMeta::new(owner, true),
                AccountMeta::new_readonly(template, false),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new_readonly(fee_config, false),
            ],
            data,
        },
        accounts: vec![
            (owner, owner_account),
            (template, template_account),
            (grant_pda, Account::new(0, 0, &system_program::id())),
            mollusk_svm::program::keyed_account_for_system_program(),
            (fee_config, Account::new(0, 0, &system_program::id())),
        ],
    }
}

/// Phase 2 `RunAsGrant` on `fixtures/ai-agent-payment-vault.hex` (branchless 24h cap + vault CPI).
fn run_as_grant_ai_agent_case(creator: Pubkey, template_id: u16) -> Case {
    let payload = ai_agent_payload();
    let (template, template_account, payload_hash) =
        finalized_immutable_template(&creator, template_id, &payload);
    let owner = key(template_id * 100 + 1);
    let (delegate, delegate_account) = funded(template_id * 100 + 2);
    let (recipient, recipient_account) = funded(template_id * 100 + 3);
    let mut bound_params = Vec::with_capacity(56);
    bound_params.extend_from_slice(&100_000u64.to_le_bytes());
    bound_params.extend_from_slice(&500_000u64.to_le_bytes());
    bound_params.extend_from_slice(&86_400i64.to_le_bytes());
    bound_params.extend_from_slice(recipient.as_ref());
    let bp_hash = solana_sha256_hasher::hash(&bound_params).to_bytes();

    let (vault_pda, _, grant_pda, grant_account) = existing_grant_account(
        &owner,
        &template,
        payload_hash,
        0,
        0,
        0,
        16,
        delegate.to_bytes(),
        bp_hash,
        0,
        0,
        0,
    );
    let data = encode_run_as_grant(RunFlags::NONE, &bound_params, &50_000u64.to_le_bytes());
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(template, false),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new(vault_pda, false),
                AccountMeta::new_readonly(delegate, true),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(recipient, false),
            ],
            data,
        },
        accounts: vec![
            (template, template_account),
            (grant_pda, grant_account),
            (vault_pda, Account::new(1_000_000_000, 0, &system_program::id())),
            (delegate, delegate_account),
            mollusk_svm::program::keyed_account_for_system_program(),
            (recipient, recipient_account),
        ],
    }
}

/// Phase 2 `RunAsGrant` exercising `OP_DUTCH_BOUNTY` linear interpolation at midpoint slot `1050`.
fn run_as_grant_dutch_bounty_case(creator: Pubkey, template_id: u16) -> Case {
    let mut b = ProgramBuilder::new();
    let min = b.read_bound_param_scalar(READ_U64, 0);
    let max = b.read_bound_param_scalar(READ_U64, 8);
    let dur = b.read_bound_param_scalar(READ_U64, 16);
    let bounty = b.dutch_bounty(min, max, dur, None);
    let expected = b.const_u64(30_000);
    let ok = b.cmp64(CMP_EQ, bounty, expected);
    b.require(ok);
    let payload = b.build().expect("builds");

    let (template, template_account, payload_hash) =
        finalized_immutable_template(&creator, template_id, &payload);
    let owner = key(template_id * 100 + 1);
    let (delegate, delegate_account) = funded(template_id * 100 + 2);
    let mut bound_params = Vec::with_capacity(24);
    bound_params.extend_from_slice(&10_000u64.to_le_bytes());
    bound_params.extend_from_slice(&50_000u64.to_le_bytes());
    bound_params.extend_from_slice(&100u64.to_le_bytes());
    let bp_hash = solana_sha256_hasher::hash(&bound_params).to_bytes();

    let (vault_pda, _, grant_pda, grant_account) = existing_grant_account(
        &owner,
        &template,
        payload_hash,
        0,
        0,
        0,
        0,
        delegate.to_bytes(),
        bp_hash,
        0,
        0,
        1_000, // midpoint at clock.slot = 1_050 -> 30_000
    );
    let data = encode_run_as_grant(RunFlags::NONE, &bound_params, &[]);
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(template, false),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new_readonly(vault_pda, false),
                AccountMeta::new_readonly(delegate, true),
            ],
            data,
        },
        accounts: vec![
            (template, template_account),
            (grant_pda, grant_account),
            (vault_pda, Account::new(1_000_000, 0, &system_program::id())),
            (delegate, delegate_account),
        ],
    }
}

/// Phase 2 `VaultOwnerInvoke` owner escape hatch rescuing native SOL via `System::Transfer`.
fn vault_owner_invoke_case(creator: Pubkey, template_id: u16) -> Case {
    let (template, _) = Pubkey::find_program_address(
        &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
        &ID,
    );
    let (owner, owner_account) = funded(template_id * 100 + 1);
    let (recipient, recipient_account) = funded(template_id * 100 + 2);
    let (vault_pda, vault_bump) = find_vault_pda(&owner, &template, 0);
    let mut cpi_data = vec![2u8, 0, 0, 0];
    cpi_data.extend_from_slice(&1_000u64.to_le_bytes());
    let data = encode_vault_owner_invoke(&template.to_bytes(), 0, vault_bump, None, &cpi_data);
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(owner, true),
                AccountMeta::new(vault_pda, false),
                AccountMeta::new_readonly(system_program::id(), false),
                AccountMeta::new(vault_pda, false),
                AccountMeta::new(recipient, false),
            ],
            data,
        },
        accounts: vec![
            (owner, owner_account),
            (vault_pda, Account::new(1_000_000_000, 0, &system_program::id())),
            mollusk_svm::program::keyed_account_for_system_program(),
            (recipient, recipient_account),
        ],
    }
}

/// Phase 2 `RevokeGrant` marking a grant permanently revoked.
fn revoke_grant_case(creator: Pubkey, template_id: u16) -> Case {
    let payload = ai_agent_payload();
    let (template, _, payload_hash) = finalized_immutable_template(&creator, template_id, &payload);
    let (owner, owner_account) = funded(template_id * 100 + 1);
    let delegate = key(template_id * 100 + 2);
    let (_, _, grant_pda, grant_account) = existing_grant_account(
        &owner,
        &template,
        payload_hash,
        0,
        0,
        0,
        16,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        0,
        0,
        0,
    );
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(owner, true),
                AccountMeta::new(grant_pda, false),
            ],
            data: encode_revoke_grant(),
        },
        accounts: vec![(owner, owner_account), (grant_pda, grant_account)],
    }
}

/// Phase 2 `CloseGrant` wiping a 216 B grant account and refunding rent to `owner`.
fn close_grant_case(creator: Pubkey, template_id: u16) -> Case {
    let payload = ai_agent_payload();
    let (template, _, payload_hash) = finalized_immutable_template(&creator, template_id, &payload);
    let (owner, owner_account) = funded(template_id * 100 + 1);
    let delegate = key(template_id * 100 + 2);
    let (_, _, grant_pda, grant_account) = existing_grant_account(
        &owner,
        &template,
        payload_hash,
        0,
        0,
        0,
        16,
        delegate.to_bytes(),
        EMPTY_BOUND_PARAMS_HASH,
        0,
        0,
        0,
    );
    Case {
        instruction: Instruction {
            program_id: ID,
            accounts: vec![
                AccountMeta::new_readonly(owner, true),
                AccountMeta::new(grant_pda, false),
                AccountMeta::new(owner, false),
            ],
            data: encode_close_grant(),
        },
        accounts: vec![(owner, owner_account), (grant_pda, grant_account)],
    }
}
