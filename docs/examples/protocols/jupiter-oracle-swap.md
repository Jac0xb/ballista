<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Swap checked against an oracle

<p class="protocol-line">Jupiter · Pyth</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.jupiterOracleCheckedSwap }} bytes** (uploads in one legacy transaction without a fee `treasury`, or chunks automatically when a fee `treasury` is attached). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Jupiter, Meteora, and Pyth programs and accounts copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Sells wrapped SOL for USDC through Jupiter and reverts unless the fill paid at least Pyth's SOL/USD price minus 1% (`TOLERANCE_BPS = 100`).

Jupiter's `slippageBps` protects only against movement relative to Jupiter's own quote; it cannot detect a bad quote or manipulated pool inside the route. Checking the fill against an independent Pyth feed closes that gap.

The template enforces, in order:

- **Account-type and feed pins:** `priceUpdate` pins Pyth Receiver as owner, `minDataLength: 134`, and the 8-byte Anchor `PriceUpdateV2` discriminator; verification level must be `Full` (`priceIsFullyVerified`, locking the field offsets; see [reading offsets](/examples/protocols/#reading-offsets-from-an-account)); feed ID must match SOL/USD (`priceIsTheExpectedFeed`); publish time must be at most 60 seconds old (`oracleIsFresh`); and price must be positive (`oraclePriceIsPositive`).
- **Mint and trader ownership:** `sourceAta` and `destinationAta` use 2-owner `[SPL Token, Token-2022]` pins, must hold wrapped SOL and USDC respectively (`sourceHoldsTheSourceMint`, `destinationHoldsTheDestinationMint`), and must both belong to `trader` (`sellsTheTradersOwnTokens`, `proceedsGoToTheTrader`).
- **In-VM `routeArgs` inspection:** validates `routeArgs` length (`routeArgsWellFormed`), reads `platformFeeBps` and caps it at `MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`), and extracts `inAmount` from the 19-byte tail (`readInAmount`).
- **Signer-group lockdown:** runs `step.guardSignerGroup` on `routeAccounts` allowing only `[sourceAta, destinationAta]` (`guardRouteAccounts`), blocking any route from draining another writable account of `trader`.
- **Exact input debit & oracle valuation:** snapshots both token balances, invokes Jupiter `route`, verifies exactly `inAmount` left `sourceAta` (`soldTheRouteInput`), computes `sold × oraclePrice × 10^(destinationDecimals + exponent − sourceDecimals)` using structured `step.if` / `else` (`scaleByDecimals`, so only one `powerOfTen` branch executes), applies `(10_000 − TOLERANCE_BPS) / 10_000`, and requires `received >= fairOut` (`fillBeatTheOracle`).

The feed, pair, and tolerance are template constants so run builders cannot weaken them. Upload your own template to customize them.

It does not guard against:

- **Venue-internal fees.** The platform-fee cap covers Jupiter's `platformFeeBps`, not pool fees inside AMMs. `TOLERANCE_BPS` bounds total slippage plus fees.
- **Publisher disagreement (confidence width).** This template omits the confidence check; see [Act only on a fresh price](/examples/protocols/pyth-gate) for adding `publishersAgree`.
- **Price selection inside the 60-second window.** Whoever posts the price update can submit any Pyth attestation from the last 60 seconds.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/jupiter-oracle-checked-swap.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#jupiter-oracle-swap [Rust · Template]

<<< @/../clients/js/examples/protocols/run/jupiter-oracle-swap.ts [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#jupiter-oracle-swap [Rust · Run]

:::

The Rust template uses `token_account()`, `balance_of()`, and `check_route_platform_fee()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Jupiter's `route` starts with `tokenProgram`, `trader`, `sourceAta`, and `destinationAta`. The template passes those four itself; pass the remaining accounts from index 4 onward in `routeAccounts`.

The Run tabs pass:

- **8 declared accounts:** `jupiter`, `tokenProgram`, `priceUpdate`, `trader`, `sourceAta`, `destinationAta`, `sourceMint` (wSOL), and `destinationMint` (USDC).
- **1 input:** `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`).
- **1 account group:** `routeAccounts`.

`priceUpdate` must be a `Full`-verified `PriceUpdateV2` account for SOL/USD (`ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d`), such as Pyth's push-oracle feed `7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE` or a pull update posted earlier in the transaction. See [Getting a Jupiter route](/examples/protocols/#jupiter-routes).

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.jupiterOracleCheckedSwap }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), fits in one legacy `CreateTemplate` transaction without `treasury` (chunks automatically when `treasury` is attached), and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/oracle_checked_swap.rs` swaps 1 SOL for USDC through Jupiter and Meteora valued against Pyth's SOL/USD price, matching Jupiter's standalone fill to the last base unit.
- **Failures.** Rejects an oracle 5% above market (`fillBeatTheOracle`), decoy token accounts (`soldTheRouteInput`), foreign source/destination owners (`sellsTheTradersOwnTokens`, `proceedsGoToTheTrader`), wrong Pyth feed (`priceIsTheExpectedFeed`), wrong mint pin, nonzero platform fees (`platformFeeWithinCap`), and unauthorized writable signer accounts in `routeAccounts` (`guardRouteAccounts`).
- An opt-in devnet test verifies the Pyth offsets against live accounts.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
