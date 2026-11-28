# Ballista Studio

**Ballista Studio** (`studio/`) is a zero-dependency visual workbench for `BVM2` + Lighthouse v2 styled in the Ballista Field Manual theme (drafting-paper light default with a warm-black dark toggle). It runs completely offline in any browser and gives developers, auditors, and multisig signers four tools in one screen:

1. **Scratch-like drag-and-drop flowchart editor** — build, wire, and inspect `BVM2` templates visually with live undo/redo, pan/zoom, inline immediate values (`IMM_RHS`) on math and compare cards, auto-bound drop targets, and step palettes (`let`, `require`, `if`/`else`, `forEach`, `repeat`, `breakIf`, `invoke`, `guardSignerGroup`, `verifyMerkle`, `revalidateAccount`, `captureReturnData`, `emit`, `setReturnData`).
2. **4-way live round-trip engine** — edits convert deterministically across `StudioGraph` ⇄ `BVM2` bytecode ⇄ decompiled `StudioGraph` ⇄ `@jac0xb/ballista` TypeScript SDK code.
3. **Paste-and-decode inspector** — paste raw `BVM2` bytecode or a full 128-byte-header `TemplateAccount` (hex or base64) to verify it locally, visualize its flowchart, view canonical disassembly, and inspect its `CapabilityManifest`. Bare bytecode without a 128-byte account header reports mutability as **`Unknown (bare bytecode)`** (`CAUTION`) until `CAP_IMMUTABLE` is verified on chain via `RunChecked`.
4. **Template → Natural-Language signing preview** — translates any compiled `BVM2` template and Lighthouse v2 post-condition trailer into a plain-English signing report that separates **pre-CPI vs post-CPI checks**, flags CRITICAL/HIGH hazards, and computes **Squads v4 policy readiness** (`READY` / `CAUTION` / `UNSAFE`).

## Open or build Ballista Studio

Studio ships as a self-contained static bundle (`studio/dist/index.html`, IIFE script, relative asset paths) with zero runtime dependencies—SHA-256 and Base58 run synchronously in pure TypeScript.

```bash
# Build the production static bundle (outputs studio/dist/index.html + assets/studio.{js,css})
node studio/build.mjs

# Open directly from disk (works via file://)
open studio/dist/index.html

# Or serve locally over HTTP
python3 -m http.server -d studio/dist 4173
# -> http://localhost:4173
```

You can deep-link any library template and theme directly via URL query parameters—for example `?template=squads-guarded-swap&theme=dark` or `?template=starter-top-up&theme=light`.

To verify Studio's typecheck and differential test suite (`111/111` Vitest tests across 5 test files, cross-checking Studio's pure-TS verifier, manifest, WC-CU, and disassembler byte-for-byte against `clients/js` and typechecking generated `@jac0xb/ballista` code for all 13 templates):

```bash
./clients/js/node_modules/.bin/tsc --noEmit -p studio/tsconfig.json
./clients/js/node_modules/.bin/vitest run --config studio/vitest.config.ts
```

## Built-in 13-template library

Studio opens directly to **`starter-top-up`** (*Top Up Account to Target* — 7 clean blocks, 200 B `RunInline`) and groups 13 interactive templates across three sections. All **12 official templates** pin every program, account read, and Anchor discriminator, set `STRICT_READONLY` on read-only accounts, guard forwarded groups, and earn a clean **`READY`** Squads v4 verdict (`0` critical / `0` high / `0` medium warnings).

| Section | Template | Size | Upload / run mode | Static WC-CU | `cap_flags` | Squads readiness |
| --- | --- | ---: | --- | ---: | --- | --- |
| Starter Examples | `starter-sol-transfer` | **172 B** | **RunInline** | 2,250 | `0x00020b7f` | **READY** |
| Starter Examples | `starter-top-up` *(default)* | **200 B** | **RunInline** | 2,440 | `0x00020b7f` | **READY** |
| Starter Examples | `starter-checked-transfer` | 255 B | 1-tx Create | 2,610 | `0x00020b7b` | **READY** |
| Starter Examples | `starter-batch-payout` | **176 B** | 1-tx Create / RunInline | 26,340 | `0x00420b7f` | **READY** |
| Starter Examples | `merkle-allowlist-inline` | **246 B** | **RunInline** | 5,614 | `0x00020b7f` | **READY** |
| Starter Examples | `squads-guarded-swap` *(+23 B trailer)* | 368 B | 1-tx Create | 8,070 | `0x00820a7f` | **READY** |
| Advanced DeFi | `jupiter-oracle-swap` | 512 B | 1-tx Create | 8,730 | `0x008b0a1f` | **READY** |
| Advanced DeFi | `jupiter-kamino-deposit` | 660 B | 1-tx Create | 10,160 | `0x00830a3b` | **READY** |
| Advanced DeFi | `orca-compound-fees` | 623 B | 1-tx Create | 5,260 | `0x00120b7b` | **READY** |
| Advanced DeFi | `signed-quote-rfq` | 801 B | 1-tx Create | 8,320 | `0x000e0b5b` | **READY** |
| Advanced DeFi | `token-sweep-swap` | 487 B | 1-tx Create | 23,730 | `0x00c30a3b` | **READY** |
| Advanced DeFi | `pump-fun-buy-basket` | 480 B | 1-tx Create | 13,090 | `0x00420b7f` | **READY** |
| Security Demo | `unsafe-red-flag-demo` | 221 B | RunInline | 2,540 | `0x009b0000` | **UNSAFE** (4 crit / 1 high / 3 med) |

## Natural-language signing preview

Studio's deterministic explainer (`studio/src/nl/explain.ts`) resolves known Solana program IDs and Anchor discriminators, distinguishes pre-CPI checks from post-CPI assertions, and explains every safety bit and post-condition in plain English:

- **Safe Squads template (`squads-guarded-swap` + 23 B Lighthouse v2 trailer):** Immutable, pinned exclusively to Jupiter Aggregator v6, scans forwarded accounts (`GUARD_SIGNER_GROUP`), bounds static VM CU at 8,070, and attaches 3 post-conditions:
  - `PC_TOKEN_MAX_DEBIT`: caps `sourceAta` outflow at 25,000,000,000 base units.
  - `PC_TOKEN_MIN_DELTA`: requires `destinationAta` to gain at least 1 base unit (works even if starting uncreated).
  - `PC_TOKEN_AUTHORITY_UNCHANGED`: locks `sourceAta`'s owner, delegate, state, delegated amount, and close authority.
- **Dangerous template (`unsafe-red-flag-demo`):** Flags all **4 CRITICAL** hazards immediately (`CAP_ALL_PROGRAMS_PINNED` clear — unpinned callee; `CAP_NO_CLOCK_BRANCH` clear — clock-cloaked simulation evasion; `CAP_NO_UNSCANNED_GROUPS` clear — arbitrary signer drain via account group; `CAP_NO_SELF_REENTRY` clear — self-reentry risk) plus **1 HIGH** (unpinned, undiscriminated account read) and **3 MEDIUM** warnings (closable template, non-strict read-only, no post-conditions).
