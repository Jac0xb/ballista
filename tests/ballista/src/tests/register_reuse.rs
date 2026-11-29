//! BVM2 typed-bank register reuse fixtures executed end-to-end on SBF.
//!
//! Verifies that `fixtures/register-reuse-signed-quote.hex` (signed quote settlement + zero-rent
//! Merkle taker allowlist) and `fixtures/register-reuse-loop.hex` (counted loop with carried
//! totals and conditional transfers) pass verification, reuse registers across their typed banks,
//! and compute exact on-chain results.

use super::*;
use ballista_common::template::ProgramView;
use mollusk_svm::result::InstructionResult;

const REQUIREMENT_FAILED: u32 = 6018;
const LOOP_COUNT_EXCEEDED: u32 = 6025;
const MERKLE_LEAF_DOMAIN: &[u8] = b"BVM2LEAF";

type Context = MolluskContext<HashMap<Pubkey, Account>>;

fn reuse_fixture(name: &str) -> Vec<u8> {
    let hex = match name {
        "register-reuse-signed-quote" => {
            include_str!("../../../../fixtures/register-reuse-signed-quote.hex")
        }
        "register-reuse-loop" => include_str!("../../../../fixtures/register-reuse-loop.hex"),
        other => panic!("unknown fixture {other}"),
    };
    hex.trim()
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// Requires `payload` to parse, verify as BVM2, declare compact typed register banks, and execute
/// many more value-producing instructions than declared registers — proving linear-scan register
/// reuse ran.
fn assert_reuses_registers(payload: &[u8]) {
    let program = ProgramView::parse(payload).expect("the fixture parses");
    program
        .verify(&ID.to_bytes(), 0, None)
        .expect("the fixture verifies");
    let total_regs = program.header.regs_w64()
        + program.header.regs_w128()
        + program.header.regs_pk()
        + program.header.regs_bytes();
    let code_words = program.code.len();
    assert!(
        total_regs <= 32,
        "expected compact typed-bank allocation, got {total_regs} total registers"
    );
    assert!(
        code_words > total_regs * 3,
        "expected substantial register reuse ({code_words} code words vs {total_regs} total regs)"
    );
}

fn failed_step(result: &InstructionResult, name: &str) -> (u32, String) {
    let code = custom_code(result).unwrap_or_else(|| panic!("no custom error: {result:#?}"));
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../../fixtures/manifest.json")).expect("manifest");
    let label = manifest[name]["sourceMap"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["pc"] == code >> 16))
        .and_then(|entry| entry["label"].as_str())
        .unwrap_or_default()
        .to_owned();
    (code & 0xffff, label)
}

/// Computes a 2-leaf sorted Merkle tree over `BVM2LEAF || leaf` and returns `(root, proof_for_a)`.
fn two_leaf_merkle(a: &Pubkey, b: &Pubkey) -> ([u8; 32], [u8; 32]) {
    let la = solana_sha256_hasher::hashv(&[MERKLE_LEAF_DOMAIN, a.as_ref()]).to_bytes();
    let lb = solana_sha256_hasher::hashv(&[MERKLE_LEAF_DOMAIN, b.as_ref()]).to_bytes();
    let (left, right) = if la <= lb { (la, lb) } else { (lb, la) };
    let root = solana_sha256_hasher::hashv(&[&left, &right]).to_bytes();
    (root, lb)
}

/// Replaces the fixture's placeholder Merkle root `[0x55; 32]` in `pubkeys[]` with a real root for
/// our test takers while keeping every instruction, register, and sourceMap entry identical.
fn with_merkle_root(payload: &[u8], real_root: [u8; 32]) -> Vec<u8> {
    let mut patched = payload.to_vec();
    let placeholder = [0x55u8; 32];
    let pos = patched
        .windows(32)
        .position(|w| w == placeholder)
        .expect("fixture contains placeholder Merkle root [0x55; 32]");
    patched[pos..pos + 32].copy_from_slice(&real_root);
    ProgramView::parse(&patched)
        .and_then(|p| p.verify(&ID.to_bytes(), 0, None))
        .expect("patched fixture verifies");
    patched
}

/// Signed-quote settlement gated by a zero-rent Merkle taker allowlist.
#[test]
fn a_signed_quote_with_merkle_allowlist_settles_and_rejects_unlisted_takers() {
    const NAME: &str = "register-reuse-signed-quote";
    let raw_payload = reuse_fixture(NAME);
    assert_reuses_registers(&raw_payload);

    let creator = Pubkey::new_unique();
    let (maker_key, maker) = ed25519_keypair(9);
    let taker = Pubkey::new_unique();
    let other_allowed = Pubkey::new_unique();
    let unlisted_taker = Pubkey::new_unique();
    let (root, taker_proof) = two_leaf_merkle(&taker, &other_allowed);
    let payload = with_merkle_root(&raw_payload, root);

    let (base_mint, quote_mint) = (Pubkey::new_unique(), Pubkey::new_unique());
    let [taker_quote, maker_quote, maker_base, taker_base] = [(); 4].map(|_| Pubkey::new_unique());
    let mut accounts =
        funded_accounts([creator, maker, taker, unlisted_taker], 10_000_000_000);
    for mint in [base_mint, quote_mint] {
        accounts.insert(
            mint,
            token::create_account_for_mint(Mint {
                mint_authority: COption::None,
                supply: 1_000_000_000_000,
                decimals: 6,
                is_initialized: true,
                freeze_authority: COption::None,
            }),
        );
    }
    for (address, mint, owner, amount) in [
        (taker_quote, quote_mint, taker, 100_000_000),
        (maker_quote, quote_mint, maker, 0),
        (maker_base, base_mint, maker, 10_000_000),
        (taker_base, base_mint, taker, 0),
    ] {
        accounts.insert(
            address,
            token::create_account_for_token_account(token_account_state(mint, owner, amount)),
        );
    }
    let mut context = context(accounts);
    context.mollusk.sysvars.clock.unix_timestamp = 1_800_000_000;

    // Upload both the original unpatched fixture (verifies on-chain) and the test-rooted copy.
    assert!(context
        .process_instruction(&create_template_instruction(creator, 92, &raw_payload))
        .program_result
        .is_ok());
    let created = context.process_instruction(&create_template_instruction(creator, 93, &payload));
    assert!(
        created.program_result.is_ok(),
        "the upload verifies it: {created:#?}"
    );
    let (template, _) = find_template_pda(&creator, 93);

    // 2.5 quote units per base unit, at most 4 base units a settlement, valid for 60s.
    let message =
        quote_message(2_500_000, 4_000_000, 1_800_000_060, &taker, &base_mint, &quote_mint);
    let quote = ed25519_instruction(&maker_key, &message, 1, u16::MAX);

    let settle = |context: &Context, caller: Pubkey, amount: u64, proof: &[u8]| {
        let mut inputs = amount.to_le_bytes().to_vec();
        inputs.extend_from_slice(&(proof.len() as u16).to_le_bytes());
        inputs.extend_from_slice(proof);
        let run = run_instruction(
            template,
            vec![
                AccountMeta::new_readonly(sysvar::instructions::id(), false),
                AccountMeta::new_readonly(token::ID, false),
                AccountMeta::new_readonly(caller, true),
                AccountMeta::new_readonly(maker, true),
                AccountMeta::new(taker_quote, false),
                AccountMeta::new(maker_quote, false),
                AccountMeta::new(maker_base, false),
                AccountMeta::new(taker_base, false),
            ],
            &inputs,
        );
        context.process_transaction_instructions(&[quote.clone(), run])
    };

    // 1. Valid allowlisted taker with valid Merkle proof settles cleanly.
    let settled = settle(&context, taker, 3_000_001, &taker_proof);
    assert!(settled.program_result.is_ok(), "{settled:#?}");
    eprintln!(
        "signed quote with Merkle allowlist: {} CU",
        settled.compute_units_consumed
    );
    assert_eq!(token_amount(&context, taker_quote), 100_000_000 - 7_500_003);
    assert_eq!(token_amount(&context, maker_quote), 7_500_003);
    assert_eq!(token_amount(&context, maker_base), 10_000_000 - 3_000_001);
    assert_eq!(token_amount(&context, taker_base), 3_000_001);

    // 2. Invalid proof or unlisted taker fails at `takerAllowlisted`.
    let mut bad_proof = taker_proof;
    bad_proof[0] ^= 0xFF;
    assert_eq!(
        fixture_failure(&settle(&context, taker, 1_000, &bad_proof), NAME),
        Some((1, REQUIREMENT_FAILED, "takerAllowlisted".to_owned()))
    );
    assert_eq!(
        fixture_failure(&settle(&context, unlisted_taker, 1_000, &taker_proof), NAME),
        Some((1, REQUIREMENT_FAILED, "takerAllowlisted".to_owned()))
    );

    // 3. Quote expiry check still fires with exact step label.
    context.mollusk.sysvars.clock.unix_timestamp += 61;
    assert_eq!(
        fixture_failure(&settle(&context, taker, 1, &taker_proof), NAME),
        Some((1, REQUIREMENT_FAILED, "quoteHasNotExpired".to_owned()))
    );
}

/// The loop fixture: carried total & largest term flow across passes with conditional transfers.
#[test]
fn a_loop_past_64_registers_pays_each_term_and_returns_what_it_carried() {
    const NAME: &str = "register-reuse-loop";
    let payload = reuse_fixture(NAME);
    assert_reuses_registers(&payload);

    let creator = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let mut accounts = funded_accounts([creator, payer], 10_000_000_000);
    accounts.insert(
        recipient,
        Account::new(1_000_000_000, 0, &system_program::id()),
    );
    let context = context(accounts);
    let created = context.process_instruction(&create_template_instruction(creator, 94, &payload));
    assert!(
        created.program_result.is_ok(),
        "the upload verifies it: {created:#?}"
    );
    let (template, _) = find_template_pda(&creator, 94);
    let run = |passes: u64, stride: u64| {
        let metas = vec![
            AccountMeta::new_readonly(system_program::id(), false),
            AccountMeta::new(payer, true),
            AccountMeta::new(recipient, false),
        ];
        let mut inputs = passes.to_le_bytes().to_vec();
        inputs.extend_from_slice(&stride.to_le_bytes());
        context.process_instruction(&run_instruction(template, metas, &inputs))
    };

    for (passes, stride) in [(0u64, 1_000u64), (1, 1_000), (4, 1_000), (10, 7)] {
        let before = lamports(&context, recipient);
        let result = run(passes, stride);
        assert!(result.program_result.is_ok(), "{passes} passes: {result:#?}");
        let terms: Vec<u64> = (0..passes).map(|index| index * stride + 1).collect();
        let total: u64 = terms.iter().sum();
        let largest = terms.iter().copied().max().unwrap_or(0);
        let paid: u64 = terms.iter().step_by(2).sum();
        let mut returned = total.to_le_bytes().to_vec();
        returned.extend_from_slice(&largest.to_le_bytes());
        assert_eq!(result.return_data, returned, "{passes} passes of {stride}");
        assert_eq!(
            lamports(&context, recipient),
            before + paid,
            "{passes} passes of {stride}"
        );
    }

    // Eleven passes is over the loop's maximum of ten.
    let before = lamports(&context, recipient);
    let over = run(11, 1);
    assert_eq!(
        failed_step(&over, NAME),
        (LOOP_COUNT_EXCEEDED, "payTerms".to_owned())
    );
    assert_eq!(lamports(&context, recipient), before);
}
