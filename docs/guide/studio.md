<script setup>
import { withBase } from 'vitepress';
</script>

# Ballista Studio

**Ballista Studio** (`studio/`) is an offline visual workbench for `BVM2` templates, Lighthouse post-conditions, `PolicyVault` grants, and `FeeConfig` accounts. It ships as a zero-dependency static HTML/JS bundle that runs directly in any browser with no backend server, and is deployed live alongside these docs at <a :href="withBase('/studio/')" target="_self"><strong>Launch Ballista Studio ↗</strong></a>.

## What Studio gives you

1. **Linear-Spine `Flow` canvas (default) + 1-click `Flow | Stack` toggle.** The default `Flow` view arranges execution along a vertical spine with step badges (`1`, `1a`, `2`, ...) and muted side dataflow edges that highlight on hover or selection. Clicking **`Flow | Stack`** in the toolbar (or opening `?view=stack`) switches to a wire-free vertical block stack with indented `THEN` / `ELSE` / `LOOP` rails, inline reporter pills, drag-and-drop palette insertion, and hover reorder/duplicate/delete controls.
2. **Calm progressive-disclosure right sidebar (`Sign` | `Decode` | `SDK` | `Bytecode`).** The default **`Sign`** tab leads with only three elements above the fold:
   - A verdict pill (`READY`, `VAULT ELIGIBLE`, `CAUTION`, `UNSAFE`, or `ERROR`), a one-line metadata bar (size, run mode, max VM CU, pinned callees), a copy-as-Markdown button, and a plain-English action summary.
   - Actionable warnings (`CRITICAL`, `HIGH`, `MEDIUM` only, hidden completely when the template is clean).
   - Numbered **"What happens"** execution steps that highlight the matching block on click.

   Audit and power-user details sit below the fold inside collapsed accordions:
   - **Safety & Capability Checks:** full capability scorecard, Squads v4 / `RunChecked` readiness with copyable `required_cap_flags`, `payload_hash`, and `callee_set_hash`, plus `INFO` notes (auto-opens only when critical or high-risk warnings are present).
   - **Accounts & Inputs:** declared account roles, pins, flags, and caller inputs/groups.
   - **Lighthouse Post-Conditions:** interactive rule builder for all 7 post-condition kinds with live trailer byte count and copyable trailer hex (auto-opens when rules are attached or invalid).

   Click the **`>`** chevron at the right end of the tab bar to collapse the sidebar for full canvas space, and click the floating **`< Sign`** button on the canvas edge to bring it back.
3. **Full 42-opcode palette and 4-way round-trip engine.** Edits convert deterministically across `StudioGraph` ⇄ `BVM2` bytecode ⇄ decompiled `StudioGraph` ⇄ `@jac0xb/ballista` TypeScript SDK code (including `buildRunAsGrantInstruction`), covering all 42 opcodes, `vaultSigner` flags, `bound_params`, `grant.state`, `Grant Meta`, and `Dutch Bounty`.
4. **Paste-and-decode inspector (`Decode` tab).** Paste raw `BVM2` bytecode, a 128-byte-header `TemplateAccount`, a 200–328-byte **`GrantAccount`**, or an 88-byte **`FeeConfig`** account in hex or base64. You can also open the **`Samples`** dropdown and select **`Sample GrantAccount (hex)`** or **`Sample FeeConfig (hex)`** (alongside `Current editor graph`, `Red-Flag Demo (hex)`, and `Merkle Allowlist Inline (hex)`). Studio checks all 7 strict `GrantAccount` invariants (`owner`, `delegate`, `bound_params_hash`, schedule, quota, flags, and inline `state`) and all 7 strict `FeeConfig` invariants (caps, non-zero `treasury`, frozen vs updatable `authority`, and formatted SOL/lamport fees). Bare bytecode without a 128-byte template header reports mutability as `Bare bytecode` (`CAUTION`) until `CAP_IMMUTABLE` is confirmed on chain.
5. **16-template interactive library.** Covers Starter Examples, Policy Vaults & Intents, Advanced DeFi, and one Security Demo, with `VAULT ELIGIBLE` badges and Squads v4 verdicts.

## Build or open Studio

SHA-256 and Base58 run synchronously in pure TypeScript with zero runtime dependencies.

```bash
# Build the self-contained bundle (studio/dist/index.html + assets/studio.{js,css})
node studio/build.mjs

# Open directly from disk (works via file://)
open studio/dist/index.html

# Or serve locally over HTTP
python3 -m http.server -d studio/dist 4173
# -> http://localhost:4173
```

Deep-link any built-in template, view mode, and theme with URL query parameters:

- `?template=vault-ai-payment-agent&view=stack&theme=light`
- `?template=squads-guarded-swap&view=flow&theme=dark`

To run Studio's typecheck and Vitest suite (which checks all 16 templates, 4-way round-trips, generated SDK typechecks, and byte-for-byte parity with `clients/js`):

```bash
./clients/js/node_modules/.bin/tsc --noEmit -p studio/tsconfig.json
./clients/js/node_modules/.bin/vitest run --config studio/vitest.config.ts
```

## Built-in 16-template library

Studio opens to **`starter-top-up`** (*Top Up Account to Target*, `200 B` `RunInline`). The 16 templates span four sections: 6 Starter Examples, 3 Policy Vaults & Intents, 6 Advanced DeFi, and 1 Security Demo. All 15 official templates pin every program and account read, guard forwarded groups, and pass with a `READY` verdict; all 3 vault templates also satisfy `CAP_VAULT_ELIGIBLE`.

| Section | Template | Size | Run / upload mode | Static WC-CU | `cap_flags` | Verdict |
| --- | --- | ---: | --- | ---: | --- | --- |
| Starter Examples | `starter-sol-transfer` | 172 B | `RunInline` | 2,250 | `0x00021b7f` | **READY** |
| Starter Examples | `starter-top-up` *(default)* | 200 B | `RunInline` | 2,440 | `0x00021b7f` | **READY** |
| Starter Examples | `starter-checked-transfer` | 255 B | 1-tx create | 2,610 | `0x00021b7b` | **READY** |
| Starter Examples | `starter-batch-payout` | 176 B | `RunInline` / 1-tx | 26,340 | `0x00421b7f` | **READY** |
| Starter Examples | `merkle-allowlist-inline` | 246 B | `RunInline` | 5,614 | `0x00021b7f` | **READY** |
| Starter Examples | `squads-guarded-swap` *(+23 B trailer)* | 368 B | 1-tx create | 8,070 | `0x00821a7f` | **READY** |
| Policy Vaults & Intents | `vault-ai-payment-agent` | 296 B | 1-tx (`RunAsGrant`) | 3,430 | `0x03181bdf` | **VAULT ELIGIBLE** |
| Policy Vaults & Intents | `vault-deferred-squads-swap` *(+23 B trailer)* | 636 B | 1-tx (`RunAsGrant`) | 10,560 | `0x03881adb` | **VAULT ELIGIBLE** |
| Policy Vaults & Intents | `vault-pyth-stop-loss-intent` | 673 B | 1-tx (`RunAsGrant`) | 8,530 | `0x071a1b5b` | **VAULT ELIGIBLE** |
| Advanced DeFi | `jupiter-oracle-swap` | 512 B | 1-tx create | 8,730 | `0x008b0a1f` | **READY** |
| Advanced DeFi | `jupiter-kamino-deposit` | 660 B | 1-tx create | 10,160 | `0x00830a3b` | **READY** |
| Advanced DeFi | `orca-compound-fees` | 623 B | 1-tx create | 5,260 | `0x00121b7b` | **READY** |
| Advanced DeFi | `signed-quote-rfq` | 801 B | 1-tx create | 8,320 | `0x000e1b5b` | **READY** |
| Advanced DeFi | `token-sweep-swap` | 487 B | 1-tx create | 23,730 | `0x00c30a3b` | **READY** |
| Advanced DeFi | `pump-fun-buy-basket` | 480 B | 1-tx create | 13,090 | `0x00421b7f` | **READY** |
| Security Demo | `unsafe-red-flag-demo` | 221 B | `RunInline` | 2,540 | `0x009b0000` | **UNSAFE** (4 crit / 1 high / 3 med) |

## Plain-English signing previews

Studio's explainer (`studio/src/nl/explain.ts`) resolves known Solana program IDs and Anchor discriminators, traces symbolic register expressions back to inputs and accounts, separates pre-CPI checks from post-CPI assertions, and puts fund movement first. It works identically on edited graphs and bare pasted bytecode:

- **`starter-top-up` (graph):**
  > *"If `recipient`'s balance is below `0.5 SOL`, `payer` transfers the shortfall (`0.5 SOL − recipient's balance`) to `recipient` via System Program; otherwise nothing runs."*
- **`starter-top-up` (bare pasted bytecode, no symbol names):**
  > *"If `writableAccount`'s balance is below `0.5 SOL`, `payer` transfers `0.5 SOL − writableAccount's balance` to `writableAccount` via System Program; otherwise nothing runs."*
- **`vault-ai-payment-agent`:**
  > *"Vault PDA (`vault`, owned by `owner`) lets `delegate` transfer up to `perTxCap` per run and `dailyCap` per 24 h to `recipient` via System Program, tracking daily spend inside the closable Grant account."*
- **`vault-deferred-squads-swap`:**
  > *"PolicyVault PDA (`vault`) checks a fresh bound Pyth `PriceUpdateV2` price (≤ 60 s old), `platformFeeBps = 0 bps`, swap size exact `inAmount` and bound `daoDestAta`, strictly scans `routeAccounts` against vault drain, swaps via Jupiter v6 signed by `vault`. Requires `daoDestAta` gains at least the oracle-checked minimum and enforces 3 Lighthouse post-conditions."*
- **`vault-pyth-stop-loss-intent`:**
  > *"PolicyVault PDA (`vault`) checks a fresh bound Pyth `PriceUpdateV2` price (≤ 60 s old, `price ≤ triggerPrice`), `solver` transfers `minOutput` tokens from `solverSourceAta` to `vaultDestAta`, `vault` transfers `sellAmount` tokens from `vaultSourceAta` to `solverDestAta`. Requires `vaultDestAta` gains at least `minOutput` and pays `solver` a linear Dutch-auction SOL bounty (`minBounty` → `maxBounty`)."*
- **`unsafe-red-flag-demo`:** Flags all four critical hazards immediately (unpinned callee, clock-gated simulation evasion, unscanned writable account group, self-reentry risk), plus one high-severity unpinned account read and three medium cautions.
