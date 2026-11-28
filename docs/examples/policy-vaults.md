<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Policy Vault examples

Three flagship `PolicyVault` templates showing how one unified primitive handles delegated AI agent spending, deferred Squads execution, and permissionless stop-loss intents.

All three templates compile byte-for-byte identically in TypeScript and Rust, satisfy all six Strict Vault Gate requirements (`CAP_VAULT_ELIGIBLE`), and fit below the 959-byte single-transaction upload limit. See [Policy vaults & grants](/guide/policy-vaults) for the conceptual architecture, lifecycle instructions, and security boundaries.

| Example | Payload | Static WC-CU | Delegate mode | Core mechanism |
| --- | ---: | ---: | --- | --- |
| [AI agent payment vault](#ai-agent-payment-vault) | {{ facts.vaultSizes.aiAgentPaymentVault }} B | {{ fmt(facts.vaultWorstCaseCu.aiAgentPaymentVault) }} | Private `delegate` | Branchless `OP_SELECT` 24 h rolling cap in 16 B `grant.state` |
| [Deferred Squads swap](#deferred-squads-swap) | {{ facts.vaultSizes.deferredSquadsSwap }} B | {{ fmt(facts.vaultWorstCaseCu.deferredSquadsSwap) }} | `PUBLIC_DELEGATE \| AUTO_CLOSE` | `ready_slot` + bound Pyth & Jupiter + strict `guardSignerGroup` |
| [Pyth stop-loss intent](#pyth-stop-loss-intent) | {{ facts.vaultSizes.pythStopLossIntent }} B | {{ fmt(facts.vaultWorstCaseCu.pythStopLossIntent) }} | `PUBLIC_DELEGATE \| AUTO_CLOSE` | Atomic DvP + native linear `OP_DUTCH_BOUNTY` solver auction |

## AI agent payment vault {#ai-agent-payment-vault}

**Source:** `clients/js/examples/ai-agent-payment-vault.ts` · `fixtures/ai-agent-payment-vault.hex` (**{{ facts.vaultSizes.aiAgentPaymentVault }} B**, `1` CPI, measured **{{ fmt(facts.cu.runAsGrantAiAgent) }} CU** in Mollusk).

A user wallet or hardware wallet (`owner`) funds a zero-rent `PolicyVault` PDA and issues a private grant (`delegate = agentPubkey`) with `16 B` of inline `grant.state` (`[windowStartTs: i64, spentInWindow: u64]`).

### Bound parameters (`56 B`, committed in `grant.bound_params_hash`)

| Offset | Type | Field | Enforced rule |
| ---: | --- | --- | --- |
| `0` | `u64` | `perTxCapLamports` | `0 < amount <= perTxCapLamports` |
| `8` | `u64` | `dailyCapLamports` | Rolling window total `<= dailyCapLamports` |
| `16` | `i64` | `windowSeconds` | Window duration (such as `86_400` for 24 hours) |
| `24` | `pubkey` | `allowedRecipient` | `recipient` must match this exact address |

### Template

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
  step,
  vaultSystemTransfer,
} from '@jac0xb/ballista';

const amount = expression.input('amount');
const vault = account.fixed('vault');
const recipient = account.fixed('recipient');

export const aiAgentPaymentVault = defineTemplate({
  emitEvent: true,
  inputs: { amount: { type: 'u64' } },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    vault: { vaultSigner: true, writable: true },
    recipient: { writable: true },
  },
  steps: [
    step.require(expression.greaterThan(amount, expression.u64(0)), 'amountIsPositive'),
    step.require(expression.lessThanOrEqual(amount, expression.readBoundParam(0, 'u64')), 'withinPerTxCap'),
    step.require(
      expression.equal(expression.accountKey('recipient'), expression.readBoundParam(24, 'pubkey')),
      'recipientMatchesBound',
    ),
    ...grantDailyLimit({
      spendAmount: amount,
      dailyLimit: expression.readBoundParam(8, 'u64'),
      windowSeconds: expression.readBoundParam(16, 'i64'),
      stateOffset: 0,
      name: 'daily',
    }),
    step.let('vaultBefore', expression.accountField(vault, 'lamports'), 'snapshotVaultBefore'),
    vaultSystemTransfer({
      systemProgram: account.fixed('systemProgram'),
      from: vault,
      to: recipient,
      lamports: amount,
      label: 'payFromVault',
    }),
    step.require(
      expression.equal(
        expression.subtract(expression.variable('vaultBefore'), expression.accountField(vault, 'lamports')),
        amount,
      ),
      'exactVaultDebit',
    ),
  ],
});

export const compiled = compileTemplate(aiAgentPaymentVault, {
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
    .step(step::require(input("amount").lte(read_bound_param(0, ReadType::U64))).label("withinPerTxCap"))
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
    .step(step::let_("vaultBefore", lamports("vault")).label("snapshotVaultBefore"))
    .step(vault_system_transfer("systemProgram", "vault", "recipient", input("amount")).label("payFromVault"))
    .step(
        step::require((var("vaultBefore") - lamports("vault")).eq(input("amount")))
            .label("exactVaultDebit"),
    );

let compiled = ai_agent_vault.compile_immutable()?;
```

:::

### Lifecycle flow

1. **Create grant (`CreateGrant`):** `owner` passes `delegate = agentPubkey`, `stateLength = 16`, and `boundParamsHash = hashBoundParams(encodeAiAgentBoundParams(...))`.
2. **Agent spends (`RunAsGrant`):** The agent signs `RunAsGrant` with `boundParams` and `inputs: { amount }`. Ballista checks `perTxCap`, updates the rolling window branchlessly via `OP_SELECT`, invokes `System::Transfer` signed by `vault`, and confirms the exact lamport debit.
3. **Revoke or rescue:** `owner` can halt the agent immediately with `RevokeGrant` (`10`), reclaim grant rent with `CloseGrant` (`11`), or sweep funds out anytime with `VaultOwnerInvoke` (`13`).

## Deferred Squads swap ("Sign Monday, Swap Wednesday") {#deferred-squads-swap}

**Source:** `clients/js/examples/deferred-squads-swap.ts` · `fixtures/deferred-squads-swap.hex` (**{{ facts.vaultSizes.deferredSquadsSwap }} B**, `1` CPI, measured **60,528 CU** end-to-end with Jupiter v6 + Meteora DLMM + Pyth + Lighthouse trailer in an 868 B mainnet-snapshot transaction).

A Squads v4 multisig cannot execute a swap inside Monday's proposal because Jupiter routes expire within seconds. Instead, Squads (`owner = Squads Vault PDA`, with a separate relayer as `payer`) approves one `CreateGrant` on Monday with:

- `maxRuns = 1`
- `flags = GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`
- `readySlot = wednesdaySlot` and `expiryTs = deadline`
- `boundParamsHash` committing the exact swap terms below.

### Bound parameters (`88 B`)

| Offset | Type | Field | Enforced rule |
| ---: | --- | --- | --- |
| `0` | `u64` | `inAmount` | Exact input tokens sold from `sourceAta` |
| `8` | `u64` | `minBps` | Minimum fill in basis points of Pyth fair value (e.g. `9_900` = max 1% slippage) |
| `16` | `i64` | `maxOracleAgeSeconds` | Maximum Pyth publish age in seconds |
| `24` | `pubkey` | `pythFeedId` | Required 32-byte Pyth feed ID |
| `56` | `pubkey` | `daoDestAta` | DAO destination ATA that must receive all proceeds |

### Key template steps

```ts
// 1. Bind destination ATA, vault source ownership, and mints.
step.require(expression.equal(expression.accountKey('daoDestAta'), expression.readBoundParam(56, 'pubkey')), 'daoDestMatchesBound');
step.require(
  expression.equal(expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'), expression.accountKey('vault')),
  'sourceOwnedByVault',
);

// 2. Verify Pyth PriceUpdateV2 (`Full`, bound feedId, fresh, positive price).
step.require(expression.equal(expression.accountData(account.fixed('priceUpdate'), PYTH.feedId, 'pubkey'), expression.readBoundParam(24, 'pubkey')), 'priceIsBoundFeed');
step.require(
  expression.lessThanOrEqual(
    expression.subtract(expression.clockUnixTimestamp(), expression.accountData(account.fixed('priceUpdate'), PYTH.publishTime, 'i64')),
    expression.readBoundParam(16, 'i64'),
  ),
  'oracleIsFresh',
);

// 3. Inspect Jupiter routeArgs: zero platform fee and exact bound inAmount.
step.require(expression.equal(expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'), expression.u64(0)), 'zeroPlatformFee');
step.require(expression.equal(expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(JUPITER_ROUTE_TAIL_LENGTH)), 'u64'), expression.variable('inAmount')), 'routeInAmountMatchesBound');

// 4. Strict vault group scan (no allowSignerWritable) preserves CAP_NO_UNSCANNED_GROUPS.
step.guardSignerGroup({
  group: 'routeAccounts',
  signer: account.fixed('vault'),
  allowed: [account.fixed('sourceAta'), account.fixed('daoDestAta')],
  label: 'guardRouteAccounts',
});

// 5. Vault-signed Jupiter v6 swap + post-swap oracle floor check.
step.invokeVaultSigned({
  program: account.fixed('jupiter'),
  accounts: [
    { account: account.fixed('tokenProgram'), signer: false, writable: false },
    { account: account.fixed('vault'), vaultSigner: true, writable: false },
    { account: account.fixed('sourceAta'), signer: false, writable: true },
    { account: account.fixed('daoDestAta'), signer: false, writable: true },
  ],
  accountGroup: 'routeAccounts',
  data: [data.literal(JUPITER_ROUTE), data.encode('bytes', routeArgs)],
  label: 'swapFromVault',
});
```

On Wednesday after `readySlot`, any keeper fetches a fresh Jupiter route and calls `RunAsGrant` (optionally with a Lighthouse post-condition trailer). After verifying exact `inAmount` sold and decimal-scaled Pyth minimum output, `AUTO_CLOSE_ON_EXHAUST` closes `grant_pda` and refunds 100% of its rent straight back to the Squads Vault PDA. If the window expires unfilled, anyone can sweep the rent back to the Squads Vault via `CloseGrant`.

## Pyth stop-loss intent (`OP_DUTCH_BOUNTY`) {#pyth-stop-loss-intent}

**Source:** `clients/js/examples/pyth-stop-loss-intent.ts` · `fixtures/pyth-stop-loss-intent.hex` (**{{ facts.vaultSizes.pythStopLossIntent }} B**, `3` CPIs, measured **{{ fmt(facts.cu.runAsGrantDutchBounty) }} CU** for the Dutch-bounty kernel in Mollusk).

An owner creates a single-use `PUBLIC_DELEGATE | AUTO_CLOSE_ON_EXHAUST` grant committing a Pyth stop-loss trigger, delivery-versus-payment amounts, and a linear Dutch-auction solver bounty schedule.

### Bound parameters (`88 B`)

| Offset | Type | Field | Enforced rule |
| ---: | --- | --- | --- |
| `0` | `pubkey` | `pythFeedId` | Required Pyth feed ID |
| `32` | `i64` | `triggerPrice` | Activates only when `0 < price <= triggerPrice` |
| `40` | `i64` | `maxOracleAgeSeconds` | Maximum Pyth publish age in seconds |
| `48` | `u64` | `minOutputAmount` | Minimum tokens solver must deliver to `vaultDestAta` |
| `56` | `u64` | `minBountyLamports` | Starting SOL bounty at `grant.ready_slot` |
| `64` | `u64` | `maxBountyLamports` | Maximum SOL bounty after `bountyDurationSlots` |
| `72` | `u64` | `bountyDurationSlots` | Linear ramp duration in slots (`0` pays `maxBountyLamports` immediately) |
| `80` | `u64` | `sellAmount` | Exact tokens released from `vaultSourceAta` to solver |

### Key template steps

```ts
// 1. Bind solver to the active RunAsGrant caller and check Pyth stop-loss trigger.
step.require(expression.equal(expression.accountKey('solver'), expression.grantCaller()), 'solverIsGrantCaller');
step.require(expression.lessThanOrEqual(expression.variable('oraclePrice'), expression.readBoundParam(32, 'i64')), 'stopLossTriggered');

// 2. Atomic DvP: solver delivers minOutputAmount; vault releases sellAmount.
tokenTransfer({
  tokenProgram: account.fixed('tokenProgram'),
  source: account.fixed('solverSourceAta'),
  destination: account.fixed('vaultDestAta'),
  authority: solver,
  amount: expression.variable('minOut'),
  label: 'solverDeliversOutput',
});
vaultTokenTransfer({
  tokenProgram: account.fixed('tokenProgram'),
  source: account.fixed('vaultSourceAta'),
  destination: account.fixed('solverDestAta'),
  authority: vault,
  amount: expression.variable('sellAmount'),
  label: 'vaultReleasesSoldTokens',
});

// 3. Verify both post-settlement token deltas before paying any solver bounty.
step.require(
  expression.greaterThanOrEqual(
    expression.subtract(balanceOf('vaultDestAta'), expression.snapshot('vaultDestBefore')),
    expression.variable('minOut'),
  ),
  'vaultReceivedMinOutput',
);
step.require(
  expression.equal(
    expression.subtract(expression.snapshot('vaultSourceBefore'), balanceOf('vaultSourceAta')),
    expression.variable('sellAmount'),
  ),
  'vaultSoldExactAmount',
);

// 4. Compute deterministic linear Dutch-auction bounty from grant.ready_slot and pay solver.
step.let(
  'bounty',
  expression.dutchBounty(
    expression.readBoundParam(56, 'u64'),
    expression.readBoundParam(64, 'u64'),
    expression.readBoundParam(72, 'u64'),
  ),
  'computeDutchBounty',
);
vaultSystemTransfer({
  systemProgram: account.fixed('systemProgram'),
  from: vault,
  to: solver,
  lamports: expression.variable('bounty'),
  label: 'paySolverBounty',
});
```

Solvers compete on timing: waiting raises the bounty linearly toward `maxBountyLamports`, while executing early secures the fill before another solver takes it. Once filled, `AUTO_CLOSE_ON_EXHAUST` zeroes the grant account and returns its rent to `owner`.

[Policy vaults & grants guide](/guide/policy-vaults) · [All examples](/examples/) · [Ballista Studio](/guide/studio)
