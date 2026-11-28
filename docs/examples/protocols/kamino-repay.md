<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Repay what a swap produced

<p class="protocol-line">Kamino · Jupiter</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.kaminoRepaySwapOutput }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Jupiter, Meteora, and Kamino programs and accounts copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Sells collateral through Jupiter and repays a Kamino Lend loan with the exact swap proceeds in one atomic transaction.

Deleveraging involves two runtime unknowns: the exact swap fill and accrued loan interest. This template solves the first by reading the actual swap delta on chain, and relies on Kamino capping repayment at the current debt so any surplus remains safely in `borrowedAssetAta`.

The template:

1. requires `borrowedAssetAta` (pinned to `[SPL Token, Token-2022]`) to belong to `borrower` (`swapPaysTheBorrower`), preventing a builder from diverting unspent swap surplus to another owner;
2. validates `routeArgs` (`routeArgsWellFormed`) and reads `platformFeeBps` via `readBytes`, capping it at `MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`);
3. runs `step.guardSignerGroup` on `routeAccounts` (allowing only `[collateralAta, borrowedAssetAta]`, `guardRouteAccounts`) and on `farmAccounts` (`guardFarmAccounts`), preventing either group from draining another writable account of `borrower`;
4. snapshots `borrowedAssetAta`, invokes Jupiter `route` with `[JUPITER_ROUTE, routeArgs]`, computes `swapped = after - before`, and requires `swapped >= minimumRepayment` (`swapWorthRepaying`);
5. calls Kamino's `repay_obligation_liquidity_v2` for exactly `swapped`.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/kamino-repay-swap-output.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#kamino-repay [Rust · Template]

<<< @/../clients/js/examples/protocols/run/kamino-repay.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#kamino-repay [Rust · Run]

:::

The Rust template uses `token_account()`, `balance_of()`, and `check_route_platform_fee()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Jupiter's `route` starts with `tokenProgram`, `borrower`, `collateralAta`, and `borrowedAssetAta`. The template passes those four itself; pass the remaining accounts from index 4 onward as `routeAccounts`. See [Getting a Jupiter route](/examples/protocols/#jupiter-routes).

Kamino's v2 repayment takes 13 accounts: 9 declared by the template plus a 4-account `farmAccounts` group (`obligationFarmUserState`, `reserveFarmState`, `lendingMarketAuthority`, `KAMINO_FARMS`). For a reserve without a debt farm (such as SOL or USDC on the main market), pass the read-only Kamino program ID in both farm slots.

The Run tabs pass:

- **12 declared accounts:** `jupiter`, `kamino`, `tokenProgram`, `instructionsSysvar`, `borrower`, `collateralAta`, `borrowedAssetAta`, plus Kamino's 5 accounts (`obligation` through `reserveLiquiditySupply`).
- **2 inputs:** `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`) and `minimumRepayment` (`u64`).
- **2 account groups:** `routeAccounts` and `farmAccounts`.

Before the run, **refresh Kamino in the same transaction**; see [Refreshing Kamino](/examples/protocols/#kamino-refreshes).

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.kaminoRepaySwapOutput }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/kamino_repay_swap_output.rs` sells 1 SOL through Jupiter and Meteora behind Kamino refreshes, reducing the borrower's debt by the exact swap output.
- **Failures.** Rejects `minimumRepayment` 1 unit above the fill (`swapWorthRepaying`, rolling back the swap), foreign `borrowedAssetAta` owners (`swapPaysTheBorrower`), nonzero platform fees (`platformFeeWithinCap`), and unauthorized writable signer accounts in `routeAccounts` or `farmAccounts` (`guardRouteAccounts` / `guardFarmAccounts`).
- **Not tested.** Devnet/mainnet execution, a reserve with an active debt farm, and Token-2022 mints (the template pins `tokenProgram` to SPL Token even though `borrowedAssetAta` accepts both owners).

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
