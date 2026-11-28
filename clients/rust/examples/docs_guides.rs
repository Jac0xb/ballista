//! Compiled Rust snippets included directly by the VitePress guide and example pages
//! (`docs/examples/policy-vaults.md`, `docs/guide/trust-model.md`,
//! `docs/guide/template-lifecycle.md`, `docs/guide/accounts-and-cpis.md`, and fee docs) via
//! `#region` markers so CI guarantees every documentation snippet compiles and stays in sync with
//! `ballista-sdk`.
//!
//! Verified by `tests/docs_guides.rs`.

#![allow(dead_code)]

use ballista_sdk::template::{CompileError, CompiledTemplate, RunError};
use solana_program::{instruction::Instruction, pubkey::Pubkey};

fn main() {}

/// AI agent payment vault with branchless rolling 24h cap (`docs/examples/policy-vaults.md`).
pub fn policy_vault_daily_limit() -> Result<CompiledTemplate, CompileError> {
    // #region policy-vault-daily-limit
    use ballista_sdk::template::prelude::*;

    let ai_agent_vault = Template::new()
        .emit_event()
        .input("amount", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("recipient", account::writable())
        .step(step::require(input("amount").gt(u64(0))).label("amountIsPositive"))
        .step(
            step::require(input("amount").lte(read_bound_param(0u16, ReadType::U64)))
                .label("withinPerTxCap"),
        )
        .step(
            step::require(
                account_key("recipient").eq(read_bound_param(24u16, ReadType::Pubkey)),
            )
            .label("recipientMatchesBound"),
        )
        .steps(
            grant_daily_limit(input("amount"), read_bound_param(8u16, ReadType::U64))
                .window_seconds(read_bound_param(16u16, ReadType::I64))
                .state_offset(0)
                .name("daily"),
        )
        .step(step::let_("vaultBefore", lamports("vault")).label("snapshotVaultBefore"))
        .step(
            vault_system_transfer("systemProgram", "vault", "recipient", input("amount"))
                .label("payFromVault"),
        )
        .step(
            step::require((var("vaultBefore") - lamports("vault")).eq(input("amount")))
                .label("exactVaultDebit"),
        );

    let compiled = ai_agent_vault.compile_immutable()?;
    // #endregion policy-vault-daily-limit
    Ok(compiled)
}

/// Pinning `expected_payload_hash` and `required_cap_flags` on chain (`docs/guide/trust-model.md`).
pub fn run_checked_example(
    compiled: &CompiledTemplate,
    template_address: Pubkey,
    vault: Pubkey,
    destination: Pubkey,
) -> Result<Instruction, RunError> {
    // #region run-checked
    use ballista_sdk::{
        CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE, CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY,
        CAP_NO_UNSCANNED_GROUPS, SYSTEM_PROGRAM_ID,
    };

    let safe_policy = CAP_ALL_PROGRAMS_PINNED
        | CAP_NO_SELF_REENTRY
        | CAP_NO_CLOCK_BRANCH
        | CAP_NO_UNSCANNED_GROUPS
        | CAP_IMMUTABLE;

    let ix = compiled
        .run(template_address)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("vault", vault)
        .account("destination", destination)
        .input("reserve", 2_000_000u64)
        .checked_instruction(safe_policy)?;
    // #endregion run-checked
    Ok(ix)
}

/// Ephemeral `RunInline` with a Lighthouse post-condition trailer
/// (`docs/guide/template-lifecycle.md`).
pub fn post_condition_trailer_example(
    compiled: &CompiledTemplate,
    vault: Pubkey,
    destination: Pubkey,
) -> Result<Instruction, RunError> {
    // #region post-condition-trailer
    use ballista_sdk::{PostConditionBuilder, SYSTEM_PROGRAM_ID};

    let ix = compiled
        .run_inline()
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("vault", vault)
        .account("destination", destination)
        .input("reserve", 2_000_000u64)
        .trailer(PostConditionBuilder::new().sol_max_debit(1u8, 500_000_000))
        .inline_instruction()?;
    // #endregion post-condition-trailer
    Ok(ix)
}

/// Compile-time module inlining with built-in protocol adapters
/// (`docs/guide/accounts-and-cpis.md`).
pub fn inline_module_example() -> Result<CompiledTemplate, CompileError> {
    // #region inline-module
    use ballista_sdk::template::prelude::*;

    let pyth = pyth_price_adapter(None, Some(60), true);
    let jup = jupiter_route_adapter(0, 531);

    let oracle_swap = Template::new()
        .step(step::inline(
            pyth,
            InlineModuleOptions::new()
                .prefix("oracle")
                .bind_export("price", "oraclePrice"),
        ))
        .step(step::inline(jup, InlineModuleOptions::new().prefix("swap")))
        .step(step::require(var("oraclePrice").gt(i64(0))));

    let compiled = oracle_swap.compile()?;
    // #endregion inline-module
    Ok(compiled)
}

/// Protocol creation fee configuration and fee-enabled creation builders.
#[allow(clippy::too_many_arguments)]
pub fn fee_config_example(
    upgrade_authority: Pubkey,
    fee_authority: Pubkey,
    treasury: Pubkey,
    creator: Pubkey,
    payload: &[u8],
    owner: Pubkey,
    template: Pubkey,
    delegate: Pubkey,
) -> Result<[Instruction; 4], Box<dyn std::error::Error>> {
    // #region fee-config
    use ballista_sdk::{
        create_grant, create_template_instruction_with_fee, init_fee_config, update_fee_config,
        CreateGrantParams, InitFeeConfigParams, UpdateFeeConfigParams,
        DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS,
    };

    // 1. Initialize the singleton FeeConfig PDA (signed by the program upgrade authority).
    let init_ix = init_fee_config(
        &InitFeeConfigParams::new(upgrade_authority, fee_authority, treasury)
            .template_fee_lamports(DEFAULT_TEMPLATE_FEE_LAMPORTS)
            .grant_fee_lamports(DEFAULT_GRANT_FEE_LAMPORTS),
    )?;

    // 2. Update fees or rotate treasury/authority later (signed by current FeeConfig.authority).
    let update_ix = update_fee_config(&UpdateFeeConfigParams::new(
        fee_authority,
        treasury,
        DEFAULT_TEMPLATE_FEE_LAMPORTS,
        DEFAULT_GRANT_FEE_LAMPORTS,
    ))?;

    // 3. Pass `Some(treasury)` on template and grant creations whenever the active fee is > 0.
    let create_tpl_ix =
        create_template_instruction_with_fee(creator, 7, true, payload, Some(treasury));

    let create_grant_ix = create_grant(
        &CreateGrantParams::private(owner, template, delegate).fee_treasury(treasury),
    )?;
    // #endregion fee-config
    Ok([init_ix, update_ix, create_tpl_ix, create_grant_ix])
}
