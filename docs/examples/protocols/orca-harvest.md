# Harvest positions that earned

<p class="protocol-line">Orca</p>

**Status:** Pre-release `BVM2` build (devnet/localnet only, unaudited). Compiles to **526 bytes** (smallest flagship template—uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Orca's Whirlpools program and a SOL/USDC pool copied from mainnet.

**Reference cost (`BVM1` LiteSVM baseline):** Ballista took 14,587 of 60,880 [compute units](/reference/glossary#compute-units) on a 4-row harvest; Whirlpools took the rest. Ballista charges no fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Harvests fees from up to 12 Orca Whirlpools positions in one transaction (same pool and holder), skipping any position whose fees are at or below `dustFloor`.

In `BVM2`, every batch row's `position` account pins Orca as owner, `minDataLength: 216`, and the 8-byte Anchor `Position` discriminator, while `positionTokenAccount`, `tokenOwnerAccountA`, and `tokenOwnerAccountB` use 2-owner `[SPL Token, Token-2022]` pins (supporting Token-2022 position NFTs with zero `unsafeUnpinned` overrides).

The template reads the owners of `tokenOwnerAccountA` and `tokenOwnerAccountB` once, then for each row:

1. requires the row's position NFT holder to match both fee-account owners (`positionBelongsToTheFeeOwner`);
2. calls `update_fees_and_rewards` only if `position.liquidity > 0` (`updateIfLiquid`);
3. calls `collect_fees` only if `fee_owed_a > dustFloor || fee_owed_b > dustFloor` (`collectIfWorthIt`).

Skipping `collect_fees` on dust positions saves roughly 13,300 CU per row. A row that fails unconditionally—wrong signer (`MissingOrInvalidDelegate`, 6019), wrong pool (`ConstraintHasOne`, 2001), or another holder (`positionBelongsToTheFeeOwner`)—reverts the entire batch, so omit invalid rows before submitting.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/orca-harvest-many-positions.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#orca-harvest [Rust · Template]

<<< @/../clients/js/examples/protocols/run-orca-harvest.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#orca-harvest [Rust · Run]

:::

Offsets come from Orca's `Position` layout and SPL Token / Token-2022; see [reading offsets](/examples/protocols/#reading-offsets-from-an-account). The Rust template uses `token_account()` and constants from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

The positions form a [batch](/guide/batching) of 1 to 12 rows (the row count is inferred from the trailing accounts). Pass the 8 declared accounts (`whirlpoolProgram`, `tokenProgram`, `positionAuthority`, `whirlpool`, `tokenOwnerAccountA`, `tokenOwnerAccountB`, `tokenVaultA`, `tokenVaultB`), then 4 accounts per row (`position`, `positionTokenAccount`, `tickArrayLower`, `tickArrayUpper`), and the input `dustFloor`.

- `getOrcaTickArrayAddress` in the TypeScript runner derives the tick-array PDA for each tick bound.
- `positionAuthority` may be the holder or an SPL delegate approved on each `positionTokenAccount` (no approval on fee accounts is needed because harvesting never spends from them).
- Budget roughly 24,000–27,000 CU per collecting row: in `BVM2` LiteSVM tests, **7 earning rows** land within Solana's default 200,000 CU limit, while 10 rows take 268,628 CU (raise the compute limit above 200,000 CU for 8+ earning rows) and add an address lookup table when harvesting more than ~10 rows.

::: warning Approving a keeper hands it the positions
SPL Token delegation is not scoped to this template. Outside Ballista, a delegate can call `collect_fees` to its own accounts or transfer the position NFT. Only delegate to a trusted keeper.
:::

Whirlpools numbers custom errors from 6000 just like Ballista; inspect the transaction logs with `explainRunError` / `describeFailure` to see which program failed (see [which program failed](/guide/errors-and-events#which-program-failed)).

## What has been tested

- **Byte size & verification.** Compiles to **526 bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts` (zero unpinned reads).
- **In LiteSVM.** `tests/protocols/tests/orca_harvest_many_positions.rs` tests mixed rows (both fees, one-sided Token-2022 NFT position, out-of-range, zero liquidity), `dustFloor` boundaries, delegate harvesting, 8-row default-CU fit and 10-row transaction-size limits, plus error attribution between Whirlpools and Ballista.
- Account order and flags match Orca's Rust client (`tests/protocols/tests/orca_cpis.rs`), and an opt-in devnet test verifies offsets against live accounts.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
