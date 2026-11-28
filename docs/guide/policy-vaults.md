<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Policy vaults & grants

Policy vaults let you hand someone else (an AI agent, a keeper bot, or any solver) a strict budget without giving them your wallet key or deploying a custom Solana program.

Three pieces work together:

- **Template (the rulebook):** A reusable, immutable program stored on chain that defines what actions are allowed, such as "spend at most 1 SOL per day to this recipient" or "swap only if the fill beats Pyth."
- **PolicyVault (an isolated pocket of funds):** A dedicated Solana address tied to one owner and one rulebook. You deposit only the budget for that policy. Even if a rulebook has a bug or a downstream protocol changes, the owner can always withdraw everything directly using `VaultOwnerInvoke`.
- **Grant (a revocable permission slip):** A small, closable ticket the owner issues on that vault. A grant says *who* can act (one named delegate or any public solver), *when* it starts and expires, *how many times* it can run, and *what limits* apply (`bound_params`). It can also carry up to 128 bytes of scratch state (`grant.state`) for counters like rolling 24-hour spend.

<PolicyVaultDiagram />

One vault design covers three common jobs:

1. **AI agent budgets:** Give an agent a private grant with a per-transaction cap, a rolling 24-hour cap, and a pinned recipient.
2. **Deferred Squads execution ("Sign Monday, Swap Wednesday"):** Approve a single-use grant inside a Squads proposal on Monday, then let any keeper submit a fresh Jupiter swap on Wednesday after the start slot and auto-close the grant.
3. **Stop-loss intents:** Post a public grant that lets any solver fill a Pyth-triggered stop-loss for a linear Dutch-auction bounty (`OP_DUTCH_BOUNTY`).

::: tip Single owner, not a multisig
Ballista is not a multisig. Every `PolicyVault` has exactly one `owner`: an EOA, a hardware wallet, or a Squads v4 Vault PDA. If you want multi-party approval, plug Squads v4 in as the `owner`.
:::

For complete runnable code for all three patterns, see [Policy Vault examples](/examples/policy-vaults). The rest of this page covers on-chain accounts, safety gates, fees, and security boundaries.

## On-chain accounts & instructions

| Component | PDA seeds / disc | Owner & size | Role |
| --- | --- | --- | --- |
| **`PolicyVault` PDA** | `["vault", owner, policy_template, salt_le]` | System Program · `0 B` · `0` rent | Holds native SOL, SPL/Token-2022 ATAs, Kamino obligations, and Orca positions directly. |
| **`GrantAccount` PDA** | `["grant", vault_pda, grant_id_le]` | Ballista · `200 B` header + `0..=128 B` state | Stores the permission slip (`delegate` or public, `max_runs`, `ready_slot`, `expiry_ts`, `bound_params_hash`) plus mutable policy state. Always closable. |
| **`RunAsGrant`** | Instruction `12` | Runs `policy_template` | Checks the grant, verifies `bound_params`, loads `grant.state`, authorizes vault-signed CPIs, checks any post-condition trailer, and optionally auto-closes on exhaust. |
| **`VaultOwnerInvoke`** | Instruction `13` | Signed by `owner` | Unconditional owner escape hatch for any program except Ballista itself. |

### `PolicyVault` PDA: zero data, zero rent

```text
vault_pda = find_program_address(["vault", owner[32], policy_template[32], salt_le[2]], BALLISTA_ID)
```

Solana forbids `System::Transfer` from accounts that hold data or have a non-System owner. Keeping `PolicyVault` System-owned with `0` bytes of data lets it transfer native SOL via `invoke_signed` and own SPL/Token-2022 ATAs (`allowOwnerOffCurve = true`), Kamino obligations, and Orca positions, even when the vault holds `0` lamports itself.

Each `(owner, policy_template, salt)` triple isolates funds completely. A grant or bug on one salt or template never exposes assets in another vault.

### `GrantAccount` PDA: bounded authority, always closable

A `GrantAccount` lives at `["grant", vault_pda, grant_id_le]` and stores a 200-byte header (`discriminator = 2`, `version = 1`) plus `0..=128` bytes of inline mutable policy state:

- **Owner and template pin:** Copies `owner`, `policy_template`, and `template_payload_hash` at `CreateGrant`.
- **Delegate mode:** Either a private `delegate` pubkey (must sign `RunAsGrant`) or `GRANT_FLAG_PUBLIC_DELEGATE` with `delegate = [0; 32]` (any keeper or solver can run it).
- **Schedule and quota:** Enforces `ready_slot` (`slot >= ready_slot`), `expiry_ts` (`now <= expiry_ts`), and `max_runs` (`0` = unlimited, or `runs_used < max_runs`).
- **Bound parameters (`bound_params_hash`):** Commits `SHA-256(bound_params)` (up to `1,024 B`, or `EMPTY_BOUND_PARAMS_HASH` when empty). `RunAsGrant` hashes the supplied `bound_params` before step 0 (`BoundParamsHashMismatch`, `6043`), and templates read authenticated values with `OP_READ_BOUND_PARAM`.
- **Inline state (`0..=128 B`):** Templates read and update rolling counters with `OP_READ_GRANT_STATE` and `OP_WRITE_GRANT_STATE`. Ballista holds a shared borrow of `grant_pda` throughout VM execution and blocks any writable CPI alias to `grant_pda`, then flushes dirty state before post-conditions run.
- **Three ways to close and reclaim 100% of rent (all data bytes zeroed):**
  1. **Owner anytime (`CloseGrant`, `11`):** `owner` can close an active, revoked, exhausted, or expired grant to any writable non-grant account.
  2. **Permissionless expiry sweep (`CloseGrant`, `11`):** Once `expiry_ts > 0` and `now > expiry_ts`, anyone can close the grant, returning rent strictly to `grant.owner` (`InvalidRentRecipient`, `6042`, blocks rent theft and `rent_recipient == grant_pda`).
  3. **Auto-close on exhaust (`GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`):** When `max_runs > 0` and the final run succeeds (after post-conditions pass), `RunAsGrant` zeroes `grant_pda` and refunds 100% of rent to `grant.owner`.

### `VaultOwnerInvoke`: unconditional escape hatch {#vaultownerinvoke}

A buggy policy template, revoked grant, or upgraded downstream protocol can never trap vault assets. `VaultOwnerInvoke` (`disc = 13`) lets `owner` invoke any executable program signed by `vault_pda`:

- **No template account needed:** `policy_template`, `salt`, and `vault_bump` sit in the 36-byte instruction header.
- **Rescues anything:** Transfers native SOL, sweeps SPL/Token-2022 ATAs, closes Kamino obligations, or withdraws Orca liquidity in one transaction.
- **Two meta modes:** Passthrough (`flags = 0`, forwards each account's writable bit and signs `vault_pda`) or explicit `(writable_mask, signer_mask)` (`flags = 1`) for least-privilege CPIs.
- **Hard rails:** Refuses `target_program == BALLISTA_ID` (`SelfReentryForbidden`, `6047`) and refuses any Ballista-owned `vault_pda` (`InvalidVaultAccount`, `6046`).

## The Strict Vault Gate (`CAP_VAULT_ELIGIBLE`)

Whenever a template uses any vault, grant, or Dutch-bounty feature (`ACCOUNT_VAULT_SIGNER`, `OP_INVOKE_VAULT_SIGNED`, `OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`, `OP_WRITE_GRANT_STATE`, `META_GRANT_*`, or `OP_DUTCH_BOUNTY`), `ProgramView::verify` runs `kernel::check_strict_vault_gate` and rejects finalization with **`VaultPolicyNotEligible` (`6138`)** unless all six safety bits hold:

| Required bit | Guarantee |
| --- | --- |
| `CAP_IMMUTABLE` | Template was created with `immutable: true`; creator can never close or swap it. |
| `CAP_ALL_PROGRAMS_PINNED` | Every CPI program and PDA program pins an exact 32-byte `address`. |
| `CAP_ALL_READS_PINNED` | Every account read pins an `address` or `owner`/`owners`. |
| `CAP_NO_SELF_REENTRY` | No CPI can re-enter Ballista itself. |
| `CAP_NO_CLOCK_BRANCH` | No `OP_CLOCK` or `OP_DUTCH_BOUNTY` value can feed `IF`, `BREAK_IF`, `REPEAT`, or a CPI `when` guard. |
| `CAP_NO_UNSCANNED_GROUPS` | Every signer- or vault-signer-delegating group CPI is dominated by `OP_GUARD_SIGNER_GROUP` without `ALLOW_SIGNER_WRITABLE`. |

When all six bits hold, the verifier sets **`CAP_VAULT_ELIGIBLE` (`1 << 12`)** in `CapabilityManifest`. Both `CreateGrant` and `RunAsGrant` re-check `CAP_VAULT_ELIGIBLE` on chain (`TemplateNotVaultEligible`, `6044`).

## Branchless rolling limits and clock-taint checks

Because `CAP_NO_CLOCK_BRANCH` forbids branching on time, rolling 24-hour caps cannot use `if (elapsed >= window)`.

The verifier tracks clock taint across registers and across `grant.state` (`grant_state_clock_tainted`), so a template cannot launder a clock value through `WRITE_GRANT_STATE` → `READ_GRANT_STATE` into an `IF`. Instead, `grantDailyLimit` (TypeScript) and `grant_daily_limit` (Rust) reset the rolling window branchlessly with `OP_SELECT`:

```text
now           = CLOCK_UNIX_TIMESTAMP
window_start  = READ_GRANT_STATE_I64 off=0
spent         = READ_GRANT_STATE_U64 off=8
elapsed       = SUB_I64 now, window_start
is_new_window = CMP_64(GTE|SIGNED) elapsed, window_seconds
eff_spent     = SELECT w64, is_new_window, 0, spent
next_spent    = ADD_U64 eff_spent, spend_amount
next_window   = SELECT w64, is_new_window, now, window_start
REQUIRE (next_spent <= daily_limit)
WRITE_GRANT_STATE_I64 off=0, next_window
WRITE_GRANT_STATE_U64 off=8, next_spent
```

Control flow never branches on `now`, so simulation and mainnet execute the exact same instructions while still enforcing rolling caps.

Similarly, `OP_DUTCH_BOUNTY` computes linear solver bounties (`min_bounty` at `ready_slot` ramping to `max_bounty` over `duration_slots`) using overflow-free 64-bit arithmetic and marks its output register `clock_tainted`.

## Lifecycle instructions (`9..=13`), fees & measured compute

Grant execution, revocation, closing, and owner escape hatches are **permanently free (`0` protocol fee)**. Only `CreateGrant` (`9`) charges a flat SOL creation fee when the singleton [`FeeConfig`](/guide/template-lifecycle#protocol-creation-fees) account is initialized (default: `0.002 SOL`, hard-capped at `0.02 SOL`; `0` when uninitialized).

Pass the active `treasury` account (`feeTreasury` in TypeScript, `.fee_treasury(treasury)` in Rust) whenever `grant_fee_lamports > 0`. `CloseGrant` and `AUTO_CLOSE_ON_EXHAUST` refund 100% of `GrantAccount` rent; creation fees sent to `treasury` are non-refundable.

Measured in Mollusk (`fixtures/cu-ceilings.json`; see `benches/compute_units.md` for full profiles):

| Disc | Instruction | Who signs | Protocol fee | Measured CU | What it does |
| ---: | --- | --- | --- | ---: | --- |
| `9` | `CreateGrant` | `owner`, `payer` (may alias) | `grant_fee_lamports` (default `0.002 SOL`) | **{{ fmt(facts.cu.createGrantAiAgent) }}** *(16 B state)* | Checks `CAP_VAULT_ELIGIBLE` on `template`, creates `grant_pda` (`200 + state_len` B), pins `template_payload_hash` and `bound_params_hash`. |
| `10` | `RevokeGrant` | `owner` | `0` (free) | **{{ fmt(facts.cu.revokeGrant) }}** | Idempotently sets `GRANT_FLAG_REVOKED`, blocking future `RunAsGrant` calls (`GrantRevoked`, `6037`). |
| `11` | `CloseGrant` | `owner` anytime, or anyone after `expiry_ts` | `0` (free) | **{{ fmt(facts.cu.closeGrant) }}** | Zeroes `grant_pda` data and refunds all lamports (`rent_recipient == grant.owner` required on non-owner sweeps). |
| `12` | `RunAsGrant` | `caller` (unless `PUBLIC_DELEGATE`) | `0` (free) | **{{ fmt(facts.cu.runAsGrantAiAgent) }}** *(AI agent)* | Authorizes grant, verifies `sha256(bound_params)`, runs template with `PolicyVault` signing and inline `grant.state`, checks Lighthouse trailer, auto-closes if exhausted, logs `BEV2` (`origin = 2`) and 64 B `OP_EMIT`. |
| `13` | `VaultOwnerInvoke` | `owner` | `0` (free) | **{{ fmt(facts.cu.vaultOwnerInvoke) }}** *(SOL transfer)* | Invokes any non-Ballista program signed by `vault_pda` to rescue assets or manage positions directly. |

## Security boundaries

- **Isolated blast radius:** Every `PolicyVault` PDA depends on `(owner, policy_template, salt)`. Keep long-term treasury funds in your primary wallet or Squads vault and fund a `PolicyVault` only with that policy's budget.
- **Writable-CPI alias blocking:** During `RunAsGrant`, `kernel::authorize_vault_cpi` rejects any writable CPI meta aliasing `template_pda`, `grant_pda`, or any `STRICT_READONLY` slot with `StrictReadonlyViolation` (`6029`), reinforced by an active shared borrow of `grant_pda` across VM execution.
- **Treasury anti-aliasing on `CreateGrant`:** When `grant_fee_lamports > 0`, `treasury` must match `FeeConfig.treasury`, be writable, not be owned by Ballista, and never alias `template`, `grant_pda`, `vault_pda`, or `fee_config`.
- **Static prefix layout for `AUTO_CLOSE_ON_EXHAUST`:** Grants with `AUTO_CLOSE_ON_EXHAUST` always take 5 prefix accounts (`[template, grant_pda, vault_pda, caller, rent_recipient]`) on every run, not just the final run, so concurrent keepers never hit account-index races.

Next: inspect the three complete flagship implementations in [Policy Vault examples](/examples/policy-vaults), or review [Trust & capabilities](/guide/trust-model) and [Wire format](/reference/wire-format).
