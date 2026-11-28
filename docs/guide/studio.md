# Ballista Studio

**Ballista Studio** (`studio/`) is a zero-dependency visual workbench for `BVM2` + Lighthouse v2 + Policy Vaults, styled in the Ballista Field Manual theme (drafting-paper light default with a warm-black dark toggle). It runs completely offline in any browser and gives developers, auditors, and multisig signers five tools in one screen:

1. **Linear-Spine `Flow` canvas (default) + 1-click `Flow | Stack` toggle** — the default `Flow` view orders execution along a clean vertical spine with step-number badges (`1`, `1a`, `2`, ...) and softly muted side dataflow connectors that highlight in vermilion on hover or selection. Clicking **`Flow | Stack`** in the toolbar (or opening `?view=stack`) switches to a wire-free vertical Scratch-style Structured Block Stack with indented `THEN` / `ELSE` / `LOOP` rails, clickable color-coded inline reporter pills, drag-and-drop palette insertion, and hover reorder/duplicate/delete controls.
2. **Full Phase 2 block palette & 4-way round-trip engine** — edits convert deterministically across `StudioGraph` ⇄ `BVM2` bytecode ⇄ decompiled `StudioGraph` ⇄ `@jac0xb/ballista` TypeScript SDK code (including `buildRunAsGrantInstruction`), supporting all **42 opcodes** including `Invoke Vault Signed`, `Read Bound Param`, `Read Grant State`, `Write Grant State`, `Grant Meta`, `Dutch Bounty`, and `vaultSigner` account/CPI flag chips.
3. **Action-First Natural Language signing preview** — synthesizes a single plain-English summary directly from decoded `BVM2` instructions, CPI payloads, guards, loops, branches, and symbolic register expressions (working identically on graphs and bare pasted bytecode). Compact metadata pills (`200 B · RunInline`, `max 2,440 CU`, `VAULT ELIGIBLE`) sit *below* the summary so signers read what moves funds first.
4. **Paste-and-decode inspector (Templates + `GrantAccount` hex)** — Tab 2 Decode accepts raw `BVM2` bytecode, full 128-byte-header `TemplateAccount`s, or 200..=328-byte **`GrantAccount`** hex/base64 (with a one-click **`Load Sample Grant Hex`** button) to verify all 7 strict invariants and decode owner, delegate, `bound_params_hash`, schedule, quota, flags, and inline `state`. Bare bytecode without a 128-byte template header reports mutability as **`Unknown (bare bytecode)`** (`CAUTION`) until `CAP_IMMUTABLE` is verified on chain.
5. **16-template interactive library** — covers Starter Examples, Policy Vaults & Intents, Advanced DeFi, and a Security Demo, with `VAULT ELIGIBLE` scorecard pills and Squads v4 readiness verdicts (`READY` / `CAUTION` / `UNSAFE`).

## Open or build Ballista Studio

Studio ships as a self-contained static bundle (`studio/dist/index.html`, IIFE script, relative asset paths) with zero runtime dependencies — SHA-256 and Base58 run synchronously in pure TypeScript.

```bash
# Build the production static bundle (outputs studio/dist/index.html + assets/studio.{js,css})
node studio/build.mjs

# Open directly from disk (works via file://)
open studio/dist/index.html

# Or serve locally over HTTP
python3 -m http.server -d studio/dist 4173
# -> http://localhost:4173
```

Deep-link any library template, view mode, and theme directly via URL query parameters — for example `?template=vault-ai-payment-agent&view=stack&theme=light` or `?template=squads-guarded-swap&view=flow&theme=dark`.

To verify Studio's typecheck and differential test suite (**`126/126` Vitest tests** across 5 test files — verifying all 16 templates compile, pass 4-way fixpoint round-trips, pass generated SDK `tsc --noEmit` + live execution, and match `clients/js` byte-for-byte across Phase 1 and all 3 Phase 2 flagship examples):

```bash
./clients/js/node_modules/.bin/tsc --noEmit -p studio/tsconfig.json
./clients/js/node_modules/.bin/vitest run --config studio/vitest.config.ts
```

## Built-in 16-template library

Studio opens directly to **`starter-top-up`** (*Top Up Account to Target* — `200 B` `RunInline`) and organizes **16 interactive templates** across four sections: **6 Starter Examples**, **3 Policy Vaults & Intents**, **6 Advanced DeFi**, and **1 Security Demo**. All **15 official templates** pin every program and account read, guard forwarded groups, and earn a clean **`READY`** Squads v4 verdict (`0` critical / `0` high / `0` medium warnings); all 3 vault templates also earn **`CAP_VAULT_ELIGIBLE`**.

| Section | Template | Size | Upload / run mode | Static WC-CU | `cap_flags` | Squads readiness |
| --- | --- | ---: | --- | ---: | --- | --- |
| Starter Examples | `starter-sol-transfer` | **172 B** | **RunInline** | 2,250 | `0x00021b7f` | **READY** |
| Starter Examples | `starter-top-up` *(default)* | **200 B** | **RunInline** | 2,440 | `0x00021b7f` | **READY** |
| Starter Examples | `starter-checked-transfer` | 255 B | 1-tx Create | 2,610 | `0x00021b7b` | **READY** |
| Starter Examples | `starter-batch-payout` | **176 B** | 1-tx Create / RunInline | 26,340 | `0x00421b7f` | **READY** |
| Starter Examples | `merkle-allowlist-inline` | **246 B** | **RunInline** | 5,614 | `0x00021b7f` | **READY** |
| Starter Examples | `squads-guarded-swap` *(+23 B trailer)* | 368 B | 1-tx Create | 8,070 | `0x00821a7f` | **READY** |
| Policy Vaults & Intents | `vault-ai-payment-agent` | **296 B** | 1-tx Create (`RunAsGrant`) | 3,430 | `0x03181bdf` | **READY · VAULT ELIGIBLE** |
| Policy Vaults & Intents | `vault-deferred-squads-swap` *(+23 B trailer)* | 636 B | 1-tx Create (`RunAsGrant`) | 10,560 | `0x03881adb` | **READY · VAULT ELIGIBLE** |
| Policy Vaults & Intents | `vault-pyth-stop-loss-intent` | 673 B | 1-tx Create (`RunAsGrant`) | 8,530 | `0x071a1b5b` | **READY · VAULT ELIGIBLE** |
| Advanced DeFi | `jupiter-oracle-swap` | 512 B | 1-tx Create | 8,730 | `0x008b0a1f` | **READY** |
| Advanced DeFi | `jupiter-kamino-deposit` | 660 B | 1-tx Create | 10,160 | `0x00830a3b` | **READY** |
| Advanced DeFi | `orca-compound-fees` | 623 B | 1-tx Create | 5,260 | `0x00121b7b` | **READY** |
| Advanced DeFi | `signed-quote-rfq` | 801 B | 1-tx Create | 8,320 | `0x000e1b5b` | **READY** |
| Advanced DeFi | `token-sweep-swap` | 487 B | 1-tx Create | 23,730 | `0x00c30a3b` | **READY** |
| Advanced DeFi | `pump-fun-buy-basket` | 480 B | 1-tx Create | 13,090 | `0x00421b7f` | **READY** |
| Security Demo | `unsafe-red-flag-demo` | 221 B | RunInline | 2,540 | `0x009b0000` | **UNSAFE** (4 crit / 1 high / 3 med) |

## Action-First natural-language signing previews

Studio's deterministic explainer (`studio/src/nl/explain.ts`) resolves known Solana program IDs and Anchor discriminators, evaluates symbolic expressions back to named inputs and accounts, separates pre-CPI checks from post-CPI assertions, and leads every report with what actually moves funds:

- **`starter-top-up` (graph):**
  > *"If `recipient`'s balance is below `0.5 SOL`, `payer` transfers the shortfall (`0.5 SOL − recipient's balance`) to `recipient` via System Program; otherwise nothing runs."*
- **`starter-top-up` (bare pasted bytecode, zero symbol names):**
  > *"If `writableAccount`'s balance is below `0.5 SOL`, `payer` transfers `0.5 SOL − writableAccount's balance` to `writableAccount` via System Program; otherwise nothing runs."*
- **`vault-ai-payment-agent`:**
  > *"Vault PDA (`vault`, owned by `owner`) lets `delegate` transfer up to `perTxCap` per run and `dailyCap` per 24 h to `recipient` via System Program, tracking daily spend inside the closable Grant account."*
- **`vault-deferred-squads-swap`:**
  > *"PolicyVault PDA (`vault`) checks a fresh bound Pyth `PriceUpdateV2` price (≤ 60 s old), `platformFeeBps = 0 bps`, swap size exact `inAmount` and bound `daoDestAta`, strictly scans `routeAccounts` against vault drain, swaps via Jupiter v6 signed by `vault`. Requires `daoDestAta` gains at least the oracle-checked minimum and enforces 3 Lighthouse post-conditions."*
- **`vault-pyth-stop-loss-intent`:**
  > *"PolicyVault PDA (`vault`) checks a fresh bound Pyth `PriceUpdateV2` price (≤ 60 s old, `price ≤ triggerPrice`), `solver` transfers `minOutput` tokens from `solverSourceAta` to `vaultDestAta`, `vault` transfers `sellAmount` tokens from `vaultSourceAta` to `solverDestAta`. Requires `vaultDestAta` gains at least `minOutput` and pays `solver` a linear Dutch-auction SOL bounty (`minBounty` → `maxBounty`)."*
- **`unsafe-red-flag-demo`:** Flags all **4 CRITICAL** hazards immediately (`CAP_ALL_PROGRAMS_PINNED` clear — unpinned callee; `CAP_NO_CLOCK_BRANCH` clear — clock-cloaked simulation evasion; `CAP_NO_UNSCANNED_GROUPS` clear — arbitrary signer drain via account group; `CAP_NO_SELF_REENTRY` clear — self-reentry risk) plus **1 HIGH** (unpinned, undiscriminated account read) and **3 MEDIUM** warnings (closable template, non-strict read-only, no post-conditions).
