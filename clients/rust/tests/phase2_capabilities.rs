//! Comprehensive Phase 2 Ballista Capabilities test suite (`PolicyVault` + `Grant` +
//! `VaultOwnerInvoke` + `OP_INVOKE_VAULT_SIGNED` + `OP_DUTCH_BOUNTY`):
//! - 100% byte-for-byte parity with TypeScript fixtures on all 3 flagship Phase 2 templates:
//!   `ai-agent-payment-vault` (336 B), `deferred-squads-swap` (840 B), `pyth-stop-loss-intent` (702 B)
//! - All Phase 2 opcodes (`38..=42`), `META_GRANT_*` (`8..=14`), `ACCOUNT_VAULT_SIGNER`, and
//!   compile-time `TemplateModule` inlining with Phase 2 steps/expressions
//! - Strict Vault Gate capability checks (`is_vault_eligible`, `missing_vault_eligibility_caps`,
//!   `check_strict_vault_gate`, clock-taint laundering & unguarded-group rejections)
//! - Deterministic PDAs, `decode_grant_account`, `BoundParamsBuilder` / `encode_bound_params`,
//!   `hash_bound_params`, `compute_dutch_bounty`, and instructions `9..=13` round-tripping
//! - `BEV2` `RunOrigin::Grant`, 64B `OP_EMIT`, runtime `6034..=6051`, verifier `6138`
//!   (`VaultPolicyNotEligible`), and exact parity with `fixtures/{runtime,verifier}-error-names.txt`

use ballista_sdk::ballista_common::instruction::*;
use ballista_sdk::ballista_common::template::{
    GrantAccountError, GrantAccountHeader, PostCondition, PostConditionTrailer, ProgramView,
    CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_PINNED, CAP_HAS_GROUPS, CAP_IMMUTABLE,
    CAP_NO_CLOCK_BRANCH, CAP_NO_SELF_REENTRY, CAP_NO_UNSCANNED_GROUPS, CAP_USES_CLOCK,
    CAP_USES_DUTCH_BOUNTY, CAP_USES_GRANT_STATE, CAP_USES_VAULT_SIGNING, CAP_VAULT_ELIGIBLE,
    CAP_VAULT_ELIGIBLE_REQUIREMENTS, EMPTY_BOUND_PARAMS_HASH, GRANT_ACCOUNT_HEADER_LEN,
    GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED,
    MAX_BOUND_PARAMS_BYTES, MAX_CPI_DATA_LEN, MAX_GRANT_STATE_LEN,
};
use ballista_sdk::template::prelude::*;
use ballista_sdk::{
    close_grant, close_grant_for_program, create_grant, create_grant_for_program,
    decode_ballista_error, decode_emit_event, decode_run_event, disassemble_template,
    inspect_template_with_options, program_data, revoke_grant, revoke_grant_for_program,
    run_as_grant, run_as_grant_for_program, try_hash_bound_params, vault_owner_invoke,
    vault_owner_invoke_for_program, BallistaOutput, EmitEvent, ErrorSource, RunEvent, RunOrigin,
    GRANT_EMIT_ORIGIN_LEN, ID, RUN_EVENT_ORIGIN_GRANT,
};
use solana_program::instruction::AccountMeta;

const JUPITER_V6: Pubkey = pubkey!("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
const PYTH_RECEIVER: Pubkey = pubkey!("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");

const TOKEN_ACCOUNT_MINT_OFFSET: u16 = 0;
const TOKEN_ACCOUNT_OWNER_OFFSET: u16 = 32;
const TOKEN_ACCOUNT_AMOUNT_OFFSET: u16 = 64;
const TOKEN_ACCOUNT_LENGTH: u32 = 165;
const SPL_MINT_LENGTH: u32 = 82;
const SPL_MINT_DECIMALS_OFFSET: u16 = 44;

const PYTH_LENGTH: u32 = 134;
const PYTH_VERIFICATION_LEVEL: u16 = 40;
const PYTH_VERIFICATION_LEVEL_FULL: u64 = 1;
const PYTH_FEED_ID: u16 = 41;
const PYTH_PRICE: u16 = 73;
const PYTH_EXPONENT: u16 = 89;
const PYTH_PUBLISH_TIME: u16 = 93;

const JUPITER_ROUTE_TAIL_LENGTH: u64 = 19;
const JUPITER_ROUTE_MIN_ARGS_LENGTH: u64 = 4 + JUPITER_ROUTE_TAIL_LENGTH;
const JUPITER_ROUTE_MAX_ARGS_LENGTH: u16 = 531;

fn decode_hex(text: &str) -> Vec<u8> {
    let trimmed = text.trim();
    assert_eq!(trimmed.len() % 2, 0, "fixture hex must have even length");
    (0..trimmed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&trimmed[i..i + 2], 16).unwrap())
        .collect()
}

fn encode_b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn first_difference(expected: &[u8], actual: &[u8]) -> String {
    let (expected, actual) = match (ProgramView::parse(expected), ProgramView::parse(actual)) {
        (Ok(expected), Ok(actual)) => (expected, actual),
        (_, Err(error)) => return format!("Rust payload does not parse: {error:?}"),
        (Err(error), _) => return format!("fixture does not parse: {error:?}"),
    };
    if expected.header != actual.header {
        return format!(
            "headers differ:\n  expected {:?}\n  actual   {:?}",
            expected.header, actual.header
        );
    }
    macro_rules! cmp_table {
        ($($table:ident),*) => {$(
            if expected.$table != actual.$table {
                let idx = expected
                    .$table
                    .iter()
                    .zip(actual.$table.iter())
                    .position(|(l, r)| l != r);
                return format!(
                    "{} differ at {:?} (len {} vs {}):\n  expected {:?}\n  actual   {:?}",
                    stringify!($table),
                    idx,
                    expected.$table.len(),
                    actual.$table.len(),
                    idx.map(|i| expected.$table[i]),
                    idx.map(|i| actual.$table[i]),
                );
            }
        )*};
    }
    cmp_table!(
        accounts,
        inputs,
        consts_u64,
        code,
        cpis,
        cpi_accounts,
        data_segments,
        pubkeys
    );
    if expected.blob != actual.blob {
        return format!(
            "blobs differ:\n  expected {:?}\n  actual   {:?}",
            expected.blob, actual.blob
        );
    }
    "no table differs".into()
}

// --------------------------------------------------------------------------- 1. Flagship Templates

/// Mirrors `clients/js/examples/ai-agent-payment-vault.ts` one-to-one.
fn build_ai_agent_payment_vault() -> Template {
    let amount = input("amount");
    Template::new()
        .emit_event()
        .input("amount", Type::U64)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("recipient", account::writable())
        .step(step::require(amount.gt(u64(0))).label("amountIsPositive"))
        .step(
            step::require(amount.lte(read_bound_param(0u16, ReadType::U64)))
                .label("withinPerTxCap"),
        )
        .step(
            step::require(account_key("recipient").eq(read_bound_param(24u16, ReadType::Pubkey)))
                .label("recipientMatchesBound"),
        )
        .steps(
            grant_daily_limit(amount.clone(), read_bound_param(8u16, ReadType::U64))
                .window_seconds(read_bound_param(16u16, ReadType::I64))
                .state_offset(0)
                .name("daily"),
        )
        .step(step::let_("vaultBefore", lamports("vault")).label("snapshotVaultBefore"))
        .step(
            vault_system_transfer("systemProgram", "vault", "recipient", amount.clone())
                .label("payFromVault"),
        )
        .step(
            step::require((var("vaultBefore") - lamports("vault")).eq(amount))
                .label("exactVaultDebit"),
        )
}

/// Mirrors `clients/js/examples/deferred-squads-swap.ts` one-to-one.
fn build_deferred_squads_swap() -> Template {
    let balance_of = |name: &str| account_data(name, TOKEN_ACCOUNT_AMOUNT_OFFSET, ReadType::U64);
    let route_args = input("routeArgs");
    let route_len = var("routeLen");
    let pyth_disc = anchor_account_discriminator("PriceUpdateV2");
    let jup_route = anchor_discriminator("route");

    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .account("jupiter", account::program(JUPITER_V6))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "priceUpdate",
            account::readonly()
                .owner(PYTH_RECEIVER)
                .min_data_length(PYTH_LENGTH)
                .discriminator(pyth_disc),
        )
        .account("vault", account::vault_signer())
        .account(
            "sourceAta",
            account::writable()
                .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                .min_data_length(TOKEN_ACCOUNT_LENGTH),
        )
        .account(
            "daoDestAta",
            account::writable()
                .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                .min_data_length(TOKEN_ACCOUNT_LENGTH),
        )
        .account(
            "sourceMint",
            account::readonly()
                .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                .min_data_length(SPL_MINT_LENGTH),
        )
        .account(
            "destinationMint",
            account::readonly()
                .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
                .min_data_length(SPL_MINT_LENGTH),
        )
        .account_group("routeAccounts")
        .step(
            step::require(account_key("daoDestAta").eq(read_bound_param(56u16, ReadType::Pubkey)))
                .label("daoDestMatchesBound"),
        )
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(account_key("vault")),
            )
            .label("sourceOwnedByVault"),
        )
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_MINT_OFFSET, ReadType::Pubkey)
                    .eq(account_key("sourceMint")),
            )
            .label("sourceMintMatches"),
        )
        .step(
            step::require(
                account_data("daoDestAta", TOKEN_ACCOUNT_MINT_OFFSET, ReadType::Pubkey)
                    .eq(account_key("destinationMint")),
            )
            .label("destinationMintMatches"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_VERIFICATION_LEVEL, ReadType::U8)
                    .eq(u64(PYTH_VERIFICATION_LEVEL_FULL)),
            )
            .label("priceIsFullyVerified"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_FEED_ID, ReadType::Pubkey)
                    .eq(read_bound_param(24u16, ReadType::Pubkey)),
            )
            .label("priceIsBoundFeed"),
        )
        .step(
            step::require(
                (clock_unix_timestamp()
                    - account_data("priceUpdate", PYTH_PUBLISH_TIME, ReadType::I64))
                .lte(read_bound_param(16u16, ReadType::I64)),
            )
            .label("oracleIsFresh"),
        )
        .step(
            step::let_(
                "oraclePrice",
                account_data("priceUpdate", PYTH_PRICE, ReadType::I64),
            )
            .label("readOraclePrice"),
        )
        .step(step::require(var("oraclePrice").gt(i64(0))).label("oraclePriceIsPositive"))
        .step(step::let_("inAmount", read_bound_param(0u16, ReadType::U64)).label("readBoundInAmount"))
        .step(step::let_("routeLen", bytes_length(route_args.clone())).label("measureRouteArgs"))
        .step(
            step::require(route_len.gte(u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)))
                .label("routeArgsWellFormed"),
        )
        .step(
            step::require(
                read_bytes(route_args.clone(), route_len.clone() - u64(1), ReadType::U8).eq(u64(0)),
            )
            .label("zeroPlatformFee"),
        )
        .step(
            step::require(
                read_bytes(
                    route_args.clone(),
                    route_len - u64(JUPITER_ROUTE_TAIL_LENGTH),
                    ReadType::U64,
                )
                .eq(var("inAmount")),
            )
            .label("routeInAmountMatchesBound"),
        )
        .step(
            step::guard_signer_group("routeAccounts", "vault")
                .allow("sourceAta")
                .allow("daoDestAta")
                .label("guardRouteAccounts"),
        )
        .step(step::snapshot("sourceBefore", balance_of("sourceAta")).label("snapshotSourceBefore"))
        .step(step::snapshot("destBefore", balance_of("daoDestAta")).label("snapshotDestBefore"))
        .step(
            step::invoke_vault_signed("jupiter")
                .readonly("tokenProgram")
                .vault_signer("vault")
                .writable("sourceAta")
                .writable("daoDestAta")
                .account_group("routeAccounts")
                .data(data::literal(jup_route))
                .data(data::bytes(route_args))
                .label("swapFromVault"),
        )
        .step(
            step::let_("sold", snapshot("sourceBefore") - balance_of("sourceAta"))
                .label("measureSold"),
        )
        .step(step::require(var("sold").eq(var("inAmount"))).label("soldExactBoundAmount"))
        .step(
            step::let_(
                "scale",
                (cast(
                    Type::I64,
                    account_data("destinationMint", SPL_MINT_DECIMALS_OFFSET, ReadType::U8),
                ) + account_data("priceUpdate", PYTH_EXPONENT, ReadType::I32))
                    - cast(
                        Type::I64,
                        account_data("sourceMint", SPL_MINT_DECIMALS_OFFSET, ReadType::U8),
                    ),
            )
            .label("computeDecimalScale"),
        )
        .step(
            step::let_(
                "scaled",
                cast(Type::U128, var("sold")) * cast(Type::U128, var("oraclePrice")),
            )
            .label("computeRawValue"),
        )
        .step(
            step::if_else(
                var("scale").gte(i64(0)),
                [step::assign(
                    "scaled",
                    var("scaled") * power_of_ten(cast(Type::U64, var("scale"))),
                )],
                [step::assign(
                    "scaled",
                    var("scaled") / power_of_ten(cast(Type::U64, neg(var("scale")))),
                )],
            )
            .label("scaleByDecimals"),
        )
        .step(
            step::let_(
                "minFairOut",
                cast(
                    Type::U64,
                    multiply_divide(
                        var("scaled"),
                        cast(Type::U128, read_bound_param(8u16, ReadType::U64)),
                        u128(10_000),
                    ),
                ),
            )
            .label("computeOracleFloor"),
        )
        .step(
            step::require(
                (balance_of("daoDestAta") - snapshot("destBefore")).gte(var("minFairOut")),
            )
            .label("fillBeatOracleFloor"),
        )
}

/// Mirrors `clients/js/examples/pyth-stop-loss-intent.ts` one-to-one.
fn build_pyth_stop_loss_intent() -> Template {
    let balance_of = |name: &str| account_data(name, TOKEN_ACCOUNT_AMOUNT_OFFSET, ReadType::U64);
    let pyth_disc = anchor_account_discriminator("PriceUpdateV2");
    let token_ata = || {
        account::writable()
            .owners([TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID])
            .min_data_length(TOKEN_ACCOUNT_LENGTH)
    };

    Template::new()
        .emit_event()
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "priceUpdate",
            account::readonly()
                .owner(PYTH_RECEIVER)
                .min_data_length(PYTH_LENGTH)
                .discriminator(pyth_disc),
        )
        .account("vault", account::vault_signer().writable())
        .account("vaultSourceAta", token_ata())
        .account("vaultDestAta", token_ata())
        .account("solver", account::signer().writable())
        .account("solverSourceAta", token_ata())
        .account("solverDestAta", token_ata())
        .step(step::require(account_key("solver").eq(grant_caller())).label("solverIsGrantCaller"))
        .step(
            step::require(
                account_data("priceUpdate", PYTH_VERIFICATION_LEVEL, ReadType::U8)
                    .eq(u64(PYTH_VERIFICATION_LEVEL_FULL)),
            )
            .label("priceIsFullyVerified"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_FEED_ID, ReadType::Pubkey)
                    .eq(read_bound_param(0u16, ReadType::Pubkey)),
            )
            .label("priceIsBoundFeed"),
        )
        .step(
            step::require(
                (clock_unix_timestamp()
                    - account_data("priceUpdate", PYTH_PUBLISH_TIME, ReadType::I64))
                .lte(read_bound_param(40u16, ReadType::I64)),
            )
            .label("oracleIsFresh"),
        )
        .step(
            step::let_(
                "oraclePrice",
                account_data("priceUpdate", PYTH_PRICE, ReadType::I64),
            )
            .label("readOraclePrice"),
        )
        .step(step::require(var("oraclePrice").gt(i64(0))).label("oraclePriceIsPositive"))
        .step(
            step::require(var("oraclePrice").lte(read_bound_param(32u16, ReadType::I64)))
                .label("stopLossTriggered"),
        )
        .step(step::let_("vaultKey", account_key("vault")))
        .step(
            step::require(
                account_data("vaultSourceAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(var("vaultKey")),
            )
            .label("sourceAtaOwnedByVault"),
        )
        .step(
            step::require(
                account_data("vaultDestAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(var("vaultKey")),
            )
            .label("destAtaOwnedByVault"),
        )
        .step(step::let_("minOut", read_bound_param(48u16, ReadType::U64)).label("readMinOutput"))
        .step(
            step::let_("sellAmount", read_bound_param(80u16, ReadType::U64))
                .label("readSellAmount"),
        )
        .step(
            step::snapshot("vaultSourceBefore", balance_of("vaultSourceAta"))
                .label("snapshotSourceBefore"),
        )
        .step(
            step::snapshot("vaultDestBefore", balance_of("vaultDestAta"))
                .label("snapshotDestBefore"),
        )
        .step(
            token_transfer(
                "tokenProgram",
                "solverSourceAta",
                "vaultDestAta",
                "solver",
                var("minOut"),
            )
            .label("solverDeliversOutput"),
        )
        .step(
            vault_token_transfer(
                "tokenProgram",
                "vaultSourceAta",
                "solverDestAta",
                "vault",
                var("sellAmount"),
            )
            .label("vaultReleasesSoldTokens"),
        )
        .step(
            step::require(
                (balance_of("vaultDestAta") - snapshot("vaultDestBefore")).gte(var("minOut")),
            )
            .label("vaultReceivedMinOutput"),
        )
        .step(
            step::require(
                (snapshot("vaultSourceBefore") - balance_of("vaultSourceAta"))
                    .eq(var("sellAmount")),
            )
            .label("vaultSoldExactAmount"),
        )
        .step(
            step::let_(
                "bounty",
                dutch_bounty(
                    read_bound_param(56u16, ReadType::U64),
                    read_bound_param(64u16, ReadType::U64),
                    read_bound_param(72u16, ReadType::U64),
                ),
            )
            .label("computeDutchBounty"),
        )
        .step(
            vault_system_transfer("systemProgram", "vault", "solver", var("bounty"))
                .label("paySolverBounty"),
        )
}

#[test]
fn flagship_phase2_templates_match_typescript_fixtures_byte_for_byte() {
    let cases: [(&str, Template, &str, usize, u32); 3] = [
        (
            "ai-agent-payment-vault",
            build_ai_agent_payment_vault(),
            include_str!("../../../fixtures/ai-agent-payment-vault.hex"),
            336,
            CAP_VAULT_ELIGIBLE | CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_CLOCK,
        ),
        (
            "deferred-squads-swap",
            build_deferred_squads_swap(),
            include_str!("../../../fixtures/deferred-squads-swap.hex"),
            840,
            CAP_VAULT_ELIGIBLE
                | CAP_USES_VAULT_SIGNING
                | CAP_HAS_GROUPS
                | CAP_NO_UNSCANNED_GROUPS
                | CAP_USES_CLOCK,
        ),
        (
            "pyth-stop-loss-intent",
            build_pyth_stop_loss_intent(),
            include_str!("../../../fixtures/pyth-stop-loss-intent.hex"),
            702,
            CAP_VAULT_ELIGIBLE
                | CAP_USES_VAULT_SIGNING
                | CAP_USES_DUTCH_BOUNTY
                | CAP_USES_CLOCK,
        ),
    ];

    for (name, template, fixture_hex, expected_len, required_caps) in cases {
        let expected = decode_hex(fixture_hex);
        assert_eq!(expected.len(), expected_len, "{name} fixture length");

        let compiled = template
            .compile_immutable()
            .unwrap_or_else(|err| panic!("{name} failed to compile immutable: {err}"));

        assert_eq!(
            compiled.bytes.len(),
            expected_len,
            "{name} compiled length mismatch: {}",
            first_difference(&expected, &compiled.bytes)
        );
        assert_eq!(
            compiled.bytes,
            expected,
            "{name} bytecode differs from TypeScript fixture: {}",
            first_difference(&expected, &compiled.bytes)
        );

        let caps = compiled.manifest.cap_flags();
        assert!(
            is_vault_eligible(caps),
            "{name} must be CAP_VAULT_ELIGIBLE (caps=0x{caps:08x})"
        );
        assert_eq!(missing_vault_eligibility_caps(caps), 0);
        assert_eq!(check_strict_vault_gate(caps), Ok(()));
        assert_eq!(
            caps & required_caps,
            required_caps,
            "{name} missing expected cap flags (caps=0x{caps:08x}, expected=0x{required_caps:08x})"
        );

        let insp = inspect_template_with_options(&compiled.bytes, &ID, true).unwrap();
        assert_eq!(insp.manifest, compiled.manifest);
        let asm = disassemble_template(&compiled.bytes, Some(&compiled.manifest)).unwrap();
        assert!(asm.contains("INVOKE_VAULT_SIGNED"), "{name}:\n{asm}");
        assert!(asm.contains("READ_BOUND_PARAM"), "{name}:\n{asm}");
        assert!(asm.contains("flags=VS"), "{name}:\n{asm}");
        assert!(
            asm.contains(&format!("caps=0x{caps:08x}")),
            "{name}:\n{asm}"
        );

        // Mutable compile MUST fail Strict Vault Gate with CAP_IMMUTABLE!
        let mutable_err = template.compile().unwrap_err();
        assert!(
            mutable_err.message().contains("VaultPolicyNotEligible"),
            "{name} mutable compile error: {mutable_err}"
        );
        assert!(
            mutable_err.message().contains("CAP_IMMUTABLE"),
            "{name} mutable compile error should name CAP_IMMUTABLE: {mutable_err}"
        );
    }

    // Also confirm specific flagship opcodes appear in disassembly.
    let ai_asm = build_ai_agent_payment_vault()
        .compile_immutable()
        .unwrap()
        .disassemble();
    assert!(ai_asm.contains("READ_GRANT_STATE"));
    assert!(ai_asm.contains("WRITE_GRANT_STATE"));

    let stop_loss_asm = build_pyth_stop_loss_intent()
        .compile_immutable()
        .unwrap()
        .disassemble();
    assert!(stop_loss_asm.contains("DUTCH_BOUNTY"));
    assert!(stop_loss_asm.contains("GRANT_CALLER"));
}

// --------------------------------------------------------------------------- 2. Opcodes & Modules

#[test]
fn all_phase2_opcodes_grant_meta_dynamic_bound_params_and_module_inlining() {
    let policy_module = TemplateModule::new()
        .input("dynOff", Type::U16)
        .input("dynLen", Type::U16)
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .step(step::require(grant_owner().ne(grant_delegate())))
        .step(step::require(grant_caller().ne(pubkey([0u8; 32]))))
        .step(step::require(grant_ready_slot().gte(u64(0))))
        .step(step::require(grant_expiry_ts().gte(i64(0))))
        .step(step::require(grant_runs_used().lte(grant_max_runs())))
        .step(step::let_(
            "dynScalar",
            read_bound_param(input("dynOff"), ReadType::U64),
        ))
        .step(step::let_(
            "staticSlice",
            read_bound_param_bytes(0u16, 16u16),
        ))
        .step(step::let_(
            "dynSlice",
            read_bound_param_bytes(input("dynOff"), input("dynLen")),
        ))
        .step(step::require(
            bytes_length(var("staticSlice"))
                .eq(u64(16))
                .and(bytes_length(var("dynSlice")).gte(u64(1))),
        ))
        .step(step::let_(
            "prevState",
            read_grant_state(0u16, ReadType::U64),
        ))
        .step(step::let_(
            "bounty",
            dutch_bounty_with_ready_slot(u64(100), u64(500), u64(50), grant_ready_slot()),
        ))
        .step(step::write_grant_state(
            0u16,
            ReadType::U64,
            var("prevState") + var("dynScalar"),
        ))
        .step(vault_system_transfer(
            "systemProgram",
            "vault",
            "dest",
            var("bounty"),
        ))
        .export("bounty");

    let compiled = Template::new()
        .input("off", Type::U16)
        .input("len", Type::U16)
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vaultPda", account::vault_signer().writable())
        .account("recipient", account::writable())
        .inline_module(
            policy_module,
            InlineModuleOptions::new()
                .prefix("cap")
                .bind_account("systemProgram", "sys")
                .bind_account("vault", "vaultPda")
                .bind_account("dest", "recipient")
                .bind_input("dynOff", "off")
                .bind_input("dynLen", "len"),
        )
        .step(step::require(var("cap_bounty").gte(u64(100))))
        .compile_immutable()
        .unwrap();

    let caps = compiled.manifest.cap_flags();
    assert!(is_vault_eligible(caps));
    assert_ne!(caps & CAP_USES_VAULT_SIGNING, 0);
    assert_ne!(caps & CAP_USES_GRANT_STATE, 0);
    assert_ne!(caps & CAP_USES_DUTCH_BOUNTY, 0);
    assert_eq!(compiled.manifest.max_expanded_cpis, 1);

    let asm = compiled.disassemble();
    for needle in [
        "GRANT_OWNER",
        "GRANT_DELEGATE",
        "GRANT_CALLER",
        "GRANT_READY_SLOT",
        "GRANT_EXPIRY_TS",
        "GRANT_RUNS_USED",
        "GRANT_MAX_RUNS",
        "READ_BOUND_PARAM",
        "READ_GRANT_STATE",
        "WRITE_GRANT_STATE",
        "DUTCH_BOUNTY",
        "INVOKE_VAULT_SIGNED",
    ] {
        assert!(asm.contains(needle), "disassembly missing {needle}:\n{asm}");
    }
}

// --------------------------------------------------------------------------- 3. Strict Vault Gate

#[test]
fn strict_vault_gate_rejects_clock_branch_laundering_dutch_branch_and_unguarded_groups() {
    // 1. Direct clock-taint in OP_IF -> CAP_NO_CLOCK_BRANCH missing
    let err_if = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .step(step::let_("now", clock_unix_timestamp()))
        .step(step::if_(
            var("now").gt(i64(1000)),
            [vault_system_transfer("sys", "vault", "dest", u64(1))],
        ))
        .compile_immutable()
        .unwrap_err();
    assert!(err_if.message().contains("VaultPolicyNotEligible"), "{err_if}");
    assert!(err_if.message().contains("CAP_NO_CLOCK_BRANCH"), "{err_if}");

    // 2. Clock-taint laundered across loop carry fixpoint into break_if -> CAP_NO_CLOCK_BRANCH missing
    let err_loop = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .step(step::let_("x", u64(0)))
        .step(
            step::repeat(u64(2), 2)
                .carry("x")
                .step(step::break_if(var("x").gt(u64(0))))
                .step(step::assign("x", clock_slot())),
        )
        .step(vault_system_transfer("sys", "vault", "dest", u64(1)))
        .compile_immutable()
        .unwrap_err();
    assert!(err_loop.message().contains("CAP_NO_CLOCK_BRANCH"), "{err_loop}");

    // 3. Branching on dutch_bounty() (which is clock-tainted!) -> CAP_NO_CLOCK_BRANCH missing
    let err_dutch = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .step(step::let_("b", dutch_bounty(u64(10), u64(100), u64(50))))
        .step(step::if_(
            var("b").gt(u64(50)),
            [vault_system_transfer("sys", "vault", "dest", var("b"))],
        ))
        .compile_immutable()
        .unwrap_err();
    assert!(err_dutch.message().contains("CAP_NO_CLOCK_BRANCH"), "{err_dutch}");

    // 4. Unguarded account group in vault-signed invoke -> CAP_NO_UNSCANNED_GROUPS missing
    let err_group = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .account_group("extra")
        .step(
            step::invoke_vault_signed("sys")
                .writable_vault_signer("vault")
                .writable("dest")
                .account_group("extra")
                .data(data::literal([2, 0, 0, 0]))
                .data(data::u64(u64(1))),
        )
        .compile_immutable()
        .unwrap_err();
    assert!(
        err_group.message().contains("CAP_NO_UNSCANNED_GROUPS"),
        "{err_group}"
    );

    // 5. Capability helper functions
    assert!(!is_vault_eligible(CAP_VAULT_ELIGIBLE));
    assert!(!is_vault_eligible(CAP_VAULT_ELIGIBLE_REQUIREMENTS));
    assert!(is_vault_eligible(
        CAP_VAULT_ELIGIBLE | CAP_VAULT_ELIGIBLE_REQUIREMENTS
    ));
    let partial = CAP_VAULT_ELIGIBLE_REQUIREMENTS & !(CAP_IMMUTABLE | CAP_NO_CLOCK_BRANCH);
    let missing = missing_vault_eligibility_caps(partial);
    assert_eq!(missing, (CAP_IMMUTABLE | CAP_NO_CLOCK_BRANCH) as u16);
    assert_eq!(
        decode_missing_vault_capabilities(missing),
        vec!["CAP_NO_CLOCK_BRANCH", "CAP_IMMUTABLE"]
    );
    assert_eq!(
        check_strict_vault_gate(partial | CAP_USES_VAULT_SIGNING),
        Err(missing)
    );
    assert_eq!(check_strict_vault_gate(partial), Ok(()));
    assert_eq!(
        decode_missing_vault_capabilities(
            (CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY) as u16
        ),
        vec![
            "CAP_ALL_PROGRAMS_PINNED",
            "CAP_ALL_READS_PINNED",
            "CAP_NO_SELF_REENTRY",
        ]
    );
}

#[test]
fn static_compiler_rejects_invalid_vault_signer_and_bounds() {
    // vault_signer + signer
    let err = Template::new()
        .account("v", account::vault_signer().signer())
        .step(step::require(expr::bool(true)))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("signer and vaultSigner"), "{err}");

    // vault_signer + executable
    let err = Template::new()
        .account("v", account::vault_signer().executable())
        .step(step::require(expr::bool(true)))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("executable and vaultSigner"), "{err}");

    // vault_signer on batch row
    let err = Template::new()
        .batch(Batch::new(2).account("v", account::vault_signer()))
        .step(step::for_each().step(step::require(expr::bool(true))))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("fixed accounts"), "{err}");

    // step::invoke with vault_signer account
    let err = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("vault", account::vault_signer().writable())
        .account("dest", account::writable())
        .step(
            step::invoke("sys")
                .writable_vault_signer("vault")
                .writable("dest"),
        )
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("invokeVaultSigned"), "{err}");

    // step::invoke_vault_signed without any vault_signer account
    let err = Template::new()
        .account("sys", account::program(SYSTEM_PROGRAM_ID))
        .account("payer", account::signer().writable())
        .account("dest", account::writable())
        .step(
            step::invoke_vault_signed("sys")
                .writable_signer("payer")
                .writable("dest"),
        )
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("at least one account"), "{err}");

    // OOB grant state read/write (> 128B) and bound param (> 1024B)
    let err = Template::new()
        .step(step::require(
            read_grant_state(121, ReadType::U64).eq(u64(0)),
        ))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("128"), "{err}");

    let err = Template::new()
        .step(step::write_grant_state(121, ReadType::U64, u64(1)))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("128"), "{err}");

    let err = Template::new()
        .step(step::require(
            read_bound_param(1020u16, ReadType::U64).eq(u64(0)),
        ))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("1024"), "{err}");

    let err = Template::new()
        .steps(grant_daily_limit(u64(1), u64(10)).state_offset(113))
        .compile_immutable()
        .unwrap_err();
    assert!(err.message().contains("128"), "{err}");
}

// --------------------------------------------------------------------------- 4. PDAs, State, Math & IX 9..=13

#[test]
fn pdas_bound_params_dutch_bounty_and_decode_grant_account() {
    let owner = Pubkey::new_unique();
    let template = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let alt_program = Pubkey::new_unique();

    let (vault_a, bump_a) = find_policy_vault_pda(&owner, &template, 7);
    let (vault_b, bump_b) = find_policy_vault_address(&owner, &template, 7, &ID);
    assert_eq!((vault_a, bump_a), (vault_b, bump_b));
    assert_ne!(
        vault_a,
        find_policy_vault_address(&owner, &template, 7, &alt_program).0
    );

    let (grant_a, gbump_a) = find_grant_pda(&vault_a, 3);
    let (grant_b, gbump_b) = find_grant_address(&vault_a, 3, &ID);
    assert_eq!((grant_a, gbump_a), (grant_b, gbump_b));
    assert_ne!(grant_a, find_grant_address(&vault_a, 3, &alt_program).0);

    // Bound params encoding + hashing parity between slice & builder APIs.
    let recipient = Pubkey::new_unique();
    let from_slice = encode_bound_params(&[
        BoundParamField::U64(1_000_000),
        BoundParamField::U64(5_000_000),
        BoundParamField::I64(86_400),
        BoundParamField::Pubkey(recipient),
    ])
    .unwrap();
    let builder = BoundParamsBuilder::new()
        .u64(1_000_000)
        .u64(5_000_000)
        .i64(86_400)
        .pubkey(recipient);
    let hash_from_builder = builder.hash();
    let from_builder = builder.finish();
    assert_eq!(from_slice.len(), 56);
    assert_eq!(from_slice, from_builder);
    assert_eq!(hash_bound_params(&from_slice), hash_from_builder);
    assert_eq!(hash_bound_params(&[]), EMPTY_BOUND_PARAMS_HASH);
    assert!(try_hash_bound_params(&[0u8; MAX_BOUND_PARAMS_BYTES + 1]).is_err());

    // Dutch bounty native math edge cases.
    assert_eq!(compute_dutch_bounty(200, 100, 10, 50, 20), None);
    assert_eq!(compute_dutch_bounty(100, 500, 10, 0, 5), Some(500));
    assert_eq!(compute_dutch_bounty(100, 500, 10, 50, 10), Some(100));
    assert_eq!(compute_dutch_bounty(100, 500, 10, 50, 35), Some(300));
    assert_eq!(compute_dutch_bounty(100, 500, 10, 50, 60), Some(500));
    assert_eq!(
        compute_dutch_bounty(0, u64::MAX, 0, 2, 1),
        Some(u64::MAX / 2)
    );

    // Build a valid 216-byte GrantAccount (200B header + 16B state) and decode it.
    let template_hash = [0x33u8; 32];
    let mut header = GrantAccountHeader::new(
        gbump_a,
        bump_a,
        GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        16,
        7,
        3,
        owner.to_bytes(),
        template.to_bytes(),
        template_hash,
        delegate.to_bytes(),
        hash_from_builder,
        5,
        1_800_000_000,
        42,
    )
    .unwrap();
    header.set_runs_used(1);
    let mut raw = Vec::with_capacity(GRANT_ACCOUNT_HEADER_LEN + 16);
    raw.extend_from_slice(header.as_bytes());
    raw.extend_from_slice(&[0xAB; 16]);
    assert_eq!(raw.len(), 216);

    let decoded = decode_grant_account(&raw).unwrap();
    assert_eq!(decoded.header().owner(), &owner.to_bytes());
    assert_eq!(decoded.header().policy_template(), &template.to_bytes());
    assert_eq!(decoded.header().template_payload_hash(), &template_hash);
    assert_eq!(decoded.header().delegate(), &delegate.to_bytes());
    assert_eq!(decoded.header().bound_params_hash(), &hash_from_builder);
    assert_eq!(decoded.header().salt(), 7);
    assert_eq!(decoded.header().grant_id(), 3);
    assert_eq!(decoded.header().max_runs(), 5);
    assert_eq!(decoded.header().runs_used(), 1);
    assert_eq!(decoded.header().expiry_ts(), 1_800_000_000);
    assert_eq!(decoded.header().ready_slot(), 42);
    assert_eq!(decoded.state(), &[0xAB; 16]);

    // Invariant failures
    assert_eq!(
        decode_grant_account(&raw[..100]).err(),
        Some(GrantAccountError::AccountTooShort(100))
    );
    let mut bad_disc = raw.clone();
    bad_disc[0] = 99;
    assert_eq!(
        decode_grant_account(&bad_disc).err(),
        Some(GrantAccountError::InvalidDiscriminator(99))
    );
    let mut bad_pub = raw.clone();
    bad_pub[4] |= GRANT_FLAG_PUBLIC_DELEGATE;
    assert_eq!(
        decode_grant_account(&bad_pub).err(),
        Some(GrantAccountError::InvalidDelegateConfig)
    );
    let mut bad_state_len = raw.clone();
    bad_state_len[5] = (MAX_GRANT_STATE_LEN as u8) + 1;
    assert_eq!(
        decode_grant_account(&bad_state_len).err(),
        Some(GrantAccountError::InvalidStateLength(
            MAX_GRANT_STATE_LEN + 1
        ))
    );
    let mut bad_flags = raw.clone();
    bad_flags[4] = GRANT_FLAG_REVOKED | 0x80;
    assert_eq!(
        decode_grant_account(&bad_flags).err(),
        Some(GrantAccountError::InvalidFlags(GRANT_FLAG_REVOKED | 0x80))
    );
    let mut bad_reserved = raw.clone();
    bad_reserved[10] = 1;
    assert_eq!(
        decode_grant_account(&bad_reserved).err(),
        Some(GrantAccountError::InvalidReservedBytes)
    );
    let mut extra_byte = raw.clone();
    extra_byte.push(0);
    assert_eq!(
        decode_grant_account(&extra_byte).err(),
        Some(GrantAccountError::StateLengthMismatch {
            declared: 16,
            actual: 17,
        })
    );
}

#[test]
fn instructions_9_through_13_and_fluent_run_as_grant_round_trip() {
    let owner = Pubkey::new_unique();
    let payer = Pubkey::new_unique();
    let delegate = Pubkey::new_unique();
    let template = Pubkey::new_unique();
    let recipient = Pubkey::new_unique();
    let alt_program = Pubkey::new_unique();

    let (vault_pda, vault_bump) = find_policy_vault_pda(&owner, &template, 2);
    let (grant_pda, _) = find_grant_pda(&vault_pda, 5);
    let bound_params = BoundParamsBuilder::new()
        .u64(1_000)
        .u64(5_000)
        .i64(86_400)
        .pubkey(recipient)
        .finish();
    let bp_hash = hash_bound_params(&bound_params);

    // IX 9: CreateGrant (separate payer, owner readonly for Squads Vault PDA compatibility)
    let (fee_config, _) = find_fee_config_pda();
    let treasury = Pubkey::new_unique();
    let create_params = CreateGrantParams::private(owner, template, delegate)
        .payer(payer)
        .salt(2)
        .grant_id(5)
        .auto_close_on_exhaust()
        .initial_state([0u8; 16])
        .max_runs(10)
        .expiry_ts(1_900_000_000)
        .ready_slot(123)
        .bound_params(&bound_params);
    let create_ix = create_grant(&create_params).unwrap();
    assert_eq!(create_ix.accounts.len(), 6);
    assert_eq!(create_ix.accounts[0], AccountMeta::new_readonly(owner, true));
    assert_eq!(create_ix.accounts[1], AccountMeta::new(payer, true));
    assert_eq!(create_ix.accounts[2], AccountMeta::new_readonly(template, false));
    assert_eq!(create_ix.accounts[3], AccountMeta::new(grant_pda, false));
    assert_eq!(create_ix.accounts[4], AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false));
    assert_eq!(create_ix.accounts[5], AccountMeta::new_readonly(fee_config, false));
    assert_eq!(
        BallistaInstruction::parse(&create_ix.data).unwrap(),
        BallistaInstruction::CreateGrant {
            salt: 2,
            grant_id: 5,
            flags: GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
            state_len: 16,
            max_runs: 10,
            expiry_ts: 1_900_000_000,
            ready_slot: 123,
            delegate: &delegate.to_bytes(),
            bound_params_hash: &bp_hash,
            initial_state: &[0u8; 16],
        }
    );
    let create_with_fee_ix =
        create_grant(&create_params.clone().fee_treasury(treasury)).unwrap();
    assert_eq!(create_with_fee_ix.accounts.len(), 7);
    assert_eq!(
        create_with_fee_ix.accounts[5],
        AccountMeta::new_readonly(fee_config, false)
    );
    assert_eq!(
        create_with_fee_ix.accounts[6],
        AccountMeta::new(treasury, false)
    );
    let alt_create_ix = create_grant_for_program(&create_params, &alt_program).unwrap();
    assert_eq!(alt_create_ix.program_id, alt_program);
    assert_eq!(
        alt_create_ix.accounts[5],
        AccountMeta::new_readonly(find_fee_config_address(&alt_program).0, false)
    );

    // Invalid CreateGrant combinations must fail before building.
    assert!(create_grant(&CreateGrantParams::public(owner, template).auto_close_on_exhaust()).is_err());
    let mut bad_pub = CreateGrantParams::public(owner, template);
    bad_pub.delegate = delegate;
    assert!(create_grant(&bad_pub).is_err());

    // IX 10: RevokeGrant
    let revoke_ix = revoke_grant(owner, grant_pda);
    assert_eq!(
        BallistaInstruction::parse(&revoke_ix.data).unwrap(),
        BallistaInstruction::RevokeGrant
    );
    assert_eq!(revoke_ix.accounts, vec![
        AccountMeta::new_readonly(owner, true),
        AccountMeta::new(grant_pda, false),
    ]);
    assert_eq!(revoke_grant_for_program(owner, grant_pda, &alt_program).program_id, alt_program);

    // IX 11: CloseGrant
    let sweeper = Pubkey::new_unique();
    let close_ix = close_grant(sweeper, grant_pda, owner);
    assert_eq!(
        BallistaInstruction::parse(&close_ix.data).unwrap(),
        BallistaInstruction::CloseGrant
    );
    assert_eq!(close_ix.accounts, vec![
        AccountMeta::new_readonly(sweeper, true),
        AccountMeta::new(grant_pda, false),
        AccountMeta::new(owner, false),
    ]);
    assert_eq!(
        close_grant_for_program(sweeper, grant_pda, owner, &alt_program).program_id,
        alt_program
    );

    // IX 12: RunAsGrant via fluent CompiledTemplate::run_as_grant + PostConditionBuilder trailer
    //        + rent_recipient for AUTO_CLOSE_ON_EXHAUST (vault slot auto-bound!).
    let compiled = build_ai_agent_payment_vault().compile_immutable().unwrap();
    let trailer = PostConditionBuilder::new()
        .sol_max_debit("vault", 1_000)
        .sol_min_delta("recipient", 1_000);
    let fluent_ix = compiled
        .run_as_grant(template, grant_pda, vault_pda, delegate)
        .rent_recipient(owner)
        .bound_params(&bound_params)
        .input("amount", 1_000u64)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("recipient", recipient)
        .trailer(trailer)
        .instruction()
        .unwrap();

    // 5 prefix accounts + 3 runtime accounts (systemProgram, vault, recipient)
    assert_eq!(fluent_ix.accounts.len(), 8);
    assert_eq!(fluent_ix.accounts[0], AccountMeta::new_readonly(template, false));
    assert_eq!(fluent_ix.accounts[1], AccountMeta::new(grant_pda, false));
    assert_eq!(fluent_ix.accounts[2], AccountMeta::new(vault_pda, false)); // auto-inferred writable!
    assert_eq!(fluent_ix.accounts[3], AccountMeta::new_readonly(delegate, true));
    assert_eq!(fluent_ix.accounts[4], AccountMeta::new(owner, false));
    assert_eq!(fluent_ix.accounts[5], AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false));
    assert_eq!(fluent_ix.accounts[6], AccountMeta::new(vault_pda, false));
    assert_eq!(fluent_ix.accounts[7], AccountMeta::new(recipient, false));

    let parsed = BallistaInstruction::parse(&fluent_ix.data).unwrap();
    let BallistaInstruction::RunAsGrant {
        run_flags,
        bound_params: parsed_bp,
        run_data,
    } = parsed
    else {
        panic!("expected RunAsGrant, got {parsed:?}");
    };
    assert_eq!(run_flags, RunFlags::HAS_TRAILER);
    assert_eq!(parsed_bp, bound_params.as_slice());
    assert_eq!(&run_data[..8], &1_000u64.to_le_bytes());
    let parsed_trailer = PostConditionTrailer::parse_for_accounts(&run_data[8..], 3).unwrap();
    let pcs: Vec<PostCondition<'_>> = parsed_trailer.iter().collect();
    assert_eq!(
        pcs,
        vec![
            PostCondition::SolMaxDebit {
                account_index: 1,
                max_debit: 1_000,
            },
            PostCondition::SolMinDelta {
                account_index: 2,
                min_delta: 1_000,
            },
        ]
    );

    // Mismatched explicit vault binding in fluent RunAsGrant is rejected.
    assert!(compiled
        .run_as_grant(template, grant_pda, vault_pda, delegate)
        .input("amount", 1_000u64)
        .account("systemProgram", SYSTEM_PROGRAM_ID)
        .account("vault", Pubkey::new_unique())
        .account("recipient", recipient)
        .instruction()
        .is_err());

    // Raw RunAsGrant builder with public_delegate (caller not a signer)
    let raw_rag = run_as_grant_for_program(
        &RunAsGrantParams::new(template, grant_pda, vault_pda, delegate)
            .public_delegate(true)
            .bound_params(&bound_params)
            .input_bytes(1_000u64.to_le_bytes())
            .runtime_accounts(fluent_ix.accounts[5..].to_vec()),
        &alt_program,
    )
    .unwrap();
    assert_eq!(raw_rag.program_id, alt_program);
    assert_eq!(raw_rag.accounts.len(), 7); // 4 prefix + 3 runtime
    assert!(!raw_rag.accounts[3].is_signer);
    assert!(raw_rag.accounts[2].is_writable);
    assert!(run_as_grant(
        &RunAsGrantParams::new(template, grant_pda, vault_pda, delegate)
            .bound_params(vec![0u8; MAX_BOUND_PARAMS_BYTES + 1])
    )
    .is_err());

    // IX 13: VaultOwnerInvoke — passthrough mode (flags = 0) AND explicit masks mode (flags = 1)
    let mut transfer_data = vec![2, 0, 0, 0];
    transfer_data.extend_from_slice(&500_000u64.to_le_bytes());
    let cpi_accounts = vec![
        AccountMeta::new(vault_pda, false),
        AccountMeta::new(owner, false),
    ];

    let passthrough_params = VaultOwnerInvokeParams::new(
        owner,
        template,
        2,
        SYSTEM_PROGRAM_ID,
        cpi_accounts.clone(),
        &transfer_data,
    );
    let passthrough_ix = vault_owner_invoke(&passthrough_params).unwrap();
    assert_eq!(passthrough_ix.accounts.len(), 5);
    assert_eq!(passthrough_ix.accounts[0], AccountMeta::new_readonly(owner, true));
    assert_eq!(passthrough_ix.accounts[1], AccountMeta::new(vault_pda, false)); // inferred writable!
    assert_eq!(
        passthrough_ix.accounts[2],
        AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false)
    );
    assert_eq!(
        BallistaInstruction::parse(&passthrough_ix.data).unwrap(),
        BallistaInstruction::VaultOwnerInvoke {
            policy_template: &template.to_bytes(),
            salt: 2,
            vault_bump,
            flags: 0,
            explicit_masks: None,
            cpi_data: &transfer_data,
        }
    );

    let explicit_ix = vault_owner_invoke_for_program(
        &VaultOwnerInvokeParams::new(
            owner,
            template,
            2,
            SYSTEM_PROGRAM_ID,
            cpi_accounts,
            &transfer_data,
        )
        .vault(vault_pda, vault_bump)
        .explicit_masks(0b11, 0b01),
        &alt_program,
    )
    .unwrap();
    assert_eq!(explicit_ix.program_id, alt_program);
    assert_eq!(
        BallistaInstruction::parse(&explicit_ix.data).unwrap(),
        BallistaInstruction::VaultOwnerInvoke {
            policy_template: &template.to_bytes(),
            salt: 2,
            vault_bump,
            flags: VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS,
            explicit_masks: Some((0b11, 0b01)),
            cpi_data: &transfer_data,
        }
    );

    // Oversized cpi_data rejected
    assert!(vault_owner_invoke(&VaultOwnerInvokeParams::new(
        owner,
        template,
        2,
        SYSTEM_PROGRAM_ID,
        vec![],
        vec![0u8; MAX_CPI_DATA_LEN + 1],
    ))
    .is_err());
}

// --------------------------------------------------------------------------- 5. Events & Errors

#[test]
fn grant_events_and_full_error_tables_match_fixtures_and_explain_human_readably() {
    // 1. Exact parity against shared fixtures/runtime-error-names.txt & verifier-error-names.txt
    let runtime_names: Vec<&str> = include_str!("../../../fixtures/runtime-error-names.txt")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(runtime_names.len(), 58);
    for (idx, &name) in runtime_names.iter().enumerate() {
        let code = 6000 + idx as u32;
        let decoded = decode_ballista_error(code).unwrap_or_else(|| panic!("missing {code}"));
        assert_eq!(decoded.name, name, "code {code}");
        assert_eq!(decoded.source, ErrorSource::Runtime);
    }
    assert!(decode_ballista_error(6000 + runtime_names.len() as u32).is_none());

    let verifier_names: Vec<&str> = include_str!("../../../fixtures/verifier-error-names.txt")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(verifier_names.len(), 39);
    for (idx, &name) in verifier_names.iter().enumerate() {
        let code = 6100 + idx as u32;
        let decoded = decode_ballista_error(code).unwrap_or_else(|| panic!("missing {code}"));
        assert_eq!(decoded.name, name, "code {code}");
        assert_eq!(decoded.source, ErrorSource::Verifier);
    }
    assert!(decode_ballista_error(6100 + verifier_names.len() as u32).is_none());

    // 2. explain_run_error for Phase 2 errors
    let compiled = build_ai_agent_payment_vault().compile_immutable().unwrap();
    let vpe_mask = (CAP_NO_CLOCK_BRANCH | CAP_IMMUTABLE) as u16;
    let vpe = explain_run_error(
        (u32::from(vpe_mask) << 16) | 6138,
        &compiled,
        ExplainRunErrorOptions::<&str>::default(),
    )
    .unwrap();
    assert_eq!(vpe.error.name, "VaultPolicyNotEligible");
    assert_eq!(
        vpe.missing_capabilities,
        Some(vec![
            "CAP_NO_CLOCK_BRANCH".to_string(),
            "CAP_IMMUTABLE".to_string()
        ])
    );
    assert_eq!(
        vpe.message,
        format!(
            "VaultPolicyNotEligible: missing CAP_NO_CLOCK_BRANCH, CAP_IMMUTABLE (mask 0x{vpe_mask:04x})"
        )
    );

    // GrantRequired (6045): context 0 vs non-zero PC
    let gr0 = explain_run_error(6045, &compiled, ExplainRunErrorOptions::<&str>::default()).unwrap();
    assert!(gr0.step.is_none());
    assert_eq!(
        gr0.message,
        "GrantRequired: vault or grant template requires RunAsGrant"
    );
    let some_pc = compiled.source_map.last().unwrap().pc;
    let gr_pc = explain_run_error(
        ((some_pc as u32) << 16) | 6045,
        &compiled,
        ExplainRunErrorOptions::<&str>::default(),
    )
    .unwrap();
    assert_eq!(gr_pc.step.as_ref().map(|s| s.pc), Some(some_pc));
    assert!(gr_pc.message.starts_with("GrantRequired at steps["));

    // Non-PC Phase 2 runtime errors
    for (code, expected_name) in [
        (6034u32, "InvalidGrantAccount"),
        (6035, "InvalidGrantOwner"),
        (6036, "InvalidGrantDelegate"),
        (6037, "GrantRevoked"),
        (6038, "GrantExpired"),
        (6039, "GrantNotReady"),
        (6040, "GrantExhausted"),
        (6041, "GrantNotExpired"),
        (6042, "InvalidRentRecipient"),
        (6043, "BoundParamsHashMismatch"),
        (6044, "TemplateNotVaultEligible"),
        (6046, "InvalidVaultAccount"),
        (6047, "SelfReentryForbidden"),
        (6051, "GrantTemplateMismatch"),
        (6052, "InvalidFeeConfig"),
        (6053, "FeeConfigAlreadyInitialized"),
        (6054, "InvalidFeeAuthority"),
        (6055, "FeeConfigFrozen"),
        (6056, "FeeExceedsCap"),
        (6057, "InvalidFeeTreasury"),
    ] {
        let expl =
            explain_run_error(code, &compiled, ExplainRunErrorOptions::<&str>::default()).unwrap();
        assert_eq!(expl.message, expected_name);
        assert!(expl.step.is_none());
    }

    // PC-bearing Phase 2 runtime errors (6048..=6050)
    for (code, expected_name) in [
        (6048u32, "BoundParamsOutOfRange"),
        (6049, "GrantStateOutOfBounds"),
        (6050, "InvalidDutchBounty"),
    ] {
        let expl = explain_run_error(
            ((some_pc as u32) << 16) | code,
            &compiled,
            ExplainRunErrorOptions::<&str>::default(),
        )
        .unwrap();
        assert!(
            expl.message.starts_with(&format!("{expected_name} at steps[")),
            "got: {}",
            expl.message
        );
        assert_eq!(expl.step.as_ref().map(|s| s.pc), Some(some_pc));
    }

    // 3. BEV2 RunOrigin::Grant & 64B OP_EMIT end-to-end log parsing
    let tpl = Pubkey::new_from_array([0x11; 32]);
    let grant = Pubkey::new_from_array([0x22; 32]);
    let mut bev2_grant = b"BEV2".to_vec();
    bev2_grant.extend_from_slice(&[2, RUN_EVENT_ORIGIN_GRANT, 0, 1]);
    bev2_grant.extend_from_slice(&1u64.to_le_bytes());
    bev2_grant.extend_from_slice(grant.as_ref());

    let mut grant_emit_origin = Vec::with_capacity(GRANT_EMIT_ORIGIN_LEN);
    grant_emit_origin.extend_from_slice(tpl.as_ref());
    grant_emit_origin.extend_from_slice(grant.as_ref());
    let emit_payload = b"PAID\x01\x02\x03\x04";

    let logs = [
        format!("Program {ID} invoke [1]"),
        format!(
            "Program data: {} {}",
            encode_b64(&grant_emit_origin),
            encode_b64(emit_payload)
        ),
        format!("Program data: {}", encode_b64(&bev2_grant)),
        format!("Program {ID} success"),
    ];
    let parsed_lines = program_data(&logs).unwrap();
    assert_eq!(parsed_lines.len(), 2);
    assert_eq!(
        parsed_lines[0].ballista_output(&ID),
        Some(BallistaOutput::Emit(EmitEvent {
            origin: RunOrigin::Grant,
            template_address: Some(tpl),
            grant_address: Some(grant),
            data: emit_payload,
        }))
    );
    assert_eq!(
        parsed_lines[1].ballista_output(&ID),
        Some(BallistaOutput::RunEvent(RunEvent {
            version: 2,
            origin: RunOrigin::Grant,
            iterations: 0,
            expanded: 1,
            executed: 1,
            origin_id: grant.to_bytes(),
            template_address: None,
            grant_address: Some(grant),
        }))
    );
    assert_eq!(
        decode_emit_event(&parsed_lines[0].fields).unwrap().grant_address,
        Some(grant)
    );
    assert_eq!(
        decode_run_event(&bev2_grant).unwrap().grant_address,
        Some(grant)
    );
}
