# Policy vaults, grants & intents

**Ballista is not a multisig.** Every `PolicyVault` has **one `owner`** — an EOA, a hardware wallet, or a Squads v4 Vault PDA. Ballista is the programmable execution and outcome firewall that plugs into wallets, Squads, AI agents, and solvers.

With one unified primitive — **`PolicyVault` + `GrantAccount` + `RunAsGrant` + `VaultOwnerInvoke`** — an owner delegates bounded on-chain authority without writing or auditing a custom Solana program.

## How the primitive fits together

Four components cover delegation, inline state, safety gating, and emergency rescue:

| Component | PDA seeds / disc | Owner & size | Role |
| --- | --- | --- | --- |
| **`PolicyVault` PDA** | `["vault", owner, policy_template, salt_le]` | System Program · **0 B** · **0 rent** | Holds native SOL, SPL/Token-2022 ATAs, Kamino obligations, and Orca positions directly. |
| **`GrantAccount` PDA** | `["grant", vault_pda, grant_id_le]` | Ballista · **200 B** header + **0–128 B** state | Binds one `delegate` (or public), `max_runs`, `ready_slot`, `expiry_ts`, `bound_params_hash`, and mutable policy state. 100% closable. |
| **`RunAsGrant`** | Instruction `12` | Runs `policy_template` | Verifies grant rules, loads `bound_params` and `grant.state`, authorizes `OP_INVOKE_VAULT_SIGNED`, checks Lighthouse post-conditions, and optionally auto-closes on exhaust. |
| **`VaultOwnerInvoke`** | Instruction `13` | Signed by `owner` | Unconditional owner escape hatch for any program except Ballista itself. Positions can never get trapped. |

### `PolicyVault` PDA: zero data, zero rent

A `PolicyVault` PDA is pure System-owned with **0 bytes of data** and **0 rent lockup**:

```text
vault_pda = find_program_address(["vault", owner[32], policy_template[32], salt_le[2]], BALLISTA_ID)
```

Because Solana forbids `System::Transfer` from accounts that store data or have a non-System owner, keeping `PolicyVault` data-free lets it send native SOL directly via `invoke_signed`. It can also own SPL Token / Token-2022 ATAs (`allowOwnerOffCurve = true`), Kamino obligations, and Orca Whirlpool positions natively — even when the vault holds 0 lamports itself.

Each `(owner, policy_template, salt)` triple isolates funds completely. A bug or overly broad grant on one salt or template never exposes assets held in another vault.

### `GrantAccount` PDA: bounded authority, 100% closable

A `GrantAccount` lives at `["grant", vault_pda, grant_id_le]` and stores a 200-byte `GrantAccountHeader` (`discriminator = 2`, `version = 1`) plus `0..=128` bytes of inline mutable policy state:

- **Owner & template pin:** Stores `owner`, `policy_template`, and `template_payload_hash` copied at `CreateGrant`.
- **Delegate mode:** Either a private `delegate` pubkey (must sign `RunAsGrant`) or `GRANT_FLAG_PUBLIC_DELEGATE` with `delegate = [0; 32]` (any keeper or solver can execute).
- **Schedule & quota:** Enforces `ready_slot` (`slot >= ready_slot`), `expiry_ts` (`now <= expiry_ts`), and `max_runs` (`0` = unlimited, or `runs_used < max_runs`).
- **Bound parameters (`bound_params_hash`):** Commits `SHA-256(bound_params)` (up to `1,024 B`, or `EMPTY_BOUND_PARAMS_HASH` when empty). `RunAsGrant` hashes the supplied `bound_params` before step 0 and rejects any mismatch with `BoundParamsHashMismatch` (`6043`). Templates read authenticated values with `OP_READ_BOUND_PARAM`.
- **Inline state (`0..=128 B`):** Templates read and update counters or rolling windows with `OP_READ_GRANT_STATE` and `OP_WRITE_GRANT_STATE`. Ballista holds a shared borrow of `grant_pda` throughout VM execution and blocks any writable CPI alias to `grant_pda`, then flushes dirty state before Lighthouse post-conditions run.
- **Zero permanent rent traps:** Every `GrantAccount` is 100% closable (all bytes zeroed, all lamports returned):
  1. **Owner anytime (`CloseGrant`, `11`):** `owner` can close an active, revoked, exhausted, or expired grant to any writable non-grant account.
  2. **Permissionless expiry sweep (`CloseGrant`, `11`):** Once `expiry_ts > 0` and `now > expiry_ts`, anyone can close the grant — strictly returning rent to `grant.owner` (`InvalidRentRecipient`, `6042`, blocks rent theft and `rent_recipient == grant_pda`).
  3. **Auto-close on exhaust (`GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`):** When `max_runs > 0` and the final run completes (after Lighthouse post-conditions pass), `RunAsGrant` zeroes `grant_pda` and refunds 100% of rent to `grant.owner` automatically.

### `VaultOwnerInvoke`: mandatory unconditional escape hatch

A buggy policy template, revoked grant, or upgraded downstream protocol can never trap vault assets. `VaultOwnerInvoke` (`disc = 13`) lets `owner` invoke any executable program signed by `vault_pda`:

- **No template account required:** `policy_template`, `salt`, and `vault_bump` sit in the 36-byte instruction header.
- **Rescues anything:** Transfers native SOL, sweeps SPL/Token-2022 ATAs, closes Kamino obligations, or withdraws Orca liquidity in one transaction.
- **Two meta modes:** Passthrough (`flags = 0`, forwards each account's writable bit and signs `vault_pda`) or explicit `(writable_mask, signer_mask)` (`flags = 1`) for least-privilege CPIs.
- **Hard safety rails:** Always refuses `target_program == BALLISTA_ID` (`SelfReentryForbidden`, `6047`) and refuses any Ballista-owned `vault_pda` (`InvalidVaultAccount`, `6046`).

## The Strict Vault Gate (`CAP_VAULT_ELIGIBLE`)

Ballista never allows weak or mutable templates to hold vault signing power.

Whenever a template uses **any** vault or grant feature (`ACCOUNT_VAULT_SIGNER`, `OP_INVOKE_VAULT_SIGNED`, `OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`, `OP_WRITE_GRANT_STATE`, `META_GRANT_*`, or `OP_DUTCH_BOUNTY`), `ProgramView::verify` runs `kernel::check_strict_vault_gate` and rejects finalization with **`VaultPolicyNotEligible` (`6138`)** unless **all six** safety bits hold:

| Required bit | What it guarantees |
| --- | --- |
| `CAP_IMMUTABLE` | Template was created with `immutable: true`; creator can never close or swap it. |
| `CAP_ALL_PROGRAMS_PINNED` | Every CPI program and PDA program pins an exact 32-byte `address`. |
| `CAP_ALL_READS_PINNED` | Every account read pins an `address` or `owner`/`owners`. |
| `CAP_NO_SELF_REENTRY` | No CPI can re-enter Ballista itself. |
| `CAP_NO_CLOCK_BRANCH` | No `OP_CLOCK` or `OP_DUTCH_BOUNTY` value can feed `IF`, `BREAK_IF`, `REPEAT`, or a CPI `when` guard. |
| `CAP_NO_UNSCANNED_GROUPS` | Every signer- or vault-signer-delegating group CPI is dominated by `OP_GUARD_SIGNER_GROUP` without `ALLOW_SIGNER_WRITABLE`. |

When all six bits hold, the verifier sets **`CAP_VAULT_ELIGIBLE` (`1 << 12`)** in `CapabilityManifest`. Both `CreateGrant` and `RunAsGrant` re-check `CAP_VAULT_ELIGIBLE` on chain (`TemplateNotVaultEligible`, `6044`).

### Branchless limits & clock-taint laundering protection

Because `CAP_NO_CLOCK_BRANCH` forbids branching on time, you might wonder how a vault enforces a rolling 24-hour spend limit.

The verifier tracks clock taint across registers **and** across `grant.state` (`grant_state_clock_tainted`), so a template cannot launder a clock value through `WRITE_GRANT_STATE` → `READ_GRANT_STATE` into an `IF`. Instead, `grantDailyLimit` (TypeScript) and `grant_daily_limit` (Rust) reset the rolling window **branchlessly with `OP_SELECT`**:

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

The control flow never branches on `now`, so simulation and mainnet execute the exact same instructions while still enforcing strict 24-hour rolling caps.

## Three flagship use cases

All three flagship templates compile byte-for-byte identically in TypeScript and Rust, earn `CAP_VAULT_ELIGIBLE`, and fit well under the 959-byte single-transaction upload limit.

### 1. Tamper-proof AI agent wallet (`336 B`)

- **Source:** `clients/js/examples/ai-agent-payment-vault.ts` · `fixtures/ai-agent-payment-vault.hex` (`31` instructions, `1` CPI, `3,970` static WC-CU)
- **Owner & delegate:** User EOA or hardware wallet (`owner`) issues a private grant (`delegate = agentPubkey`) with `16 B` of inline `grant.state` (`[windowStartTs: i64, spentInWindow: u64]`).
- **Enforced rules:** Positive `amount`, `amount <= perTxCap`, `recipient == allowedRecipient` (all read from `bound_params`), branchless 24 h daily limit via `grantDailyLimit`, vault-signed `System::Transfer`, and exact post-transfer vault debit check.
- **Control:** The agent cannot exceed its per-tx or daily cap or redirect funds. The owner can revoke instantly with `RevokeGrant` (`10`) or sweep funds out anytime with `VaultOwnerInvoke` (`13`).

::: code-group

```ts [TypeScript]
import {
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  account,
  compileTemplate,
  defineTemplate,
  encodeBoundParams,
  expression,
  grantDailyLimit,
  hashBoundParams,
  step,
  vaultSystemTransfer,
} from '@jac0xb/ballista';
import {
  buildKitCreateGrantInstruction,
  buildKitRunAsGrantInstruction,
  findGrantAddress,
  findPolicyVaultAddress,
} from '@jac0xb/ballista/kit';

const aiAgentPaymentVault = defineTemplate({
  emitEvent: true,
  inputs: { amount: { type: 'u64' } },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    vault: { vaultSigner: true, writable: true },
    recipient: { writable: true },
  },
  steps: [
    step.require(expression.greaterThan(expression.input('amount'), expression.u64(0)), 'amountIsPositive'),
    step.require(
      expression.lessThanOrEqual(expression.input('amount'), expression.readBoundParam(0, 'u64')),
      'withinPerTxCap',
    ),
    step.require(
      expression.equal(expression.accountKey('recipient'), expression.readBoundParam(24, 'pubkey')),
      'recipientMatchesBound',
    ),
    ...grantDailyLimit({
      spendAmount: expression.input('amount'),
      dailyLimit: expression.readBoundParam(8, 'u64'),
      windowSeconds: expression.readBoundParam(16, 'i64'),
      stateOffset: 0,
    }),
    vaultSystemTransfer({
      systemProgram: account.fixed('systemProgram'),
      from: account.fixed('vault'),
      to: account.fixed('recipient'),
      lamports: expression.input('amount'),
    }),
  ],
});

const compiled = compileTemplate(aiAgentPaymentVault, {
  templateFlags: TEMPLATE_FLAG_IMMUTABLE,
});
```

```rust [Rust]
use ballista_sdk::template::prelude::*;

let ai_agent_vault = Template::new()
    .emit_event()
    .input("amount", Type::U64)
    .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
    .account("vault", account::vault_signer().writable())
    .account("recipient", account::writable())
    .step(step::require(input("amount").gt(u64_lit(0))).label("amountIsPositive"))
    .step(
        step::require(input("amount").lte(read_bound_param(0, ReadType::U64)))
            .label("withinPerTxCap"),
    )
    .step(
        step::require(account_key("recipient").eq(read_bound_param(24, ReadType::Pubkey)))
            .label("recipientMatchesBound"),
    )
    .steps(grant_daily_limit(
        input("amount"),
        read_bound_param(8, ReadType::U64),
        WindowSeconds::Expr(read_bound_param(16, ReadType::I64)),
        0,
    ))
    .step(vault_system_transfer(
        "systemProgram",
        "vault",
        "recipient",
        input("amount"),
    ));

let compiled = ai_agent_vault.compile_immutable()?;
```

:::

### 2. Deferred Squads execution: "Sign Monday, Swap Wednesday" (`840 B`)

- **Source:** `clients/js/examples/deferred-squads-swap.ts` · `fixtures/deferred-squads-swap.hex` (`85` instructions, `1` CPI, `13,250` static WC-CU)
- **Owner & delegate:** Squads v4 Vault PDA (`owner`, with an external relayer as `payer != owner`) approves one `CreateGrant` on Monday with `max_runs = 1`, `GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`, `ready_slot = wednesdaySlot`, and `expiry_ts = deadline`.
- **Enforced rules:** Pins `daoDestAta`, `inAmount`, `minBps`, `maxOracleAgeSeconds`, and `pythFeedId` in `bound_params_hash`. On Wednesday, any keeper supplies fresh Jupiter `routeArgs` + `routeAccounts` and calls `RunAsGrant`:
  1. Verifies Pyth `PriceUpdateV2` (`Full` verification, bound feed, fresh, positive price).
  2. Verifies Jupiter `platformFeeBps == 0` and exact `inAmount`.
  3. Runs `step.guardSignerGroup` against `vault` (without `allowSignerWritable`) so no route account can drain another vault ATA.
  4. Executes Jupiter v6 `route` signed by `vault` (`OP_INVOKE_VAULT_SIGNED`).
  5. Checks exact sell amount and decimal-scaled Pyth minimum output (`minBps` of fair value), plus any caller-attached Lighthouse post-condition trailer.
  6. `AUTO_CLOSE_ON_EXHAUST` zeroes `grant_pda` and returns 100% of rent to the Squads Vault PDA. If Wednesday's window expires unexecuted, anyone can sweep the rent back to the Squads Vault via `CloseGrant`.

### 3. Permissionless cross-protocol intents & `OP_DUTCH_BOUNTY` (`702 B`)

- **Source:** `clients/js/examples/pyth-stop-loss-intent.ts` · `fixtures/pyth-stop-loss-intent.hex` (`49` instructions, `3` CPIs, `8,840` static WC-CU)
- **Owner & delegate:** User EOA or Squads Vault (`owner`) creates a single-use `PUBLIC_DELEGATE | AUTO_CLOSE_ON_EXHAUST` grant committing `pythFeedId`, `triggerPrice`, `minOutputAmount`, `sellAmount`, and Dutch-auction bounty parameters (`minBounty`, `maxBounty`, `durationSlots`) in `bound_params_hash`.
- **Enforced rules:** Once Pyth drops to `price <= triggerPrice`, any solver calls `RunAsGrant`:
  1. Checks `solver == grantCaller()` (`META_GRANT_CALLER`) and Pyth stop-loss trigger.
  2. Runs atomic delivery-versus-payment: solver sends `minOutputAmount` into `vaultDestAta` (`OP_INVOKE`), vault releases `sellAmount` to `solverDestAta` (`OP_INVOKE_VAULT_SIGNED`).
  3. Verifies exact post-settlement token deltas on both vault ATAs.
  4. Computes the deterministic linear solver bounty with **`OP_DUTCH_BOUNTY`** (starting at `minBounty` at `grant.ready_slot`, ramping linearly to `maxBounty` over `durationSlots`) and pays `solver` in native SOL from `vault`.

`OP_DUTCH_BOUNTY` runs pure native 64-bit `mul64` + `divlu` arithmetic (zero `__multi3`/`__udivti3` compiler-rt calls, overflow-free even when `ready_slot + duration_slots > u64::MAX`), and marks its output register `clock_tainted` so templates cannot branch on the bounty value.

## Grant lifecycle instructions (`9..=13`) & measured compute

| Disc | Instruction | Who signs | Measured CU | What it does |
| ---: | --- | --- | ---: | --- |
| `9` | `CreateGrant` | `owner`, `payer` (may alias) | **4,648** *(16 B state)* | Verifies `CAP_VAULT_ELIGIBLE` on `template`, creates `grant_pda` (`200 + state_len` B), pins `template_payload_hash` and `bound_params_hash`. |
| `10` | `RevokeGrant` | `owner` | **1,103** | Idempotently sets `GRANT_FLAG_REVOKED`, blocking all future `RunAsGrant` calls (`GrantRevoked`, `6037`). |
| `11` | `CloseGrant` | `owner` anytime, or anyone after `expiry_ts` | **1,226** | Zeroes `grant_pda` data and refunds all lamports (`rent_recipient == grant.owner` required on non-owner sweeps). |
| `12` | `RunAsGrant` | `caller` (unless `PUBLIC_DELEGATE`) | **2,545** *(empty)* · **8,606** *(AI agent)* | Authorizes grant, verifies `sha256(bound_params)`, runs template with `PolicyVault` signing (`1,984 CU` System CPI) and inline `grant.state`, checks Lighthouse trailer, auto-closes if exhausted, logs `BEV2` (`origin = 2`) and 64 B `OP_EMIT`. |
| `13` | `VaultOwnerInvoke` | `owner` | **2,190** *(SOL transfer)* | Invokes any non-Ballista program signed by `vault_pda` to rescue assets or manage protocol positions directly. |

Measured marginal op costs (`fixtures/cu-profile.json`): `OP_DUTCH_BOUNTY` (midpoint + clock) **366 CU**, `OP_READ_BOUND_PARAM` (`u64`) **194 CU**, `OP_WRITE_GRANT_STATE` (`u64`) **194 CU**, `OP_READ_GRANT_STATE` (`u64`) **180 CU**. Live mainnet `deferred-squads-swap` (`RunAsGrant` + Jupiter v6 + Meteora DLMM + Pyth `PriceUpdateV2` + Lighthouse trailer + auto-close) measures **60,528 CU** (`40,982` CU Jupiter) in an **868 B** transaction.

## Security boundaries

- **Isolated blast radius:** Every `PolicyVault` PDA depends on `(owner, policy_template, salt)`. Keep long-term treasury funds in your primary wallet or Squads vault and fund a `PolicyVault` only with the budget for that policy.
- **Writable-CPI alias blocking:** During `RunAsGrant`, `kernel::authorize_vault_cpi` rejects any writable CPI meta aliasing `template_pda`, `grant_pda`, or any `STRICT_READONLY` slot with `StrictReadonlyViolation` (`6029`), reinforced by an active shared borrow of `grant_pda` across VM execution.
- **Static prefix layout for `AUTO_CLOSE_ON_EXHAUST`:** Grants with `AUTO_CLOSE_ON_EXHAUST` always take 5 prefix accounts (`[template, grant_pda, vault_pda, caller, rent_recipient]`) on every run — not just the last run — so concurrent keepers never hit account-index race conditions.

See [Trust model](/guide/trust-model), [Security posture](/guide/security), [Wire format](/reference/wire-format), [TypeScript SDK](/reference/typescript), and [Rust SDK](/reference/rust) for full binary layouts and SDK methods.
