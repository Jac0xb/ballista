<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Act only on a fresh price

<p class="protocol-line">Pyth · Jupiter</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.pythFreshPriceGate }} bytes** (uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Jupiter, Meteora, and Pyth programs and accounts copied from mainnet. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Reads a Pyth `PriceUpdateV2` account during execution and runs a Jupiter swap only if the price is verified, fresh, tight, and inside your band.

Unlike a plain transaction, which checks prices only off chain before signing, this template enforces every oracle check atomically right before calling Jupiter:

- `priceUpdate` pins Pyth Receiver as owner, `minDataLength: 134`, and the 8-byte Anchor `PriceUpdateV2` discriminator;
- `verification_level` is `Full` (`priceIsFullyVerified`), locking all field offsets (see [reading offsets](/examples/protocols/#reading-offsets-from-an-account));
- `feed_id` matches `feedId` (`priceIsTheExpectedFeed`);
- `exponent` (`i32`) matches `exponent` (`priceExponentIsExpected`);
- `clockUnixTimestamp − publish_time <= maximumAge` (`priceIsFresh`);
- `confidence <= maximumConfidence` (`publishersAgree`);
- `floorPrice <= price <= ceilingPrice` (`priceAboveFloor`, `priceBelowCeiling`);
- `routeArgs` is well-formed (`routeArgsWellFormed`) and its tail `platformFeeBps` is at most `MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`);
- `step.guardSignerGroup` locks down `actionAccounts` allowing only `[sourceAta, destinationAta]` (`guardActionAccounts`), blocking any route from draining another writable account of `actor`.

Pyth publishes `price × 10^exponent`. Supply `floorPrice`, `ceilingPrice`, and `maximumConfidence` as raw integers at `exponent` (for SOL/USD at exponent `−8`, `$100` is `10_000_000_000`). Checking `exponent` directly prevents a silent power-of-ten shift if a feed changes precision.

It does not guard against:

- **Swap fill quality or recipient ownership.** This template gates execution on the oracle rather than checking post-swap balances. Use [Swap checked against an oracle](/examples/protocols/jupiter-oracle-swap) to bind the fill directly to Pyth's valuation, or attach a [Lighthouse post-condition trailer](/guide/template-lifecycle#post-condition-trailers).
- **The run builder.** The feed, exponent, age, confidence, and band are run inputs, so they protect the builder from price movement between signing and landing rather than constraining an untrusted builder.
- **Price choice within `maximumAge`.** Whoever posts the price update can submit any Pyth attestation inside that age window.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/pyth-fresh-price-gate.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#pyth-gate [Rust · Template]

<<< @/../clients/js/examples/protocols/run/pyth-gate.ts [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#pyth-gate [Rust · Run]

:::

The Rust template uses `check_route_platform_fee()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Jupiter's `route` starts with four accounts: `tokenProgram`, `actor`, `sourceAta`, and `destinationAta`. In `BVM2`, the template passes all four itself; pass the remaining accounts from index 4 onward in `actionAccounts`.

The Run tabs pass:

- **6 declared accounts:** `priceUpdate`, `actionProgram` (Jupiter v6), `tokenProgram`, `actor`, `sourceAta`, and `destinationAta`.
- **7 inputs:** `feedId` (`pubkey`), `exponent` (`i32`), `maximumAge` (`i64`), `maximumConfidence` (`u64`), `floorPrice` (`i64`), `ceilingPrice` (`i64`), and `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`).
- **1 account group:** `actionAccounts`.

`priceUpdate` must be a `Full`-verified `PriceUpdateV2` account, such as Pyth's SOL/USD push-oracle account (`7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE`, feed ID `ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d`) or a pull update posted earlier in the transaction. See [Getting a Jupiter route](/examples/protocols/#jupiter-routes).

## What has been tested

- **Byte size & verification.** Compiles to **{{ facts.protocolSizes.pythFreshPriceGate }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/pyth_fresh_price_gate.rs` gates a 1 SOL → USDC Jupiter/Meteora swap on Pyth's SOL/USD feed. Boundary values (`age == maximumAge`, `price == floorPrice`, `price == ceilingPrice`) pass.
- **Failures.** Rejects stale prices (`priceIsFresh`), out-of-band prices (`priceAboveFloor` / `priceBelowCeiling`), wrong feed IDs (`priceIsTheExpectedFeed`), mismatched exponents (`priceExponentIsExpected`), nonzero platform fees (`platformFeeWithinCap`), and unauthorized writable signer accounts in `actionAccounts` (`guardActionAccounts`).
- An opt-in devnet test verifies the Pyth offsets against live accounts.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
