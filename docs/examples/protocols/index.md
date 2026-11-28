<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Protocol templates

Twelve flagship `BVM2` templates. Eleven work directly with live Solana protocols (Jupiter, Kamino, Orca, pump.fun, and Pyth), and the twelfth settles a trade against an off-chain Ed25519 quote. Every template reacts to a value that exists only while the transaction executes, such as the exact tokens a swap delivered or the fees a position has accrued.

Thanks to `BVM2`'s 4-byte instruction encoding and whole-buffer `readBytes`/`sliceBytes` inspection, **all {{ facts.protocolExamples }} templates compile between {{ facts.protocolMinBytes }} and {{ facts.protocolMaxBytes }} bytes**. All {{ facts.protocolExamples }} fit inside one legacy `CreateTemplate` transaction when `FeeConfig` is uninitialized (`<= 926 B`); when a fee `treasury` account is attached (`<= 893 B` legacy / `891 B` v0), 11 of 12 fit one-shot and `jupiterOracleCheckedSwap` ({{ facts.protocolSizes.jupiterOracleCheckedSwap }} B) chunks automatically via the upload planner. The source files live in `clients/js/examples/protocols/` and `clients/rust/examples/protocol_templates.rs`.

**Status:** Ballista (`BLSTAm...`) is unaudited, upgradeable, and not deployed to mainnet. These templates are tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against protocol programs and accounts copied from mainnet; see [What has been tested](#what-has-been-tested). Treat them as starting points and verify every offset and IDL against the current protocol before uploading.

| Template | Protocol | `BVM2` Size | Decided during the run |
| --- | --- | ---: | --- |
| [Deposit what a swap produced](/examples/protocols/jupiter-deposit) | Jupiter → Kamino | {{ facts.protocolSizes.jupiterDepositExactOutput }} B | Exact tokens the swap delivered |
| [Swap checked against an oracle](/examples/protocols/jupiter-oracle-swap) | Jupiter + Pyth | {{ facts.protocolSizes.jupiterOracleCheckedSwap }} B | Whether the fill beat Pyth's price less 1% |
| [Sell a whole balance](/examples/protocols/token-sweep) | SPL Token → Jupiter | {{ facts.protocolSizes.tokenSweepIntoSwap }} B | Full token balance to sell and rescaled quote |
| [Allowlisted capped swaps](/examples/protocols/daily-cap) | Jupiter + Merkle allowlist | {{ facts.protocolSizes.jupiterDailyCapSwap }} B | Whether caller and per-swap cap pass the Merkle proof and wSOL debit check |
| [Repay what a swap produced](/examples/protocols/kamino-repay) | Jupiter → Kamino | {{ facts.protocolSizes.kaminoRepaySwapOutput }} B | Exact tokens the swap delivered for repayment |
| [Liquidate with a minimum payout](/examples/protocols/kamino-liquidate) | Kamino | {{ facts.protocolSizes.kaminoLiquidateWithProof }} B | Seized collateral payout delivered to liquidator |
| [Compound collected fees](/examples/protocols/orca-compound) | Orca | {{ facts.protocolSizes.orcaCompoundFees }} B | Fees accrued and whether both exceed dust floor |
| [Harvest positions that earned](/examples/protocols/orca-harvest) | Orca | {{ facts.protocolSizes.orcaHarvestManyPositions }} B | Which positions earned above dust floor |
| [Buy a basket within a budget](/examples/protocols/pump-buy-basket) | pump.fun | {{ facts.protocolSizes.pumpFunBuyBasket }} B | Running lamport cost across each bonding-curve buy |
| [Sell all of a coin above a floor](/examples/protocols/pump-sell-all) | pump.fun | {{ facts.protocolSizes.pumpFunSellAll }} B | Whole token balance and net SOL proceeds |
| [Act only on a fresh price](/examples/protocols/pyth-gate) | Pyth → Jupiter | {{ facts.protocolSizes.pythFreshPriceGate }} B | Whether price is verified, fresh, tight, and in band |
| [Settle at a signed quote](/examples/protocols/signed-quote) | Ed25519 → SPL Token | {{ facts.protocolSizes.signedQuoteSettlement }} B | Whether maker signed this quote for this taker before expiry |

## Key design features

Every protocol template uses the same core safety patterns:

- **Single `routeArgs` input across all 6 Jupiter templates.** Each template accepts Jupiter's raw `routeArgs` byte slice (after the 8-byte `route` discriminator) and reads `platformFeeBps`, `inAmount`, and quote fields in-VM via `readBytes` and `sliceBytes`.
- **Signer-group lockdown (`guardSignerGroup`).** Every template forwarding a dynamic account group (`routeAccounts`, `actionAccounts`, or `farmAccounts`) runs `step.guardSignerGroup`, preventing a route builder from sneaking another writable token account owned by or delegated to the signer into the group.
- **Native 8-byte Anchor discriminators and dual `[SPL Token, Token-2022]` owner pins.** Pyth `PriceUpdateV2`, Orca `Position`, and pump.fun `BondingCurve` accounts pin their 8-byte Anchor discriminator directly in `AccountConstraint`. Token accounts accept both SPL Token and Token-2022 owners natively with zero `unsafeUnpinned` overrides.
- **Zero-rent Merkle allowlist.** `jupiterDailyCapSwap` authorizes `(actor, callerCap)` statelessly via `merkleAllowlist` (`OP_SHA256` + `OP_VERIFY_MERKLE`) with 0 rent per caller.

## What has been tested

- **Byte-identical TypeScript & Rust compilation + on-chain verifier.** CI compiles every template in both TypeScript (`clients/js/src/protocol-examples.test.ts`) and Rust (`clients/rust/tests/protocol_templates.rs`), asserts byte-for-byte identity against `fixtures/protocol-examples.json`, and checks every payload with the on-chain verifier (`common/src/verify.rs`).
- **Semantic inspection.** `clients/js/src/protocol-semantics.test.ts` decodes every compiled template and verifies its pinned programs, instruction discriminators, account order, data offsets, and `CapabilityManifest` flags.
- **Local LiteSVM & Mollusk suites.** The protocol suite (`tests/protocols/`) runs signed transactions in LiteSVM against protocol programs and accounts copied from mainnet at a fixed slot (no network access). The signed-quote template also runs in Mollusk (`tests/ballista/`). See `benches/compute_units.md` for measured VM compute baselines.
- **Account offsets.** An opt-in devnet script (`pnpm test:devnet`, `clients/js/src/devnet-offsets.test.ts`) checks Orca, Pyth, and SPL Token offsets against live devnet accounts.

## Reading offsets from an account

Some templates read a protocol account's data at a fixed byte offset. Nothing at compile time can verify that an external protocol has not shifted its struct layout; a wrong offset silently reads the wrong bytes.

`pnpm test:devnet` reads real Orca, Pyth, and SPL Token accounts on devnet and sanity-checks every offset below (plausible Unix timestamp, exponent in `[-18, 0]`, matching RPC token balance). It needs no keypair or SOL and is opt-in (not run in CI).

Pyth's `PriceUpdateV2` layout depends on its verification level: `Full` takes 1 byte while `Partial` takes 2, shifting every subsequent field by 1 byte. Both Pyth templates read `verification_level` first and require `Full` (`1`). That locks the offsets and guarantees all required guardian signatures are present.

| Layout | Field | Offset |
| --- | --- | ---: |
| Pyth `PriceUpdateV2` (`Full`) | Anchor discriminator (8 B) | 0 |
| | `verification_level` (`u8`) | 40 |
| | `feed_id` (32 bytes) | 41 |
| | `price` (`i64`) | 73 |
| | `conf` (`u64`) | 81 |
| | `exponent` (`i32`) | 89 |
| | `publish_time` (`i64`) | 93 |
| pump.fun `BondingCurve` | Anchor discriminator (8 B) | 0 |
| | `complete` (`bool`) | 48 |
| Orca `Position` | Anchor discriminator (8 B) | 0 |
| | `liquidity` (`u128`) | 72 |
| | `fee_owed_a` (`u64`) | 112 |
| | `fee_owed_b` (`u64`) | 136 |
| SPL Token / Token-2022 account | `mint` (32 bytes) | 0 |
| | `owner` (32 bytes) | 32 |
| | `amount` (`u64`) | 64 |

Pyth, Orca, and pump.fun are Anchor programs: every account starts with an 8-byte discriminator (`sha256("account:<Name>")[0..8]`), and every instruction starts with `sha256("global:<handler>")[0..8]`. The SDK derives these via `anchorAccountDiscriminator` and `anchorDiscriminator` (TypeScript) or `anchor_account_discriminator` and `anchor_discriminator` (Rust). Token-2022 preserves the 165-byte SPL Token base layout for `mint`, `owner`, and `amount`.

::: warning Check before you upload
The LiteSVM tests snapshot mainnet from one slot and cannot tell whether a protocol upgraded afterward. Before uploading any protocol template:

- check every account, instruction argument, and data offset against the protocol's current IDL;
- pin each protocol account's owner, `minDataLength`, and 8-byte Anchor `discriminator` (an owner pin alone is not a type pin; see [pins](/guide/trust-model#pins)).
:::

## Refreshing Kamino {#kamino-refreshes}

Kamino's v2 deposit, repayment, and liquidation instructions require reserves and obligations refreshed in the same slot. None of the templates issue refreshes themselves; place them immediately before the Ballista run in the same transaction:

1. `refresh_reserve` for every reserve the obligation holds (deposits first, then borrows, matching the obligation's order), naming each reserve's Scope price account last and passing the Kamino program ID in unused Pyth/Switchboard slots.
2. `refresh_obligation` with those same reserves in the same order.

`buildKaminoRefreshes` (TypeScript) and `kamino_refreshes` (Rust) build both. `kaminoFarmPair` and `kamino_farm_pair` build the two farm slots in `farmAccounts`, substituting the read-only Kamino program ID when a reserve has no farm.

:::: details The refresh helpers
::: code-group

<<< @/../clients/js/examples/protocols/run/kamino.ts#kamino-refreshes [TypeScript]

<<< @/../clients/rust/examples/protocol_templates_run.rs#kamino-refreshes [Rust]

:::
::::

## TypeScript helpers {#typescript-helpers}

The TypeScript templates and runners import program addresses, account offsets, discriminators, and `splitJupiterRoute` from [`shared.ts`](https://github.com/Jac0xb/ballista/blob/main/clients/js/examples/protocols/shared.ts). Runners bind accounts using `pinned` and `at`:

::: details The run files' bindings

<<< @/../clients/js/examples/protocols/run/programs.ts

:::

## Rust helpers {#rust-helpers}

The Rust templates share program constants, offsets, discriminators, `token_account()` (dual `[TOKEN, TOKEN_2022]` pin), `token_2022_account()`, `balance_of()`, and `check_route_platform_fee()` (which validates `routeArgs` length and caps `platformFeeBps` via `read_bytes`):

::: details The Rust helpers

<<< @/../clients/rust/examples/protocol_templates.rs#helpers

:::

## Running them

Upload a template once (all 12 fit in a single legacy `CreateTemplate` transaction without a fee `treasury`, and 11 of 12 fit one-shot with `treasury` attached). After that, each execution is one `Run` or `RunChecked` instruction. Building a run requires only the declared account names, input names, and any dynamic [account groups](/guide/accounts-and-cpis#account-groups) or batch rows.

- **TypeScript runs** live in `clients/js/examples/protocols/run/` and use `buildKitRunInstruction` to map named bindings into declaration order.
- **Rust templates** live in `clients/rust/examples/protocol_templates.rs` and compile to identical bytes as their TypeScript counterparts.
- **Rust runs** live in `clients/rust/examples/protocol_templates_run.rs` and map named accounts and inputs into declaration order.

## Getting a Jupiter route {#jupiter-routes}

Six templates call Jupiter v6's `route` instruction, taking the route from Jupiter's Swap API:

1. **Quote** with `swapMode=ExactIn` and `instructionVersion=V1` (`ExactOut` returns `exact_out_route`; `V2` returns `route_v2`).
2. **Fetch `/swap-instructions`** with `useSharedAccounts: false` so Jupiter returns `route` rather than `shared_accounts_route`. Keep `swapInstruction.data` and `swapInstruction.accounts`.
3. **Validate and strip the 8-byte discriminator** with `splitJupiterRoute(data).args` (TypeScript) or `RouteQuote::split(data).args` (Rust). Both reject non-`route` payloads and return the whole `routeArgs` byte buffer that every `BVM2` Jupiter template takes as a single input.
4. **Drop the first four accounts** (`tokenProgram`, signer, `sourceAta`, `destinationAta`). All six `BVM2` Jupiter templates pass those four declared accounts themselves; pass the remaining accounts from index 4 onward as the run's account group (`routeAccounts` or `actionAccounts`).
5. **Keep setup, cleanup, and lookup tables.** Place Jupiter's setup instructions before the Ballista run, cleanup instructions after it, and compile the v0 transaction with `addressLookupTableAddresses`.
6. **Set your own compute-unit limit.** Jupiter's `dynamicComputeUnitLimit` sizes only for `route`, not for the Ballista checks around it.
