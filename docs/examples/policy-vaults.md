<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Policy Vault examples

Three flagship `PolicyVault` templates showing how one unified primitive handles delegated AI agent spending, deferred Squads execution, and permissionless stop-loss intents.

All three templates compile byte-for-byte identically in TypeScript and Rust, satisfy all six Strict Vault Gate requirements (`CAP_VAULT_ELIGIBLE`), and upload in one `CreateTemplate` transaction even when a protocol fee `treasury` account is attached (`<= 891 B` v0 / `893 B` legacy). See [Policy vaults & grants](/guide/policy-vaults) for the conceptual architecture, lifecycle instructions, creation fees, and security boundaries.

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

<<< @/../clients/js/examples/docs/guides.ts#policy-vault-daily-limit [TypeScript]

<<< @/../clients/rust/examples/docs_guides.rs#policy-vault-daily-limit [Rust]

:::

### Lifecycle flow

1. **Create grant (`CreateGrant`):** `owner` passes `delegate = agentPubkey`, `stateLength = 16`, `boundParamsHash = hashBoundParams(encodeAiAgentBoundParams(...))`, and `feeTreasury` if `FeeConfig` charges a non-zero grant fee (default `0.002 SOL`; `0` when uninitialized).
2. **Agent spends (`RunAsGrant`):** The agent signs `RunAsGrant` (`0` protocol fee) with `boundParams` and `inputs: { amount }`. Ballista checks `perTxCap`, updates the rolling window branchlessly via `OP_SELECT`, invokes `System::Transfer` signed by `vault`, and confirms the exact lamport debit.
3. **Revoke or rescue:** `owner` can halt the agent immediately with `RevokeGrant` (`10`), reclaim grant rent with `CloseGrant` (`11`), or sweep funds out anytime with `VaultOwnerInvoke` (`13`), all at `0` protocol fee.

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

<<< @/../clients/js/examples/docs/guides.ts#deferred-squads-swap-steps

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

<<< @/../clients/js/examples/docs/guides.ts#pyth-stop-loss-steps

Solvers compete on timing: waiting raises the bounty linearly toward `maxBountyLamports`, while executing early secures the fill before another solver takes it. Once filled, `AUTO_CLOSE_ON_EXHAUST` zeroes the grant account and returns its rent to `owner`.

[Policy vaults & grants guide](/guide/policy-vaults) · [All examples](/examples/) · [Ballista Studio](/guide/studio)
