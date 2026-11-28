# Buy a basket within a budget

<p class="protocol-line">pump.fun</p>

**Status:** Pre-release `BVM2` build (devnet/localnet only, unaudited). Compiles to **661 bytes** (down from 717 B in `BVM1`—uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against pump.fun's bonding-curve program and three live curves copied from mainnet.

**Reference cost (`BVM1` LiteSVM baseline):** Ballista took 13,226 of 255,496 [compute units](/reference/glossary#compute-units) on a 3-coin basket; pump.fun took the rest. Ballista charges no fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Buys up to 7 pump.fun coins across bonding curves in one atomic transaction, tracking the buyer's actual lamport spend across rows and reverting the entire basket if the running total exceeds `budget`.

pump.fun's `buy` caps each individual coin via `max_sol_cost`, but nothing in a plain transaction bounds the combined spend across volatile curves. For each row in the batch, this template:

1. checks `bondingCurve` against pump.fun's owner, `minDataLength: 49`, and the 8-byte Anchor `BondingCurve` discriminator;
2. requires `buyerTokenAccount` to belong to `buyer` (`tokensGoToTheBuyer`), since pump.fun checks only its mint;
3. requires `bondingCurve.complete == false` (`curveNotGraduated`) before calling pump.fun;
4. snapshots `buyer.lamports`, executes `buy(amount, maxSolCost, trackVolume=true)`, adds the actual drop (price + protocol/creator fees + any volume-accumulator rent) into the carried variable `spent`, and requires `spent <= budget` (`withinBudget`).

Any failure reverts the entire basket, so a landed transaction holds every requested coin within budget.

It does not guard against **another set of coins**: the run builder chooses the row accounts and per-row amounts.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/pump-fun-buy-basket.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#pump-buy-basket [Rust · Template]

<<< @/../clients/js/examples/protocols/run/pump-buy-basket.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#pump-buy-basket [Rust · Run]

:::

`complete` sits at offset 48 of `BondingCurve` (after the 8-byte Anchor discriminator and five `u64`s). The Rust template uses `token_2022_account()` and shared constants from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

The coins form a [batch](/guide/batching) of 1 to 7 rows. Pass 11 declared accounts (`pumpProgram`, `global`, `buyer`, `systemProgram`, `tokenProgram`, `eventAuthority`, `globalVolumeAccumulator`, `userVolumeAccumulator`, `feeConfig`, `feeProgram`, `buybackFeeRecipient`), then 7 accounts per row (`mint`, `bondingCurve`, `curveTokenAccount`, `buyerTokenAccount`, `creatorVault`, `bondingCurveV2`, `feeRecipient`), the global `budget` input, and each row's `(amount, maxSolCost)`.

:::: details Deriving pump.fun's accounts
::: code-group

<<< @/../clients/js/examples/protocols/run/pump-fun.ts#pump-accounts [TypeScript]

<<< @/../clients/rust/examples/protocol_templates_run.rs#pump-accounts [Rust]

:::
::::

Practical scaling limits per transaction:

- **Compute:** each buy costs ~75,000 CU in pump.fun, so baskets above 2 coins need a higher compute-unit limit.
- **Transaction size:** 2 coins fit without lookup tables; 4 fit with shared accounts in a lookup table; all 7 fit when per-coin accounts are also in lookup tables.
- **Instruction trace:** each buy triggers 8 inner calls, so 7 coins use 60 of Solana's 64-instruction trace ceiling.

This template pins Token-2022 (`create_v2` coins) and calls `buy` (SOL-paired curves). Note that `BVM2` doubled `MAX_BATCH_STRIDE` from 8 to **16**, so adapting a basket to `buy_v2` (which takes ~10 accounts per coin) is now well within the batch-stride limit.

## What has been tested

- **Byte size & verification.** Compiles to **661 bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/pump_fun_buy_basket.rs` tests 2-, 3- (including mayhem mode), and 7-coin baskets, exact-budget boundary vs 1-lamport-over rollback (`withinBudget`), graduated-curve rejection (`curveNotGraduated`), stranger token account rejection (`tokensGoToTheBuyer`), wrong mint (`ConstraintTokenMint`), and `maxSolCost` overrun (`TooMuchSolRequired`).

::: warning Check before you upload
pump.fun updates its instruction accounts frequently (e.g., its April 2026 upgrade added `bondingCurveV2` and `buybackFeeRecipient`). Verify accounts against pump.fun's current IDL before uploading.
:::

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
