<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Liquidate with a minimum payout

<p class="protocol-line">Kamino</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.kaminoLiquidateWithProof }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Kamino's program and accounts copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Liquidates an unhealthy Kamino Lend obligation and reverts unless the liquidator receives at least `minimumBounty` of redeemed collateral.

Once a borrower's debt passes the market's unhealthy threshold, anyone can repay part of the debt for seized collateral at a bonus. This template protects the liquidator against race conditions, stale oracle pricing, and misrouted payouts:

1. requires `liquidator` to own both payout accounts (`userDestinationLiquidity` and `userDestinationCollateral`, both pinned to `[SPL Token, Token-2022]`) since Kamino validates only their mints (`bountyGoesToTheLiquidator`, `seizedCollateralGoesToTheLiquidator`);
2. runs `step.guardSignerGroup` on `farmAccounts` (`guardFarmAccounts`), preventing the farm group from sneaking another writable account owned by or delegated to `liquidator`;
3. snapshots `userDestinationLiquidity`'s balance, invokes Kamino's `liquidate_obligation_and_redeem_reserve_collateral_v2`, and requires the payout delta to be at least `minimumBounty` (`liquidationPaidTheBounty`).

Inputs:

- `liquidityAmount`: maximum debt to repay in base units from `userSourceLiquidity` (Kamino caps a single liquidation, e.g. 10% in the tested market).
- `minAcceptableReceived`: Kamino's own `min_acceptable_received_liquidity_amount` floor (compared against Kamino's internal net payout; `0` disables it).
- `minimumBounty`: minimum actual token arrival in `userDestinationLiquidity`. This measures gross received collateral rather than net profit, so set it above the repaid debt's oracle value to require profit. Unredeemed cTokens in `userDestinationCollateral` do not count toward it.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/kamino-liquidate-with-proof.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#kamino-liquidate [Rust · Template]

<<< @/../clients/js/examples/protocols/run/kamino-liquidate.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#kamino-liquidate [Rust · Run]

:::

The Rust template uses `token_account()` and `balance_of()` from the [shared helpers](/examples/protocols/#rust-helpers).

If another liquidator heals the obligation first, Kamino fails and the run reverts. To skip cleanly instead, gate both the CPI and the bounty check with [`step.if`](/guide/expressions#structured-if-else-branching) comparing the obligation's `borrow_factor_adjusted_debt_value_sf` (offset 2208) against `unhealthy_borrow_value_sf` (offset 2256) after Kamino refreshes (untested; verify offsets against Kamino's current IDL).

## Run it

Kamino's v2 liquidation takes 25 accounts: 20 declared by the template plus a 5-account `farmAccounts` group:

- withdrawn reserve's collateral farm user state and farm state;
- repaid reserve's debt farm user state and farm state;
- Kamino's Farms program.

For any reserve without a farm, pass the read-only Kamino program ID in both slots.

The Run tabs pass the 19 declared accounts (`kamino`, `tokenProgram`, `instructionsSysvar`, `liquidator`, Kamino's 12 accounts from `obligation` through `withdrawReserveFeeReceiver`, `userSourceLiquidity`, `userDestinationCollateral`, and `userDestinationLiquidity`), the 3 inputs (`liquidityAmount`, `minAcceptableReceived`, `minimumBounty`), and `farmAccounts`.

Before the run, **refresh Kamino in the same transaction**; see [Refreshing Kamino](/examples/protocols/#kamino-refreshes).

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.kaminoLiquidateWithProof }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/kamino_liquidate_with_proof.rs` liquidates a 1 SOL / 70% LTV USDC obligation after a 12% SOL price drop, repaying 10% of the debt and receiving SOL worth more than the repaid USDC.
- **Failures.** Rejects `minimumBounty` 1 lamport above payout (`liquidationPaidTheBounty`), foreign payout owners (`bountyGoesToTheLiquidator`, `seizedCollateralGoesToTheLiquidator`), and unauthorized writable signer accounts in `farmAccounts` (`guardFarmAccounts`).
- **Not tested.** Devnet/mainnet execution, a repaid reserve with a debt farm, the optional health gate, and Token-2022 mints (the template pins `tokenProgram` to SPL Token even though both destination accounts accept both token owners).

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
