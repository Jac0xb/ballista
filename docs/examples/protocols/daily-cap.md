<script setup>
import { data as facts } from '../../.vitepress/theme/facts.data';
</script>

# Allowlisted capped swaps

<p class="protocol-line">Jupiter · Stateless Merkle Allowlist</p>

**Status:** Pre-release `BVM2` build (unaudited, upgradeable, not on mainnet). Compiles to **{{ facts.protocolSizes.jupiterDailyCapSwap }} bytes** (uploads in one transaction) and is verified by the on-chain verifier, semantic suite, and TypeScript/Rust byte-identity tests; protocol LiteSVM tests run locally against mainnet snapshots. Execution carries 0 protocol fee; see [what it costs](/guide/why-ballista#cost).

**Rent:** **0 lamports** per caller. Authorization uses a stateless SHA-256 Merkle allowlist (`OP_SHA256` + `OP_VERIFY_MERKLE`).

## What it does

Sells wrapped SOL (wSOL) through Jupiter while enforcing a per-caller swap cap committed in an immutable 32-byte Merkle root (`ALLOWLIST_ROOT`), bounded by a hard global ceiling (`MAX_SWAP_CAP = 1.728 SOL` per swap).

Instead of opening a rent-bearing per-caller account on chain, the template author builds an off-chain sorted-pair SHA-256 Merkle tree whose leaves hash `BVM2CAP1 || actor_pubkey || caller_cap_u64` and embeds the 32-byte root as a constant. At run time, each authorized caller submits their `callerCap` and 32-byte-per-level `allowlistProof` (up to 8 levels / 256 callers by default, easily raised up to 16 levels / 65,536 callers).

The template verifies every check before calling Jupiter, then audits the actual wSOL balance drop afterward:

1. **wSOL source & ownership:** requires `sourceAta` to hold wrapped SOL (`spendsWrappedSol`) and belong to the signing `actor` (`sourceBelongsToTheCaller`). `sourceAta` accepts either SPL Token or Token-2022 via a 2-owner pin.
2. **Stateless Merkle membership:** hashes `(ALLOWLIST_LEAF_DOMAIN, actor, callerCap)` and verifies `allowlistProof` against `ALLOWLIST_ROOT` via `merkleAllowlist` (`callerInAllowlist`). Zero on-chain storage, zero rent.
3. **In-VM `routeArgs` inspection:** measures `routeArgs`, requires at least the 23-byte minimum Jupiter `route` length (`routeArgsWellFormed`), reads `platformFeeBps` from the last byte and caps it at `MAX_PLATFORM_FEE_BPS` (`0`, `platformFeeWithinCap`), and reads `inAmount` from the 19-byte tail (`readInAmount`).
4. **Per-swap cap enforcement:** requires `inAmount <= min(callerCap, MAX_SWAP_CAP)` (`withinSwapCap`).
5. **Signer-group lockdown:** runs `step.guardSignerGroup` on `actionAccounts` allowing only `[sourceAta, destinationAta]` (`guardActionAccounts`), blocking any route from smuggling another writable account owned by or delegated to `actor`.
6. **Exact debit verification:** snapshots `sourceAta`'s balance before calling `route`, then requires `sourceBefore - inAmount == sourceAfter` (`soldWhatTheCapCharged`) so a route cannot claim a tiny `inAmount` while spending elsewhere.

It does not guard against:

- **Multiple consecutive swaps.** Because this stateless template keeps zero on-chain state, `callerCap` bounds each individual swap transaction rather than cumulative 24-hour volume. When you need rolling multi-transaction budgets enforced on chain, use a Ballista [`PolicyVault`](/guide/policy-vaults) with `grantDailyLimit` (see the [AI agent payment vault](/examples/policy-vaults#ai-agent-payment-vault), which tracks rolling 24-hour spend inside 16 bytes of `grant.state`).
- **Swaps outside this template.** A direct-run template holds no custody over `actor`. Use a [`PolicyVault`](/guide/policy-vaults) when you want funds isolated behind the policy.

## Template

::: code-group

<<< @/../clients/js/examples/protocols/jupiter-daily-cap-swap.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#jupiter-daily-cap [Rust · Template]

<<< @/../clients/js/examples/protocols/run/jupiter-daily-cap.ts [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#jupiter-daily-cap [Rust · Run]

:::

The Rust template uses `token_account()`, `balance_of()`, and `check_route_platform_fee()` from the [shared Rust helpers](/examples/protocols/#rust-helpers).

## Run it

Jupiter's `route` starts with four fixed accounts: `tokenProgram`, signer (`actor`), `sourceAta`, and `destinationAta`. The template passes all four itself; pass the rest of Jupiter's route accounts (from index 4 onward) in `actionAccounts`.

The Run tabs pass:

- **5 declared accounts:** `actionProgram` (Jupiter v6), `tokenProgram`, `actor` (signer, writable), `sourceAta` (actor's wSOL account), and `destinationAta`.
- **3 inputs:** `routeArgs` (`splitJupiterRoute(routeData).args` / `RouteQuote::split(route_data).args`), `callerCap` (`u64`), and `allowlistProof` (concatenated 32-byte sibling hashes, 0–256 bytes).
- **1 account group:** `actionAccounts`.

Use `hashMerkleLeaf` and `buildMerkleTree(leaves)` from `@jac0xb/ballista` (calling `tree.proofFor(index)` for each caller's proof) to build the root and proofs off chain; see [Stateless Merkle allowlists](/guide/guardrails#merkle-allowlists). [Getting a Jupiter route](/examples/protocols/#jupiter-routes) explains how to request a `route` instruction from Jupiter's Swap API.

## What has been tested

- **Compile, verify, and byte identity.** Compiles to **{{ facts.protocolSizes.jupiterDailyCapSwap }} bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`), passes `common/src/verify.rs` and `protocol-semantics.test.ts` (confirming `ALLOWLIST_ROOT`, `guardSignerGroup`, `readBytes` tail offsets, and pinned Jupiter v6 CPI), and uploads in one transaction.
- **In-VM enforcement.** Rejects non-wSOL sources (`spendsWrappedSol`), foreign source owners (`sourceBelongsToTheCaller`), forged proofs or inflated `callerCap` values (`callerInAllowlist`), nonzero platform fees (`platformFeeWithinCap`), amounts above `min(callerCap, MAX_SWAP_CAP)` (`withinSwapCap`), unauthorized writable signer accounts in `actionAccounts` (`guardActionAccounts`), and routes that debit an unexpected amount (`soldWhatTheCapCharged`).

[All protocol templates](/examples/protocols/) · [Stateless Merkle allowlists](/guide/guardrails#merkle-allowlists) · [What has been tested](/examples/protocols/#what-has-been-tested)
