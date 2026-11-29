<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Sell all of a coin above a floor

<p class="protocol-line">pump.fun</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.pumpFunSellAll }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against pump.fun's bonding-curve program and live curves copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Sells the entire live token balance of a pump.fun coin back to its bonding curve and reverts unless the seller's SOL balance grows by at least `minSolOut` lamports.

A plain `sell` hardcodes the token quantity before signing; if another transfer or buy lands first, it either fails or leaves tokens behind. This template reads the balance live during execution:

1. pins `bondingCurve` to pump.fun's owner, `minDataLength: 49`, and the 8-byte Anchor `BondingCurve` discriminator;
2. requires `sellerTokenAccount` to belong to `seller` (`sellsTheSellersOwnTokens`) and hold `mint` (`holdsTheCurvesCoin`);
3. requires `bondingCurve.complete == false` (`curveNotGraduated`);
4. reads the live balance, requires `balance > 0` (`hasTokensToSell`), snapshots `seller.lamports`, and invokes pump.fun `sell(balance, 0)`;
5. requires `sellerLamportsAfter - sellerLamportsBefore >= minSolOut` (`receivedAtLeastMinSolOut`), checking actual net SOL received after all protocol and creator fees.

It does not guard against **a floor set too low**: `minSolOut` is a run input supplied by the caller.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/pump-fun-sell-all.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#pump-sell-all [Rust · Template]

<<< @/../clients/js/examples/protocols/run/pump-sell-all.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#pump-sell-all [Rust · Run]

:::

The Rust template uses `token_2022_account()` and `balance_of()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Pass the 16 declared accounts (`pumpProgram`, `global`, `feeRecipient`, `mint`, `bondingCurve`, `curveTokenAccount`, `sellerTokenAccount`, `seller`, `systemProgram`, `creatorVault`, `tokenProgram`, `eventAuthority`, `feeConfig`, `feeProgram`, `bondingCurveV2`, `buybackFeeRecipient`) and the input `minSolOut`.

:::: details Deriving pump.fun's accounts
::: code-group

<<< @/../clients/js/examples/protocols/run/pump-fun.ts#pump-accounts [TypeScript]

<<< @/../clients/rust/examples/protocol_templates_run.rs#pump-accounts [Rust]

:::
::::

The transaction fits without a lookup table (~707 bytes) inside the default 200,000 CU limit. Like [Buy a basket](/examples/protocols/pump-buy-basket), it pins Token-2022 (`create_v2` coins) and calls `sell` for SOL-paired curves.

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.pumpFunSellAll }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/pump_fun_sell_all.rs` tests ordinary and mayhem-mode curves, mid-flight balance growth (selling 100% of a doubled balance), exact `minSolOut` floor vs 1-lamport-over rollback (`receivedAtLeastMinSolOut`), graduated curves (`curveNotGraduated`), empty accounts (`hasTokensToSell`), wrong mint (`holdsTheCurvesCoin`), and delegated stranger accounts (`sellsTheSellersOwnTokens`).

::: warning Check before you upload
pump.fun updates its instruction accounts frequently (e.g., its April 2026 upgrade added `bondingCurveV2` and `buybackFeeRecipient`). Verify accounts against pump.fun's current IDL before uploading.
:::

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
