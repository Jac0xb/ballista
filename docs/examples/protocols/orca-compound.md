<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Compound collected fees

<p class="protocol-line">Orca</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.orcaCompoundFees }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Orca's Whirlpools program and a SOL/USDC pool copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Collects accrued fees from an Orca Whirlpools position and reinvests them as liquidity in one atomic transaction.

Accrued fees keep changing with trades until the transaction lands. Because whoever holds the position NFT owns the position, the template pins `position` with Orca's owner, `minDataLength: 216`, and the 8-byte Anchor `Position` discriminator, and pins `positionTokenAccount`, `tokenOwnerAccountA`, and `tokenOwnerAccountB` to `[SPL Token, Token-2022]`, with zero `unsafeUnpinned` overrides needed in `BVM2`:

1. verifies `tokenOwnerAccountA` and `tokenOwnerAccountB` both belong to the position NFT holder (`feesGoToThePositionHolder`), preventing a run builder or delegate from redirecting fees;
2. calls `update_fees_and_rewards` only when `position.liquidity > 0` (Whirlpools rejects updating an empty position);
3. reads fresh `fee_owed_a` and `fee_owed_b`;
4. calls `collect_fees` if either fee exceeds `dustFloor`;
5. calls `increase_liquidity_by_token_amounts_v2` if `position.liquidity > 0` and both fees exceed `dustFloor`, using the accrued fees as token limits so Whirlpools reinvests the maximum possible liquidity at the live pool price.

While the pool price is inside the position's tick range, adding liquidity requires both tokens, so one-sided fees are collected without reinvesting, and emptied positions are collected without refilling.

::: warning Don't use a `dustFloor` of 0
A tiny fee above 0 can still buy zero liquidity, causing Whirlpools to revert with `LiquidityZero` (6012) and roll back the collection too. Use a practical floor (such as a few thousand base units) appropriate for both pool tokens.
:::

## Template

::: code-group

<<< @/../clients/js/examples/protocols/orca-compound-fees.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#orca-compound [Rust · Template]

<<< @/../clients/js/examples/protocols/run/orca-compound.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#orca-compound [Rust · Run]

:::

Account offsets come from Orca's `Position` layout and SPL Token / Token-2022; see [reading offsets](/examples/protocols/#reading-offsets-from-an-account). The Rust template uses `token_account()` and shared constants from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

The Run tabs pass 15 declared accounts (`whirlpoolProgram`, `tokenProgram`, `memoProgram`, `positionAuthority`, `whirlpool`, `position`, `positionTokenAccount`, `tokenMintA`, `tokenMintB`, `tokenOwnerAccountA`, `tokenOwnerAccountB`, `tokenVaultA`, `tokenVaultB`, `tickArrayLower`, `tickArrayUpper`) and 3 inputs (`dustFloor`, `minSqrtPrice`, `maxSqrtPrice`). There is no account group.

- `memoProgram` is SPL Memo (required by Whirlpools v2 instructions).
- `minSqrtPrice` and `maxSqrtPrice` are Q64.64 `u128` slippage bounds (computed with Orca's `get_sqrt_price_slippage_bounds`); prices outside those bounds revert with `PriceSlippageOutOfBounds` (6069).
- `positionAuthority` can be the NFT holder or an SPL delegate approved on `positionTokenAccount` and both fee accounts.

::: warning Approving a keeper hands it the position
SPL Token delegation is not scoped to this template. Outside Ballista, a delegate can call Whirlpools directly or transfer the position NFT. Only delegate to a keeper you trust, and cap approvals on fee accounts.
:::

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.orcaCompoundFees }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts` (zero unpinned reads).
- **In LiteSVM.** `tests/protocols/tests/orca_compound_fees.rs` exercises two-sided compounding, one-sided collection, empty-liquidity skips, `dustFloor` boundaries, delegate execution, out-of-bounds slippage rollback (`PriceSlippageOutOfBounds`), `LiquidityZero`, and stranger fee-account rejection (`feesGoToThePositionHolder`).
- Account order and flags match Orca's Rust client (`tests/protocols/tests/orca_cpis.rs`), and an opt-in devnet test checks Orca offsets against live accounts.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
