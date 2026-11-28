//! Verifies every `#region` snippet in `examples/docs_guides.rs` that the VitePress docs include:
//! - `policy-vault-daily-limit` compiles byte-for-byte identical to `fixtures/ai-agent-payment-vault.hex`
//! - `run-checked` builds a valid `RunChecked` instruction pinning hash and safety flags
//! - `post-condition-trailer` builds a valid `RunInline` instruction with `SolMaxDebit` trailer
//! - `inline-module` compiles cleanly with both Pyth and Jupiter pinned callees
//! - `fee-config` builds valid `InitFeeConfig`, `UpdateFeeConfig`, `CreateTemplate` (with treasury),
//!   and `CreateGrant` (with `fee_treasury`) instructions.

#[path = "../examples/docs_guides.rs"]
mod guides;

use ballista_sdk::ballista_common::instruction::{BallistaInstruction, RunFlags};
use ballista_sdk::ballista_common::template::{PostCondition, PostConditionTrailer};
use ballista_sdk::template::prelude::*;
use ballista_sdk::{
    find_fee_config_pda, find_program_data_pda, find_template_pda, CAP_ALL_PROGRAMS_PINNED,
    CAP_IMMUTABLE, CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY, CAP_NO_UNSCANNED_GROUPS,
    DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS, SYSTEM_PROGRAM_ID,
};
use solana_program::instruction::AccountMeta;

fn decode_hex(text: &str) -> Vec<u8> {
    let trimmed = text.trim();
    (0..trimmed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&trimmed[i..i + 2], 16).unwrap())
        .collect()
}

fn sweep_template() -> CompiledTemplate {
    Template::new()
        .input("reserve", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::signer().writable())
        .account("destination", account::writable())
        .step(step::let_("balance", lamports("vault")))
        .step(step::require(var("balance").gt(input("reserve"))).label("aboveReserve"))
        .step(system_transfer(
            "systemProgram",
            "vault",
            "destination",
            var("balance") - input("reserve"),
        ))
        .compile_immutable()
        .unwrap()
}

#[test]
fn policy_vault_daily_limit_matches_typescript_fixture_byte_for_byte() {
    let compiled = guides::policy_vault_daily_limit().unwrap();
    let expected = decode_hex(include_str!("../../../fixtures/ai-agent-payment-vault.hex"));
    assert_eq!(compiled.bytes, expected);
    assert!(is_vault_eligible(compiled.manifest.cap_flags()));
}

#[test]
fn run_checked_and_post_condition_trailer_build_exact_wire_instructions() {
    let compiled = sweep_template();
    let template_address = Pubkey::new_unique();
    let vault = Pubkey::new_unique();
    let destination = Pubkey::new_unique();

    let checked_ix =
        guides::run_checked_example(&compiled, template_address, vault, destination).unwrap();
    let expected_policy = CAP_ALL_PROGRAMS_PINNED
        | CAP_NO_SELF_REENTRY
        | CAP_NO_CLOCK_BRANCH
        | CAP_NO_UNSCANNED_GROUPS
        | CAP_IMMUTABLE;
    assert_eq!(
        BallistaInstruction::parse(&checked_ix.data).unwrap(),
        BallistaInstruction::RunChecked {
            run_flags: RunFlags::NONE,
            expected_payload_hash: &compiled.hash,
            required_cap_flags: expected_policy,
            run_data: &2_000_000u64.to_le_bytes(),
        }
    );

    let inline_ix =
        guides::post_condition_trailer_example(&compiled, vault, destination).unwrap();
    assert_eq!(inline_ix.accounts.len(), 3);
    let BallistaInstruction::RunInline {
        run_flags,
        program_bytes,
        run_data,
    } = BallistaInstruction::parse(&inline_ix.data).unwrap()
    else {
        panic!("expected RunInline");
    };
    assert_eq!(run_flags, RunFlags::HAS_TRAILER);
    assert_eq!(program_bytes, compiled.bytes.as_slice());
    assert_eq!(&run_data[..8], &2_000_000u64.to_le_bytes());
    let trailer = PostConditionTrailer::parse_for_accounts(&run_data[8..], 3).unwrap();
    let pcs: Vec<PostCondition<'_>> = trailer.iter().collect();
    assert_eq!(
        pcs,
        vec![PostCondition::SolMaxDebit {
            account_index: 1,
            max_debit: 500_000_000,
        }]
    );
}

#[test]
fn inline_module_compiles_with_pyth_and_jupiter_adapters() {
    let compiled = guides::inline_module_example().unwrap();
    assert_eq!(compiled.manifest.max_expanded_cpis, 1);
    assert_ne!(compiled.manifest.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
    assert_ne!(compiled.manifest.cap_flags() & CAP_NO_SELF_REENTRY, 0);
}

#[test]
fn fee_config_region_builds_valid_instructions_and_metas() {
    let upgrade_authority = Pubkey::new_unique();
    let fee_authority = Pubkey::new_unique();
    let treasury = Pubkey::new_unique();
    let creator = Pubkey::new_unique();
    let owner = Pubkey::new_unique();
    let template = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let payload = [0x42u8; 32];

    let [init_ix, update_ix, create_tpl_ix, create_grant_ix] = guides::fee_config_example(
        upgrade_authority,
        fee_authority,
        treasury,
        creator,
        &payload,
        owner,
        template,
        delegate,
    )
    .unwrap();

    let (fee_config, _) = find_fee_config_pda();
    let (program_data, _) = find_program_data_pda();
    let (tpl_pda, _) = find_template_pda(&creator, 7);

    assert_eq!(
        init_ix.accounts,
        vec![
            AccountMeta::new(upgrade_authority, true),
            AccountMeta::new(upgrade_authority, true),
            AccountMeta::new_readonly(program_data, false),
            AccountMeta::new(fee_config, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ]
    );
    assert_eq!(
        BallistaInstruction::parse(&init_ix.data).unwrap(),
        BallistaInstruction::InitFeeConfig {
            flags: 0,
            authority: &fee_authority.to_bytes(),
            treasury: &treasury.to_bytes(),
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        }
    );

    assert_eq!(
        update_ix.accounts,
        vec![
            AccountMeta::new_readonly(fee_authority, true),
            AccountMeta::new(fee_config, false),
        ]
    );
    assert_eq!(
        BallistaInstruction::parse(&update_ix.data).unwrap(),
        BallistaInstruction::UpdateFeeConfig {
            flags: 0,
            new_authority: &fee_authority.to_bytes(),
            new_treasury: &treasury.to_bytes(),
            template_fee_lamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
            grant_fee_lamports: DEFAULT_GRANT_FEE_LAMPORTS,
        }
    );

    assert_eq!(
        create_tpl_ix.accounts,
        vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(tpl_pda, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
            AccountMeta::new_readonly(fee_config, false),
            AccountMeta::new(treasury, false),
        ]
    );

    assert_eq!(create_grant_ix.accounts.len(), 7);
    assert_eq!(
        create_grant_ix.accounts[5],
        AccountMeta::new_readonly(fee_config, false)
    );
    assert_eq!(create_grant_ix.accounts[6], AccountMeta::new(treasury, false));
}
