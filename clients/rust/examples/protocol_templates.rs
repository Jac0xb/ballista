//! The live-protocol templates, written with the declarative `BVM2` API in
//! `ballista_sdk::template`: one function per template, each the Rust twin of the TypeScript file
//! in `clients/js/examples/protocols/`.
//!
//! `tests/protocol_templates.rs` compiles every one and checks the bytes against
//! `fixtures/protocol-examples.json`. The runs are in `protocol_templates_run.rs`.
//!
//! ```bash
//! cargo run -p ballista-sdk --example protocol_templates
//! ```
//!
//! Every program address and every account offset here was read from the protocol's own source.
//! A protocol upgrade can move a field, and a moved field is a silently wrong read, so re-derive
//! these from the current IDL before you upload a template.

#![allow(dead_code)]

use ballista_sdk::template::prelude::*;
use ballista_sdk::{anchor_account_discriminator, anchor_discriminator};

fn main() {
    for (name, build) in ALL {
        let compiled = build()
            .compile()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        println!(
            "{name:32} {:4} bytes  {:3} words  {:2} regs",
            compiled.stats.payload_bytes, compiled.stats.code_words, compiled.stats.registers
        );
    }
}

/// A template's name, as `fixtures/protocol-examples.json` spells it, and its definition.
pub type Example = (&'static str, fn() -> Template);

pub const ALL: &[Example] = &[
    ("jupiterDailyCapSwap", jupiter_daily_cap_swap),
    ("jupiterDepositExactOutput", jupiter_deposit_exact_output),
    ("jupiterOracleCheckedSwap", jupiter_oracle_checked_swap),
    ("kaminoLiquidateWithProof", kamino_liquidate_with_proof),
    ("kaminoRepaySwapOutput", kamino_repay_swap_output),
    ("orcaCompoundFees", orca_compound_fees),
    ("orcaHarvestManyPositions", orca_harvest_many_positions),
    ("pumpFunBuyBasket", pump_fun_buy_basket),
    ("pumpFunSellAll", pump_fun_sell_all),
    ("pythFreshPriceGate", pyth_fresh_price_gate),
    ("signedQuoteSettlement", signed_quote_settlement),
    ("tokenSweepIntoSwap", token_sweep_into_swap),
];

// #region helpers
// ======================================================================== shared constants

// ------------------------------------------------------------------------------- programs

/// Jupiter aggregator v6.
const JUPITER_V6: Pubkey = pubkey!("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
/// Kamino Lend, the primary market program.
const KAMINO_LEND: Pubkey = pubkey!("KLend2g3cP87fffoy8q1mQqGKjrxjC8boSyAYavgmjD");
/// Orca Whirlpools.
const ORCA_WHIRLPOOL: Pubkey = pubkey!("whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc");
/// Pyth Solana receiver, the non-`pro-compatible` build.
const PYTH_RECEIVER: Pubkey = pubkey!("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");
/// SPL Memo. Orca's v2 instructions take it.
const MEMO_PROGRAM: Pubkey = pubkey!("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");
/// pump.fun's bonding-curve program. Not PumpSwap, the AMM a coin moves to when it graduates.
const PUMP_FUN: Pubkey = pubkey!("6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P");
/// Pump Fees, which pump.fun invokes on every trade for its fee rates.
const PUMP_FEES: Pubkey = pubkey!("pfeeUxB6jkeY1Hxd7CsFCAjcbHA9rWtchMGdZ6VojVZ");
/// The wrapped SOL mint. Its token accounts count their balance in lamports.
const WRAPPED_SOL_MINT: Pubkey = pubkey!("So11111111111111111111111111111111111111112");
/// Circle's USDC mint.
const USDC_MINT: Pubkey = pubkey!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");

const TOKEN_PROGRAMS: [Pubkey; 2] = [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID];

// -------------------------------------------------------------------------------- layouts

/// SPL Token / Token-2022 account: the mint, then the owner, then the `u64` amount, in 165 bytes.
const TOKEN_ACCOUNT_MINT_OFFSET: u32 = 0;
const TOKEN_ACCOUNT_OWNER_OFFSET: u32 = 32;
const TOKEN_ACCOUNT_AMOUNT_OFFSET: u32 = 64;
const TOKEN_ACCOUNT_LENGTH: u32 = 165;

/// SPL Token `Mint`: `decimals` is the `u8` at offset 44 of the 82-byte layout.
const SPL_MINT_LENGTH: u32 = 82;
const SPL_MINT_DECIMALS: u32 = 44;

/// Pyth `PriceUpdateV2`, at the offsets of a `Full`-verification account.
const PYTH_LENGTH: u32 = 134;
const PYTH_VERIFICATION_LEVEL: u32 = 40;
const PYTH_VERIFICATION_LEVEL_FULL: u64 = 1;
const PYTH_FEED_ID: u32 = 41;
const PYTH_PRICE: u32 = 73;
const PYTH_CONFIDENCE: u32 = 81;
const PYTH_EXPONENT: u32 = 89;
const PYTH_PUBLISH_TIME: u32 = 93;

/// Orca `Position`: liquidity, then the fees owed in each token.
const ORCA_POSITION_LENGTH: u32 = 216;
const ORCA_POSITION_LIQUIDITY: u32 = 72;
const ORCA_POSITION_FEE_OWED_A: u32 = 112;
const ORCA_POSITION_FEE_OWED_B: u32 = 136;

/// pump.fun `BondingCurve`: `complete` follows the discriminator and five `u64`s.
const PUMP_CURVE_MIN_LENGTH: u32 = 49;
const PUMP_CURVE_COMPLETE: u32 = 48;

/// Jupiter `route` tail: `in_amount(8) + quoted_out_amount(8) + slippage_bps(2) + platform_fee_bps(1)`.
const JUPITER_ROUTE_TAIL_LENGTH: u64 = 19;
/// Minimum valid length of `routeArgs`: 4-byte Borsh vec length prefix + 19-byte tail.
const JUPITER_ROUTE_MIN_ARGS_LENGTH: u64 = 4 + JUPITER_ROUTE_TAIL_LENGTH;
/// Max `routeArgs` byte length (512B plan + 19B tail).
const JUPITER_ROUTE_MAX_ARGS_LENGTH: u16 = 531;

// --------------------------------------------------------------------------- instructions

fn jupiter_route() -> [u8; 8] {
    anchor_discriminator("route")
}

fn kamino_deposit() -> [u8; 8] {
    anchor_discriminator("deposit_reserve_liquidity_and_obligation_collateral_v2")
}

fn kamino_repay() -> [u8; 8] {
    anchor_discriminator("repay_obligation_liquidity_v2")
}

fn kamino_liquidate() -> [u8; 8] {
    anchor_discriminator("liquidate_obligation_and_redeem_reserve_collateral_v2")
}

fn orca_collect_fees() -> [u8; 8] {
    anchor_discriminator("collect_fees")
}

fn orca_update_fees_and_rewards() -> [u8; 8] {
    anchor_discriminator("update_fees_and_rewards")
}

fn orca_increase_liquidity_by_token_amounts_v2() -> [u8; 8] {
    anchor_discriminator("increase_liquidity_by_token_amounts_v2")
}

const ORCA_BY_TOKEN_AMOUNTS: [u8; 1] = [0];
const OPTION_NONE: [u8; 1] = [0];

fn pump_fun_buy() -> [u8; 8] {
    anchor_discriminator("buy")
}

fn pump_fun_sell() -> [u8; 8] {
    anchor_discriminator("sell")
}

const PUMP_TRACK_VOLUME: [u8; 1] = [1];
const MAX_PLATFORM_FEE_BPS: u64 = 0;

/// A writable token account owned by either SPL Token or Token-2022.
fn token_account() -> Account {
    account::writable()
        .owners(TOKEN_PROGRAMS)
        .min_data_length(TOKEN_ACCOUNT_LENGTH)
}

/// A token account of Token-2022, read as data. pump.fun mints its coins with it.
fn token_2022_account() -> Account {
    account::writable()
        .owner(TOKEN_2022_PROGRAM_ID)
        .min_data_length(TOKEN_ACCOUNT_LENGTH)
}

/// The `u64` balance of the token account `name`.
fn balance_of(name: &str) -> Expr {
    account_data(name, TOKEN_ACCOUNT_AMOUNT_OFFSET, ReadType::U64)
}

/// Inspects `routeArgs` for well-formedness and enforces `platformFeeBps <= MAX_PLATFORM_FEE_BPS`.
fn check_route_platform_fee() -> [Step; 4] {
    [
        step::let_("routeLen", bytes_length(input("routeArgs"))).label("measureRouteArgs"),
        step::require(var("routeLen").gte(u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)))
            .label("routeArgsWellFormed"),
        step::let_(
            "platformFeeBps",
            read_bytes(input("routeArgs"), var("routeLen") - u64(1), ReadType::U8),
        )
        .label("readPlatformFeeBps"),
        step::require(var("platformFeeBps").lte(u64(MAX_PLATFORM_FEE_BPS)))
            .label("platformFeeWithinCap"),
    ]
}

// #endregion helpers

// ================================================================================== Jupiter

// #region jupiter-daily-cap
/// 1.728 SOL, in lamports: global ceiling enforced in addition to each caller's Merkle-committed cap.
const MAX_SWAP_CAP: u64 = 1_728_000_000;
/// Domain tag separating `(actor, maxSwapAmount)` allowlist leaves from internal Merkle nodes.
const ALLOWLIST_LEAF_DOMAIN: &[u8] = b"BVM2CAP1";
/// Pinned 32-byte Merkle root over allowed `(actor, maxSwapAmount)` leaves.
const ALLOWLIST_ROOT: [u8; 32] = [0x42; 32];

/// Zero-rent Merkle-allowlisted capped Jupiter swap of wrapped SOL.
pub fn jupiter_daily_cap_swap() -> Template {
    let source_balance = balance_of("sourceAta");
    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .input("callerCap", Type::U64)
        .input("allowlistProof", Type::Bytes(256))
        .account("actionProgram", account::program(JUPITER_V6))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("actor", account::signer().writable())
        .account("sourceAta", token_account())
        .account("destinationAta", account::writable())
        .account_group("actionAccounts")
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_MINT_OFFSET, ReadType::Pubkey)
                    .eq(pubkey(WRAPPED_SOL_MINT)),
            )
            .label("spendsWrappedSol"),
        )
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(account_key("actor")),
            )
            .label("sourceBelongsToTheCaller"),
        )
        .step(
            merkle_allowlist_parts(
                [
                    data::literal(ALLOWLIST_LEAF_DOMAIN),
                    data::pubkey(account_key("actor")),
                    data::u64(input("callerCap")),
                ],
                ALLOWLIST_ROOT,
                input("allowlistProof"),
            )
            .label("callerInAllowlist"),
        )
        .steps(check_route_platform_fee())
        .step(
            step::let_(
                "inAmount",
                read_bytes(
                    input("routeArgs"),
                    var("routeLen") - u64(JUPITER_ROUTE_TAIL_LENGTH),
                    ReadType::U64,
                ),
            )
            .label("readInAmount"),
        )
        .step(
            step::require(var("inAmount").lte(input("callerCap").min(u64(MAX_SWAP_CAP))))
                .label("withinSwapCap"),
        )
        .step(
            step::guard_signer_group("actionAccounts", "actor")
                .allow("sourceAta")
                .allow("destinationAta")
                .allow_signer_writable()
                .label("guardActionAccounts"),
        )
        .step(step::snapshot("sourceBefore", &source_balance).label("readSourceBeforeSwap"))
        .step(
            step::invoke("actionProgram")
                .readonly("tokenProgram")
                .signer("actor")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("actionAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(input("routeArgs")))
                .label("swapWithinTheCap"),
        )
        .step(
            step::require((snapshot("sourceBefore") - var("inAmount")).eq(source_balance))
                .label("soldWhatTheCapCharged"),
        )
}
// #endregion jupiter-daily-cap

// #region jupiter-deposit
/// Deposit into Kamino exactly what a Jupiter swap produced.
pub fn jupiter_deposit_exact_output() -> Template {
    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .input("minimumOut", Type::U64)
        .account("jupiter", account::program(JUPITER_V6))
        .account("kamino", account::program(KAMINO_LEND))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "instructionsSysvar",
            account::readonly().address(INSTRUCTIONS_SYSVAR_ID),
        )
        .account("owner", account::signer().writable())
        .account("sourceAta", account::writable())
        .account("destinationAta", token_account())
        .account("obligation", account::writable())
        .account("lendingMarket", account::readonly())
        .account("lendingMarketAuthority", account::readonly())
        .account("reserve", account::writable())
        .account("reserveLiquidityMint", account::readonly())
        .account("reserveLiquiditySupply", account::writable())
        .account("reserveCollateralMint", account::writable())
        .account("reserveDestinationDepositCollateral", account::writable())
        .account_group("routeAccounts")
        .account_group("farmAccounts")
        .steps(check_route_platform_fee())
        .step(
            step::guard_signer_group("routeAccounts", "owner")
                .allow("sourceAta")
                .allow("destinationAta")
                .allow_signer_writable()
                .label("guardRouteAccounts"),
        )
        .step(step::guard_signer_group("farmAccounts", "owner").label("guardFarmAccounts"))
        .step(
            step::snapshot("balanceBefore", balance_of("destinationAta"))
                .label("readBalanceBeforeSwap"),
        )
        .step(
            step::invoke("jupiter")
                .readonly("tokenProgram")
                .signer("owner")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("routeAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(input("routeArgs")))
                .label("swap"),
        )
        .step(
            step::let_(
                "received",
                balance_of("destinationAta") - snapshot("balanceBefore"),
            )
            .label("measureSwapOutput"),
        )
        .step(step::require(var("received").gte(input("minimumOut"))).label("swapMetItsFloor"))
        .step(
            step::invoke("kamino")
                .writable_signer("owner")
                .writable("obligation")
                .readonly("lendingMarket")
                .readonly("lendingMarketAuthority")
                .writable("reserve")
                .readonly("reserveLiquidityMint")
                .writable("reserveLiquiditySupply")
                .writable("reserveCollateralMint")
                .writable("reserveDestinationDepositCollateral")
                .writable("destinationAta")
                .readonly("kamino")
                .readonly("tokenProgram")
                .readonly("tokenProgram")
                .readonly("instructionsSysvar")
                .account_group("farmAccounts")
                .data(data::literal(kamino_deposit()))
                .data(data::u64(var("received")))
                .label("depositSwapOutput"),
        )
}
// #endregion jupiter-deposit

// #region jupiter-oracle-swap
/// The Pyth feed id for SOL/USD.
const FEED_ID: [u8; 32] = [
    0xef, 0x0d, 0x8b, 0x6f, 0xda, 0x2c, 0xeb, 0xa4, 0x1d, 0xa1, 0x5d, 0x40, 0x95, 0xd1, 0xda, 0x39,
    0x2a, 0x0d, 0x2f, 0x8e, 0xd0, 0xc6, 0xc7, 0xbc, 0x0f, 0x4c, 0xfa, 0xc8, 0xc2, 0x80, 0xb5, 0x6d,
];
/// How far below the oracle's price the fill may land, in basis points.
const TOLERANCE_BPS: u128 = 100;

/// Swap through Jupiter only at a fill the Pyth price backs.
pub fn jupiter_oracle_checked_swap() -> Template {
    let pinned_mint = |address: Pubkey| {
        account::readonly()
            .address(address)
            .owner(TOKEN_PROGRAM_ID)
            .min_data_length(SPL_MINT_LENGTH)
    };
    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .account("jupiter", account::program(JUPITER_V6))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "priceUpdate",
            account::readonly()
                .owner(PYTH_RECEIVER)
                .min_data_length(PYTH_LENGTH)
                .discriminator(anchor_account_discriminator("PriceUpdateV2")),
        )
        .account("trader", account::signer().writable())
        .account("sourceAta", token_account())
        .account("destinationAta", token_account())
        .account("sourceMint", pinned_mint(WRAPPED_SOL_MINT))
        .account("destinationMint", pinned_mint(USDC_MINT))
        .account_group("routeAccounts")
        .step(
            step::require(
                account_data("priceUpdate", PYTH_VERIFICATION_LEVEL, ReadType::U8)
                    .eq(u64(PYTH_VERIFICATION_LEVEL_FULL)),
            )
            .label("priceIsFullyVerified"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_FEED_ID, ReadType::Pubkey).eq(pubkey(FEED_ID)),
            )
            .label("priceIsTheExpectedFeed"),
        )
        .step(
            step::require(
                (clock_unix_timestamp()
                    - account_data("priceUpdate", PYTH_PUBLISH_TIME, ReadType::I64))
                .lte(i64(60)),
            )
            .label("oracleIsFresh"),
        )
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_MINT_OFFSET, ReadType::Pubkey)
                    .eq(key("sourceMint")),
            )
            .label("sourceHoldsTheSourceMint"),
        )
        .step(
            step::require(
                account_data(
                    "destinationAta",
                    TOKEN_ACCOUNT_MINT_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("destinationMint")),
            )
            .label("destinationHoldsTheDestinationMint"),
        )
        .step(step::let_("traderKey", account_key("trader")))
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(var("traderKey")),
            )
            .label("sellsTheTradersOwnTokens"),
        )
        .step(
            step::require(
                account_data(
                    "destinationAta",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(var("traderKey")),
            )
            .label("proceedsGoToTheTrader"),
        )
        .step(
            step::let_(
                "scale",
                account_data("destinationMint", SPL_MINT_DECIMALS, ReadType::U8).cast(Type::I64)
                    + account_data("priceUpdate", PYTH_EXPONENT, ReadType::I32)
                    - account_data("sourceMint", SPL_MINT_DECIMALS, ReadType::U8).cast(Type::I64),
            )
            .label("computeDecimalScale"),
        )
        .step(
            step::let_(
                "oraclePrice",
                account_data("priceUpdate", PYTH_PRICE, ReadType::I64),
            )
            .label("readOraclePrice"),
        )
        .step(step::require(var("oraclePrice").gt(i64(0))).label("oraclePriceIsPositive"))
        .steps(check_route_platform_fee())
        .step(
            step::let_(
                "inAmount",
                read_bytes(
                    input("routeArgs"),
                    var("routeLen") - u64(JUPITER_ROUTE_TAIL_LENGTH),
                    ReadType::U64,
                ),
            )
            .label("readInAmount"),
        )
        .step(
            step::guard_signer_group("routeAccounts", "trader")
                .allow("sourceAta")
                .allow("destinationAta")
                .allow_signer_writable()
                .label("guardRouteAccounts"),
        )
        .step(step::snapshot("sourceBefore", balance_of("sourceAta")).label("readSourceBeforeSwap"))
        .step(
            step::snapshot("balanceBefore", balance_of("destinationAta"))
                .label("readBalanceBeforeSwap"),
        )
        .step(
            step::invoke("jupiter")
                .readonly("tokenProgram")
                .signer("trader")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("routeAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(input("routeArgs")))
                .label("swap"),
        )
        .step(
            step::let_("sold", snapshot("sourceBefore") - balance_of("sourceAta"))
                .label("measureAmountSold"),
        )
        .step(step::require(var("sold").eq(var("inAmount"))).label("soldTheRouteInput"))
        .step(
            step::let_(
                "scaled",
                var("sold").cast(Type::U128) * var("oraclePrice").cast(Type::U128),
            )
            .label("computeRawValue"),
        )
        .step(
            step::if_else(
                var("scale").gte(i64(0)),
                [step::assign(
                    "scaled",
                    var("scaled") * power_of_ten(var("scale").cast(Type::U64)),
                )],
                [step::assign(
                    "scaled",
                    var("scaled") / power_of_ten(neg(var("scale")).cast(Type::U64)),
                )],
            )
            .label("scaleByDecimals"),
        )
        .step(
            step::let_(
                "fairOut",
                multiply_divide(
                    var("scaled"),
                    u128(10_000 - TOLERANCE_BPS),
                    u128(10_000),
                )
                .cast(Type::U64),
            )
            .label("computeOracleFloor"),
        )
        .step(
            step::require(
                (balance_of("destinationAta") - snapshot("balanceBefore")).gte(var("fairOut")),
            )
            .label("fillBeatTheOracle"),
        )
}
// #endregion jupiter-oracle-swap

// =================================================================================== Kamino

// #region kamino-liquidate
/// Liquidate a Kamino obligation only if the liquidator walks away with the bounty.
pub fn kamino_liquidate_with_proof() -> Template {
    Template::new()
        .input("liquidityAmount", Type::U64)
        .input("minAcceptableReceived", Type::U64)
        .input("minimumBounty", Type::U64)
        .account("kamino", account::program(KAMINO_LEND))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "instructionsSysvar",
            account::readonly().address(INSTRUCTIONS_SYSVAR_ID),
        )
        .account("liquidator", account::signer())
        .account("obligation", account::writable())
        .account("lendingMarket", account::readonly())
        .account("lendingMarketAuthority", account::readonly())
        .account("repayReserve", account::writable())
        .account("repayReserveLiquidityMint", account::readonly())
        .account("repayReserveLiquiditySupply", account::writable())
        .account("withdrawReserve", account::writable())
        .account("withdrawReserveLiquidityMint", account::readonly())
        .account("withdrawReserveCollateralMint", account::writable())
        .account("withdrawReserveCollateralSupply", account::writable())
        .account("withdrawReserveLiquiditySupply", account::writable())
        .account("withdrawReserveFeeReceiver", account::writable())
        .account("userSourceLiquidity", account::writable())
        .account("userDestinationCollateral", token_account())
        .account("userDestinationLiquidity", token_account())
        .account_group("farmAccounts")
        .step(
            step::require(
                account_data(
                    "userDestinationLiquidity",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("liquidator")),
            )
            .label("bountyGoesToTheLiquidator"),
        )
        .step(
            step::require(
                account_data(
                    "userDestinationCollateral",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("liquidator")),
            )
            .label("seizedCollateralGoesToTheLiquidator"),
        )
        .step(step::guard_signer_group("farmAccounts", "liquidator").label("guardFarmAccounts"))
        .step(
            step::snapshot("payoutBefore", balance_of("userDestinationLiquidity"))
                .label("readPayoutBefore"),
        )
        .step(
            step::invoke("kamino")
                .signer("liquidator")
                .writable("obligation")
                .readonly("lendingMarket")
                .readonly("lendingMarketAuthority")
                .writable("repayReserve")
                .readonly("repayReserveLiquidityMint")
                .writable("repayReserveLiquiditySupply")
                .writable("withdrawReserve")
                .readonly("withdrawReserveLiquidityMint")
                .writable("withdrawReserveCollateralMint")
                .writable("withdrawReserveCollateralSupply")
                .writable("withdrawReserveLiquiditySupply")
                .writable("withdrawReserveFeeReceiver")
                .writable("userSourceLiquidity")
                .writable("userDestinationCollateral")
                .writable("userDestinationLiquidity")
                .readonly("tokenProgram")
                .readonly("tokenProgram")
                .readonly("tokenProgram")
                .readonly("instructionsSysvar")
                .account_group("farmAccounts")
                .data(data::literal(kamino_liquidate()))
                .data(data::u64(input("liquidityAmount")))
                .data(data::u64(input("minAcceptableReceived")))
                .data(data::u64(u64(0)))
                .label("liquidate"),
        )
        .step(
            step::require(
                (balance_of("userDestinationLiquidity") - snapshot("payoutBefore"))
                    .gte(input("minimumBounty")),
            )
            .label("liquidationPaidTheBounty"),
        )
}
// #endregion kamino-liquidate

// #region kamino-repay
/// Swap collateral into the borrowed asset and repay exactly what the swap produced.
pub fn kamino_repay_swap_output() -> Template {
    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .input("minimumRepayment", Type::U64)
        .account("jupiter", account::program(JUPITER_V6))
        .account("kamino", account::program(KAMINO_LEND))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account(
            "instructionsSysvar",
            account::readonly().address(INSTRUCTIONS_SYSVAR_ID),
        )
        .account("borrower", account::signer())
        .account("collateralAta", account::writable())
        .account("borrowedAssetAta", token_account())
        .account("obligation", account::writable())
        .account("lendingMarket", account::readonly())
        .account("repayReserve", account::writable())
        .account("reserveLiquidityMint", account::readonly())
        .account("reserveLiquiditySupply", account::writable())
        .account_group("routeAccounts")
        .account_group("farmAccounts")
        .step(
            step::require(
                account_data(
                    "borrowedAssetAta",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("borrower")),
            )
            .label("swapPaysTheBorrower"),
        )
        .steps(check_route_platform_fee())
        .step(
            step::guard_signer_group("routeAccounts", "borrower")
                .allow("collateralAta")
                .allow("borrowedAssetAta")
                .allow_signer_writable()
                .label("guardRouteAccounts"),
        )
        .step(step::guard_signer_group("farmAccounts", "borrower").label("guardFarmAccounts"))
        .step(
            step::snapshot("balanceBefore", balance_of("borrowedAssetAta"))
                .label("readBalanceBeforeSwap"),
        )
        .step(
            step::invoke("jupiter")
                .readonly("tokenProgram")
                .signer("borrower")
                .writable("collateralAta")
                .writable("borrowedAssetAta")
                .account_group("routeAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(input("routeArgs")))
                .label("swapCollateralIntoDebtAsset"),
        )
        .step(
            step::let_(
                "swapped",
                balance_of("borrowedAssetAta") - snapshot("balanceBefore"),
            )
            .label("measureSwapOutput"),
        )
        .step(
            step::require(var("swapped").gte(input("minimumRepayment"))).label("swapWorthRepaying"),
        )
        .step(
            step::invoke("kamino")
                .signer("borrower")
                .writable("obligation")
                .readonly("lendingMarket")
                .writable("repayReserve")
                .readonly("reserveLiquidityMint")
                .writable("reserveLiquiditySupply")
                .writable("borrowedAssetAta")
                .readonly("tokenProgram")
                .readonly("instructionsSysvar")
                .account_group("farmAccounts")
                .data(data::literal(kamino_repay()))
                .data(data::u64(var("swapped")))
                .label("repayWhatTheSwapProduced"),
        )
}
// #endregion kamino-repay

// ===================================================================================== Orca

// #region orca-compound
/// Collect a Whirlpools position's fees and add them back as liquidity.
pub fn orca_compound_fees() -> Template {
    Template::new()
        .input("dustFloor", Type::U64)
        .input("minSqrtPrice", Type::U128)
        .input("maxSqrtPrice", Type::U128)
        .account("whirlpoolProgram", account::program(ORCA_WHIRLPOOL))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("memoProgram", account::program(MEMO_PROGRAM))
        .account("positionAuthority", account::signer())
        .account("whirlpool", account::writable())
        .account(
            "position",
            account::writable()
                .owner(ORCA_WHIRLPOOL)
                .min_data_length(ORCA_POSITION_LENGTH)
                .discriminator(anchor_account_discriminator("Position")),
        )
        .account(
            "positionTokenAccount",
            account::readonly()
                .owners(TOKEN_PROGRAMS)
                .min_data_length(TOKEN_ACCOUNT_LENGTH),
        )
        .account("tokenMintA", account::readonly())
        .account("tokenMintB", account::readonly())
        .account("tokenOwnerAccountA", token_account())
        .account("tokenOwnerAccountB", token_account())
        .account("tokenVaultA", account::writable())
        .account("tokenVaultB", account::writable())
        .account("tickArrayLower", account::writable())
        .account("tickArrayUpper", account::writable())
        .step(
            step::let_(
                "positionHolder",
                account_data(
                    "positionTokenAccount",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                ),
            )
            .label("readPositionHolder"),
        )
        .step(
            step::require(
                account_data(
                    "tokenOwnerAccountA",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(var("positionHolder"))
                .and(
                    account_data(
                        "tokenOwnerAccountB",
                        TOKEN_ACCOUNT_OWNER_OFFSET,
                        ReadType::Pubkey,
                    )
                    .eq(var("positionHolder")),
                ),
            )
            .label("feesGoToThePositionHolder"),
        )
        .step(
            step::let_(
                "hasLiquidity",
                account_data("position", ORCA_POSITION_LIQUIDITY, ReadType::U128).gt(u128(0)),
            )
            .label("readLiquidity"),
        )
        .step(
            step::invoke("whirlpoolProgram")
                .writable("whirlpool")
                .writable("position")
                .readonly("tickArrayLower")
                .readonly("tickArrayUpper")
                .data(data::literal(orca_update_fees_and_rewards()))
                .when(var("hasLiquidity"))
                .label("updateFees"),
        )
        .step(
            step::let_(
                "owedA",
                account_data("position", ORCA_POSITION_FEE_OWED_A, ReadType::U64),
            )
            .label("readFeesOwedA"),
        )
        .step(
            step::let_(
                "owedB",
                account_data("position", ORCA_POSITION_FEE_OWED_B, ReadType::U64),
            )
            .label("readFeesOwedB"),
        )
        .step(step::let_("earnedA", var("owedA").gt(input("dustFloor"))))
        .step(step::let_("earnedB", var("owedB").gt(input("dustFloor"))))
        .step(
            step::invoke("whirlpoolProgram")
                .readonly("whirlpool")
                .signer("positionAuthority")
                .writable("position")
                .readonly("positionTokenAccount")
                .writable("tokenOwnerAccountA")
                .writable("tokenVaultA")
                .writable("tokenOwnerAccountB")
                .writable("tokenVaultB")
                .readonly("tokenProgram")
                .data(data::literal(orca_collect_fees()))
                .when(var("earnedA").or(var("earnedB")))
                .label("collectFees"),
        )
        .step(
            step::invoke("whirlpoolProgram")
                .writable("whirlpool")
                .readonly("tokenProgram")
                .readonly("tokenProgram")
                .readonly("memoProgram")
                .signer("positionAuthority")
                .writable("position")
                .readonly("positionTokenAccount")
                .readonly("tokenMintA")
                .readonly("tokenMintB")
                .writable("tokenOwnerAccountA")
                .writable("tokenOwnerAccountB")
                .writable("tokenVaultA")
                .writable("tokenVaultB")
                .writable("tickArrayLower")
                .writable("tickArrayUpper")
                .data(data::literal(orca_increase_liquidity_by_token_amounts_v2()))
                .data(data::literal(ORCA_BY_TOKEN_AMOUNTS))
                .data(data::u64(var("owedA")))
                .data(data::u64(var("owedB")))
                .data(data::u128(input("minSqrtPrice")))
                .data(data::u128(input("maxSqrtPrice")))
                .data(data::literal(OPTION_NONE))
                .when(var("hasLiquidity").and(var("earnedA").and(var("earnedB"))))
                .label("compoundFees"),
        )
}
// #endregion orca-compound

// #region orca-harvest
/// Collect the fees of many Whirlpools positions, each only when it is worth it.
pub fn orca_harvest_many_positions() -> Template {
    let position = account::iteration("position");
    let above_floor =
        |offset: u32| account_data(position.clone(), offset, ReadType::U64).gt(input("dustFloor"));
    Template::new()
        .input("dustFloor", Type::U64)
        .account("whirlpoolProgram", account::program(ORCA_WHIRLPOOL))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("positionAuthority", account::signer())
        .account("whirlpool", account::writable())
        .account("tokenOwnerAccountA", token_account())
        .account("tokenOwnerAccountB", token_account())
        .account("tokenVaultA", account::writable())
        .account("tokenVaultB", account::writable())
        .batch(
            Batch::new(12)
                .min_iterations(1)
                .account(
                    "position",
                    account::writable()
                        .owner(ORCA_WHIRLPOOL)
                        .min_data_length(ORCA_POSITION_LENGTH)
                        .discriminator(anchor_account_discriminator("Position")),
                )
                .account(
                    "positionTokenAccount",
                    account::readonly()
                        .owners(TOKEN_PROGRAMS)
                        .min_data_length(TOKEN_ACCOUNT_LENGTH),
                )
                .account("tickArrayLower", account::readonly())
                .account("tickArrayUpper", account::readonly()),
        )
        .step(
            step::let_(
                "feeOwnerA",
                account_data(
                    "tokenOwnerAccountA",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                ),
            )
            .label("readFeeOwnerA"),
        )
        .step(
            step::let_(
                "feeOwnerB",
                account_data(
                    "tokenOwnerAccountB",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                ),
            )
            .label("readFeeOwnerB"),
        )
        .step(
            step::for_each()
                .step(
                    step::let_(
                        "positionHolder",
                        account_data(
                            account::iteration("positionTokenAccount"),
                            TOKEN_ACCOUNT_OWNER_OFFSET,
                            ReadType::Pubkey,
                        ),
                    )
                    .label("readPositionHolder"),
                )
                .step(
                    step::require(
                        var("positionHolder")
                            .eq(var("feeOwnerA"))
                            .and(var("positionHolder").eq(var("feeOwnerB"))),
                    )
                    .label("positionBelongsToTheFeeOwner"),
                )
                .step(
                    step::invoke("whirlpoolProgram")
                        .writable("whirlpool")
                        .writable(position.clone())
                        .readonly(account::iteration("tickArrayLower"))
                        .readonly(account::iteration("tickArrayUpper"))
                        .data(data::literal(orca_update_fees_and_rewards()))
                        .when(
                            account_data(position.clone(), ORCA_POSITION_LIQUIDITY, ReadType::U128)
                                .gt(u128(0)),
                        )
                        .label("updateIfLiquid"),
                )
                .step(
                    step::invoke("whirlpoolProgram")
                        .readonly("whirlpool")
                        .signer("positionAuthority")
                        .writable(position.clone())
                        .readonly(account::iteration("positionTokenAccount"))
                        .writable("tokenOwnerAccountA")
                        .writable("tokenVaultA")
                        .writable("tokenOwnerAccountB")
                        .writable("tokenVaultB")
                        .readonly("tokenProgram")
                        .data(data::literal(orca_collect_fees()))
                        .when(
                            above_floor(ORCA_POSITION_FEE_OWED_A)
                                .or(above_floor(ORCA_POSITION_FEE_OWED_B)),
                        )
                        .label("collectIfWorthIt"),
                )
                .label("everyPosition"),
        )
}
// #endregion orca-harvest

// ================================================================================= pump.fun

// #region pump-buy-basket
/// Buy several pump.fun coins on their bonding curves, the total within a budget.
pub fn pump_fun_buy_basket() -> Template {
    let row = account::iteration;
    Template::new()
        .input("budget", Type::U64)
        .account("pumpProgram", account::program(PUMP_FUN))
        .account("global", account::readonly())
        .account("buyer", account::signer().writable())
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("tokenProgram", account::program(TOKEN_2022_PROGRAM_ID))
        .account("eventAuthority", account::readonly())
        .account("globalVolumeAccumulator", account::writable())
        .account("userVolumeAccumulator", account::writable())
        .account("feeConfig", account::readonly())
        .account("feeProgram", account::program(PUMP_FEES))
        .account("buybackFeeRecipient", account::writable())
        .batch(
            Batch::new(7)
                .min_iterations(1)
                .account("mint", account::readonly())
                .account(
                    "bondingCurve",
                    account::writable()
                        .owner(PUMP_FUN)
                        .min_data_length(PUMP_CURVE_MIN_LENGTH)
                        .discriminator(anchor_account_discriminator("BondingCurve")),
                )
                .account("curveTokenAccount", account::writable())
                .account("buyerTokenAccount", token_2022_account())
                .account("creatorVault", account::writable())
                .account("bondingCurveV2", account::readonly())
                .account("feeRecipient", account::writable())
                .input("amount", Type::U64)
                .input("maxSolCost", Type::U64),
        )
        .step(step::let_("spent", u64(0)))
        .step(
            step::for_each()
                .step(
                    step::require(
                        account_data(
                            row("buyerTokenAccount"),
                            TOKEN_ACCOUNT_OWNER_OFFSET,
                            ReadType::Pubkey,
                        )
                        .eq(key("buyer")),
                    )
                    .label("tokensGoToTheBuyer"),
                )
                .step(
                    step::require(
                        account_data(row("bondingCurve"), PUMP_CURVE_COMPLETE, ReadType::Bool)
                            .not(),
                    )
                    .label("curveNotGraduated"),
                )
                .step(step::let_("lamportsBefore", lamports("buyer")).label("readLamportsBefore"))
                .step(
                    step::invoke("pumpProgram")
                        .readonly("global")
                        .writable(row("feeRecipient"))
                        .readonly(row("mint"))
                        .writable(row("bondingCurve"))
                        .writable(row("curveTokenAccount"))
                        .writable(row("buyerTokenAccount"))
                        .writable_signer("buyer")
                        .readonly("systemProgram")
                        .readonly("tokenProgram")
                        .writable(row("creatorVault"))
                        .readonly("eventAuthority")
                        .readonly("pumpProgram")
                        .writable("globalVolumeAccumulator")
                        .writable("userVolumeAccumulator")
                        .readonly("feeConfig")
                        .readonly("feeProgram")
                        .readonly(row("bondingCurveV2"))
                        .writable("buybackFeeRecipient")
                        .data(data::literal(pump_fun_buy()))
                        .data(data::u64(row_input("amount")))
                        .data(data::u64(row_input("maxSolCost")))
                        .data(data::literal(PUMP_TRACK_VOLUME))
                        .label("buyOnTheCurve"),
                )
                .step(
                    step::assign(
                        "spent",
                        var("spent") + (var("lamportsBefore") - lamports("buyer")),
                    )
                    .label("addWhatItCost"),
                )
                .step(step::require(var("spent").lte(input("budget"))).label("withinBudget"))
                .carry("spent")
                .label("everyCoin"),
        )
}
// #endregion pump-buy-basket

// #region pump-sell-all
/// Sell a whole balance of a pump.fun coin on its bonding curve, with a floor on the SOL received.
pub fn pump_fun_sell_all() -> Template {
    Template::new()
        .input("minSolOut", Type::U64)
        .account("pumpProgram", account::program(PUMP_FUN))
        .account("global", account::readonly())
        .account("feeRecipient", account::writable())
        .account("mint", account::readonly())
        .account(
            "bondingCurve",
            account::writable()
                .owner(PUMP_FUN)
                .min_data_length(PUMP_CURVE_MIN_LENGTH)
                .discriminator(anchor_account_discriminator("BondingCurve")),
        )
        .account("curveTokenAccount", account::writable())
        .account("sellerTokenAccount", token_2022_account())
        .account("seller", account::signer().writable())
        .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
        .account("creatorVault", account::writable())
        .account("tokenProgram", account::program(TOKEN_2022_PROGRAM_ID))
        .account("eventAuthority", account::readonly())
        .account("feeConfig", account::readonly())
        .account("feeProgram", account::program(PUMP_FEES))
        .account("bondingCurveV2", account::readonly())
        .account("buybackFeeRecipient", account::writable())
        .step(
            step::require(
                account_data(
                    "sellerTokenAccount",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("seller")),
            )
            .label("sellsTheSellersOwnTokens"),
        )
        .step(
            step::require(
                account_data(
                    "sellerTokenAccount",
                    TOKEN_ACCOUNT_MINT_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("mint")),
            )
            .label("holdsTheCurvesCoin"),
        )
        .step(
            step::require(account_data("bondingCurve", PUMP_CURVE_COMPLETE, ReadType::Bool).not())
                .label("curveNotGraduated"),
        )
        .step(step::let_("balance", balance_of("sellerTokenAccount")).label("readBalance"))
        .step(step::require(var("balance").gt(u64(0))).label("hasTokensToSell"))
        .step(step::let_("lamportsBefore", lamports("seller")).label("readLamportsBefore"))
        .step(
            step::invoke("pumpProgram")
                .readonly("global")
                .writable("feeRecipient")
                .readonly("mint")
                .writable("bondingCurve")
                .writable("curveTokenAccount")
                .writable("sellerTokenAccount")
                .writable_signer("seller")
                .readonly("systemProgram")
                .writable("creatorVault")
                .readonly("tokenProgram")
                .readonly("eventAuthority")
                .readonly("pumpProgram")
                .readonly("feeConfig")
                .readonly("feeProgram")
                .readonly("bondingCurveV2")
                .writable("buybackFeeRecipient")
                .data(data::literal(pump_fun_sell()))
                .data(data::u64(var("balance")))
                .data(data::u64(u64(0)))
                .label("sellEverything"),
        )
        .step(
            step::require((lamports("seller") - var("lamportsBefore")).gte(input("minSolOut")))
                .label("receivedAtLeastMinSolOut"),
        )
}
// #endregion pump-sell-all

// ===================================================================================== Pyth

// #region pyth-gate
/// Act on a Jupiter route only while a fresh Pyth price sits inside a band.
pub fn pyth_fresh_price_gate() -> Template {
    let price = account_data("priceUpdate", PYTH_PRICE, ReadType::I64);
    let confidence = account_data("priceUpdate", PYTH_CONFIDENCE, ReadType::U64);
    let publish_time = account_data("priceUpdate", PYTH_PUBLISH_TIME, ReadType::I64);
    Template::new()
        .input("feedId", Type::Pubkey)
        .input("exponent", Type::I32)
        .input("maximumAge", Type::I64)
        .input("maximumConfidence", Type::U64)
        .input("floorPrice", Type::I64)
        .input("ceilingPrice", Type::I64)
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .account(
            "priceUpdate",
            account::readonly()
                .owner(PYTH_RECEIVER)
                .min_data_length(PYTH_LENGTH)
                .discriminator(anchor_account_discriminator("PriceUpdateV2")),
        )
        .account("actionProgram", account::program(JUPITER_V6))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("actor", account::signer().writable())
        .account("sourceAta", account::writable())
        .account("destinationAta", account::writable())
        .account_group("actionAccounts")
        .step(
            step::require(
                account_data("priceUpdate", PYTH_VERIFICATION_LEVEL, ReadType::U8)
                    .eq(u64(PYTH_VERIFICATION_LEVEL_FULL)),
            )
            .label("priceIsFullyVerified"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_FEED_ID, ReadType::Pubkey).eq(input("feedId")),
            )
            .label("priceIsTheExpectedFeed"),
        )
        .step(
            step::require(
                account_data("priceUpdate", PYTH_EXPONENT, ReadType::I32).eq(input("exponent")),
            )
            .label("priceExponentIsExpected"),
        )
        .step(
            step::require((clock_unix_timestamp() - publish_time).lte(input("maximumAge")))
                .label("priceIsFresh"),
        )
        .step(step::require(confidence.lte(input("maximumConfidence"))).label("publishersAgree"))
        .step(step::require(price.clone().gte(input("floorPrice"))).label("priceAboveFloor"))
        .step(step::require(price.lte(input("ceilingPrice"))).label("priceBelowCeiling"))
        .steps(check_route_platform_fee())
        .step(
            step::guard_signer_group("actionAccounts", "actor")
                .allow("sourceAta")
                .allow("destinationAta")
                .allow_signer_writable()
                .label("guardActionAccounts"),
        )
        .step(
            step::invoke("actionProgram")
                .readonly("tokenProgram")
                .signer("actor")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("actionAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(input("routeArgs")))
                .label("actOnTheOracle"),
        )
}
// #endregion pyth-gate

// ========================================================================== signed quotes

// #region signed-quote
const QUOTE_LENGTH: u32 = 128;
const QUOTE_TAG_OFFSET: u32 = 0;
const QUOTE_PRICE: u32 = 8;
const QUOTE_MAX_AMOUNT: u32 = 16;
const QUOTE_EXPIRY: u32 = 24;
const QUOTE_TAKER: u32 = 32;
const QUOTE_BASE_MINT: u32 = 64;
const QUOTE_QUOTE_MINT: u32 = 96;

const QUOTE_TAG: [u8; 8] = *b"BLSTQT01";
const PRICE_SCALE: u64 = 1_000_000;

/// Settle a trade at a price the maker signed, in the instruction before this run.
pub fn signed_quote_settlement() -> Template {
    let quote = ed25519_signature(
        "instructions",
        current_instruction_index("instructions") - u64(1),
        key("maker"),
        QUOTE_LENGTH,
    )
    .name("quote");

    Template::new()
        .input("amount", Type::U64)
        .account(
            "instructions",
            account::readonly().address(INSTRUCTIONS_SYSVAR_ID),
        )
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("taker", account::signer())
        .account("maker", account::signer())
        .account("takerQuoteAccount", token_account())
        .account("makerQuoteAccount", token_account())
        .account("makerBaseAccount", token_account())
        .account("takerBaseAccount", token_account())
        .steps(quote.steps())
        .step(
            step::require(
                quote
                    .field(QUOTE_TAG_OFFSET, ReadType::U64)
                    .eq(u64(u64::from_le_bytes(QUOTE_TAG))),
            )
            .label("quoteIsTagged"),
        )
        .step(
            step::require(clock_unix_timestamp().lte(quote.field(QUOTE_EXPIRY, ReadType::I64)))
                .label("quoteHasNotExpired"),
        )
        .step(
            step::require(quote.field(QUOTE_TAKER, ReadType::Pubkey).eq(key("taker")))
                .label("quoteIsForThisTaker"),
        )
        .step(
            step::require(input("amount").lte(quote.field(QUOTE_MAX_AMOUNT, ReadType::U64)))
                .label("withinTheQuotedSize"),
        )
        .step(
            step::require(
                account_data(
                    "takerQuoteAccount",
                    TOKEN_ACCOUNT_MINT_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(quote.field(QUOTE_QUOTE_MINT, ReadType::Pubkey)),
            )
            .label("paysInTheQuotedMint"),
        )
        .step(
            step::require(
                account_data(
                    "makerBaseAccount",
                    TOKEN_ACCOUNT_MINT_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(quote.field(QUOTE_BASE_MINT, ReadType::Pubkey)),
            )
            .label("deliversTheQuotedMint"),
        )
        .step(
            step::require(
                account_data(
                    "makerQuoteAccount",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(key("maker")),
            )
            .label("paymentReachesTheMaker"),
        )
        .step(
            step::require(account_key("takerQuoteAccount").ne(account_key("makerQuoteAccount")))
                .label("distinctQuoteAccounts"),
        )
        .step(
            step::let_(
                "payment",
                input("amount")
                    .mul_div_up(quote.field(QUOTE_PRICE, ReadType::U64), u64(PRICE_SCALE)),
            )
            .label("priceTheFill"),
        )
        .step(
            token_transfer(
                "tokenProgram",
                "takerQuoteAccount",
                "makerQuoteAccount",
                "taker",
                var("payment"),
            )
            .label("takerPays"),
        )
        .step(
            token_transfer(
                "tokenProgram",
                "makerBaseAccount",
                "takerBaseAccount",
                "maker",
                input("amount"),
            )
            .label("makerDelivers"),
        )
}
// #endregion signed-quote

// ============================================================================ token sweep

// #region token-sweep
/// Sell a token account's whole balance through Jupiter, at the quote rescaled to it.
pub fn token_sweep_into_swap() -> Template {
    Template::new()
        .input("routeArgs", Type::Bytes(JUPITER_ROUTE_MAX_ARGS_LENGTH))
        .input("dustFloor", Type::U64)
        .account("jupiter", account::program(JUPITER_V6))
        .account("tokenProgram", account::program(TOKEN_PROGRAM_ID))
        .account("seller", account::signer().writable())
        .account("sourceAta", token_account())
        .account("destinationAta", token_account())
        .account_group("routeAccounts")
        .step(step::let_("sellerKey", account_key("seller")))
        .step(
            step::require(
                account_data("sourceAta", TOKEN_ACCOUNT_OWNER_OFFSET, ReadType::Pubkey)
                    .eq(var("sellerKey")),
            )
            .label("sweepsTheSellersOwnBalance"),
        )
        .step(
            step::require(
                account_data(
                    "destinationAta",
                    TOKEN_ACCOUNT_OWNER_OFFSET,
                    ReadType::Pubkey,
                )
                .eq(var("sellerKey")),
            )
            .label("proceedsGoToTheSeller"),
        )
        .step(step::let_("available", balance_of("sourceAta")).label("readSellableBalance"))
        .step(step::require(var("available").gt(input("dustFloor"))).label("worthSelling"))
        .step(step::let_("routeLen", bytes_length(input("routeArgs"))).label("measureRouteArgs"))
        .step(
            step::require(var("routeLen").gte(u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)))
                .label("routeArgsWellFormed"),
        )
        .step(
            step::let_(
                "planLen",
                var("routeLen") - u64(JUPITER_ROUTE_TAIL_LENGTH),
            )
            .label("computePlanLen"),
        )
        .step(
            step::let_(
                "quotedInAmount",
                read_bytes(input("routeArgs"), var("planLen"), ReadType::U64),
            )
            .label("readQuotedInAmount"),
        )
        .step(
            step::let_(
                "quotedOutAmount",
                read_bytes(input("routeArgs"), var("planLen") + u64(8), ReadType::U64),
            )
            .label("readQuotedOutAmount"),
        )
        .step(
            step::let_(
                "slippageBps",
                read_bytes(input("routeArgs"), var("planLen") + u64(16), ReadType::U16),
            )
            .label("readSlippageBps"),
        )
        .step(
            step::let_(
                "platformFeeBps",
                read_bytes(input("routeArgs"), var("planLen") + u64(18), ReadType::U8),
            )
            .label("readPlatformFeeBps"),
        )
        .step(
            step::require(var("platformFeeBps").lte(u64(MAX_PLATFORM_FEE_BPS)))
                .label("platformFeeWithinCap"),
        )
        .step(
            step::let_(
                "quotedOut",
                multiply_divide(
                    var("quotedOutAmount"),
                    var("available"),
                    var("quotedInAmount"),
                ),
            )
            .label("rescaleQuoteToBalance"),
        )
        .step(
            step::guard_signer_group("routeAccounts", "seller")
                .allow("sourceAta")
                .allow("destinationAta")
                .allow_signer_writable()
                .label("guardRouteAccounts"),
        )
        .step(
            step::snapshot("proceedsBefore", balance_of("destinationAta"))
                .label("readProceedsBefore"),
        )
        .step(
            step::invoke("jupiter")
                .readonly("tokenProgram")
                .signer("seller")
                .writable("sourceAta")
                .writable("destinationAta")
                .account_group("routeAccounts")
                .data(data::literal(jupiter_route()))
                .data(data::bytes(slice_bytes(
                    input("routeArgs"),
                    0u32,
                    var("planLen"),
                )))
                .data(data::u64(var("available")))
                .data(data::u64(var("quotedOut")))
                .data(data::u16(var("slippageBps")))
                .data(data::u8(var("platformFeeBps")))
                .label("sell"),
        )
        .step(
            step::require(
                (balance_of("destinationAta") - snapshot("proceedsBefore")).gte(multiply_divide(
                    var("quotedOut"),
                    u64(10_000) - var("slippageBps"),
                    u64(10_000),
                )),
            )
            .label("saleMetTheQuote"),
        )
        .step(
            step::require(balance_of("sourceAta").lte(input("dustFloor")))
                .label("nothingMeaningfulLeftBehind"),
        )
}
// #endregion token-sweep
