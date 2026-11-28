# Sell a whole balance

<p class="protocol-line">Jupiter · SPL Token</p>

**Status:** Pre-release `BVM2` build (devnet/localnet only, unaudited). Compiles to **548 bytes** (down from 932 B in `BVM1`—uploads in one transaction). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against Jupiter and Raydium programs and accounts copied from mainnet.

**Reference cost (`BVM1` LiteSVM baseline):** Ballista took 7,375 of 71,563 [compute units](/reference/glossary#compute-units); protocols took the rest. Ballista charges no fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Sells the entire live balance of a token account through Jupiter, whatever that balance turns out to be when the transaction lands. Common sources include fee vaults, airdrop claims, vesting withdrawals, or leftovers from earlier trades. A plain Jupiter route hardcodes `in_amount` before signing, so a lower balance reverts and a higher balance leaves dust behind.

In `BVM2`, the caller passes Jupiter's complete `routeArgs` as a single byte input. The template parses the 19-byte tail in-VM via `readBytes`, slices out the variable-length `routePlan` via `sliceBytes`, and reassembles `route` with the live balance:

- requires `seller` to own both `sourceAta` and `destinationAta` (`sweepsTheSellersOwnBalance`, `proceedsGoToTheSeller`), both pinned to `[SPL Token, Token-2022]`;
- reads `available` from `sourceAta` and requires `available > dustFloor` (`worthSelling`);
- validates `routeArgs` length (`routeArgsWellFormed`), extracts `quotedInAmount`, `quotedOutAmount`, `slippageBps`, and `platformFeeBps` from the tail, and requires `platformFeeBps <= MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`);
- scales the quote proportionally to the live balance (`quotedOut = quotedOutAmount × available / quotedInAmount`, `rescaleQuoteToBalance`);
- runs `step.guardSignerGroup` on `routeAccounts` allowing only `[sourceAta, destinationAta]` (`guardRouteAccounts`) so the route cannot drain any other writable account of `seller`;
- invokes Jupiter `route` with `[JUPITER_ROUTE, sliceBytes(routeArgs, 0, planLen), available, quotedOut, slippageBps, platformFeeBps]`;
- requires actual proceeds to beat `quotedOut × (10_000 − slippageBps) / 10_000` (`saleMetTheQuote`) and remaining source balance to stay at or below `dustFloor` (`nothingMeaningfulLeftBehind`).

It protects against market movement after quoting and unauthorized account drains. It does not guard against:

- **A bad quote.** Whoever builds the run supplies `routeArgs`, which embeds `quotedInAmount`, `quotedOutAmount`, and `slippageBps`.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/token-sweep-into-swap.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#token-sweep [Rust · Template]

<<< @/../clients/js/examples/protocols/run/token-sweep.ts [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#token-sweep [Rust · Run]

:::

The Rust template uses `token_account()` and `balance_of()` from the [shared helpers](/examples/protocols/#rust-helpers).

Jupiter's `route_plan` allocates input across legs by percentage, so one plan can sell more or less than it was quoted for. Above the quoted size, price impact must still stay within `slippageBps` and the pool accounts' tick/bin coverage, so quote near the expected balance. Both token accounts accept SPL Token or Token-2022 ownership via a 2-owner pin, while `tokenProgram` itself is pinned to SPL Token (change `tokenProgram` if sweeping a Token-2022 mint).

## Run it

Jupiter's `route` starts with `tokenProgram`, `seller`, `sourceAta`, and `destinationAta`. The template passes those four itself; pass the remaining accounts from index 4 onward as `routeAccounts`.

The Run tabs pass:

- **5 declared accounts:** `jupiter`, `tokenProgram`, `seller`, `sourceAta`, and `destinationAta`.
- **2 inputs:** `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`) and `dustFloor` (`u64`).
- **1 account group:** `routeAccounts`.

See [Getting a Jupiter route](/examples/protocols/#jupiter-routes) for fetching a `route` instruction from Jupiter's Swap API.

## What has been tested

- **Byte size & verification.** Compiles to **548 bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`, down 41.2% from `BVM1`'s 932 B), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM.** `tests/protocols/tests/token_sweep.rs` sells USDC for SOL through Jupiter and Raydium. With a route quoted for 150 USDC, live balances 3% over, 3% under, and 10× higher each swept completely and cleared the rescaled slippage floor.
- **Failures.** Rejects balances at or below `dustFloor` (`worthSelling`), foreign source/destination owners (`sweepsTheSellersOwnBalance`, `proceedsGoToTheSeller`), routes diverting output elsewhere (`saleMetTheQuote`), extreme price impact (inside Raydium), nonzero platform fees (`platformFeeWithinCap`), and unauthorized writable signer accounts in `routeAccounts` (`guardRouteAccounts`).

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
