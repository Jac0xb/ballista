<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Deposit what a swap produced

<p class="protocol-line">Jupiter · Kamino</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.jupiterDepositExactOutput }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Jupiter, Meteora, and Kamino programs and accounts copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Swaps through Jupiter and deposits the exact swap output into Kamino Lend in one atomic transaction.

Jupiter's `route` instruction takes an input amount, a *quoted* output amount, `slippageBps`, and `platformFeeBps`. Jupiter emits the actual fill amount only as a self-CPI event, not return data, so a calling program cannot read it with `get_return_data`. The only reliable source is the destination token account's post-swap balance delta.

Kamino's `deposit_reserve_liquidity_and_obligation_collateral_v2` requires `liquidity_amount` up front. A plain transaction must guess before the swap runs: guess high and the deposit reverts; guess low and dust stays uninvested.

The template:

1. validates `routeArgs` (`routeArgsWellFormed`) and reads `platformFeeBps` from the last byte, requiring it to be at most `MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`);
2. runs `step.guardSignerGroup` on `routeAccounts` (allowing only `[sourceAta, destinationAta]`, `guardRouteAccounts`) and on `farmAccounts` (`guardFarmAccounts`), preventing a route or farm list from draining any other writable account owned by or delegated to `owner`;
3. snapshots `destinationAta` (pinned to `[SPL Token, Token-2022]`) before the swap, invokes Jupiter `route` with `[JUPITER_ROUTE, routeArgs]`, and computes `received = after - before`;
4. requires `received >= minimumOut` (`swapMetItsFloor`) and invokes Kamino to deposit exactly `received`. Kamino mints whole cTokens, so at most 1 base unit of rounding remainder can stay behind.

It does not guard against:

- **A bad swap route or floor.** The run builder supplies `routeArgs` and `minimumOut`. Set `minimumOut` from your own quote, or attach a [Lighthouse post-condition trailer](/guide/template-lifecycle#post-condition-trailers) from the wallet.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/jupiter-deposit-exact-output.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#jupiter-deposit [Rust · Template]

<<< @/../clients/js/examples/protocols/run/jupiter-deposit.ts [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#jupiter-deposit [Rust · Run]

:::

The Rust template uses `token_account()`, `balance_of()`, and `check_route_platform_fee()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Jupiter's `route` starts with four accounts: `tokenProgram`, `owner`, `sourceAta`, and `destinationAta`. The template passes those four itself and deposits directly from `destinationAta`. Pass the rest of Jupiter's accounts as `routeAccounts`.

Kamino's v2 deposit takes 17 accounts: 14 declared by the template plus a 3-account `farmAccounts` group (`obligationFarmUserState`, `reserveFarmState`, `KAMINO_FARMS`). For a reserve without a collateral farm, pass the read-only Kamino program ID in both farm slots.

The Run tabs pass:

- **15 declared accounts:** `jupiter`, `kamino`, `tokenProgram`, `instructionsSysvar`, `owner`, `sourceAta`, `destinationAta`, plus Kamino's 8 accounts from `obligation` through `reserveDestinationDepositCollateral`.
- **2 inputs:** `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`) and `minimumOut` (`u64`).
- **2 account groups:** `routeAccounts` and `farmAccounts`.

Before the run:

- **Refresh Kamino in the same transaction.** Place [Kamino refreshes](/examples/protocols/#kamino-refreshes) ahead of the run instruction.
- **Initialize farm user state once** (`init_obligation_farms_for_reserve`) before an obligation's first deposit into a farmed reserve.

A full runner, `clients/js/examples/protocols/run-jupiter-deposit.ts`, validates a Jupiter Swap API `swapInstruction` response directly, strips the 8-byte discriminator into `routeArgs`, checks the first four accounts, and builds `routeAccounts` and `farmAccounts`. See [Getting a Jupiter route](/examples/protocols/#jupiter-routes).

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.jupiterDepositExactOutput }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/jupiter_deposit_exact_output.rs` sells 1 SOL for USDC through Jupiter and Meteora, then deposits into Kamino's farmed USDC reserve. Kamino deposited all but 1 base unit (cToken rounding).
- **Failures.** `minimumOut` 1 unit above the fill fails at `swapMetItsFloor` (nothing deposited); missing Kamino refreshes fail with `ObligationStale`; missing farm accounts fail with `FarmAccountsMissing`; nonzero platform fees fail at `platformFeeWithinCap` before Jupiter runs; unauthorized writable signer accounts in `routeAccounts` or `farmAccounts` fail at `guardRouteAccounts` / `guardFarmAccounts`.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
