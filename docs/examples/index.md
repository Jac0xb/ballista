<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
</script>

# Examples

Complete `BVM2` templates you can copy, grouped by what they do. All three Policy Vault templates fit inside one `CreateTemplate` transaction even with a protocol fee `treasury` attached (`<= 891 B` v0), and all twelve protocol templates fit inside one legacy transaction without a `treasury` (`<= 926 B`).

New to Ballista? [Getting started](/guide/getting-started) walks through one template from definition to a run. To understand the building blocks, read [Expressions & branching](/guide/expressions), [Loops & batching](/guide/loops), [Guards & assertions](/guide/guardrails), [Lifecycle, `RunInline` & trailers](/guide/template-lifecycle), and [Policy vaults & grants](/guide/policy-vaults). You can also inspect and edit templates visually in [Ballista Studio](/guide/studio).

## Policy Vault templates {#policy-vaults}

[Three flagship Policy Vault templates](/examples/policy-vaults) combine zero-rent `PolicyVault` PDAs, closable `GrantAccount`s, `CAP_VAULT_ELIGIBLE` safety guarantees, and an unconditional `VaultOwnerInvoke` escape hatch:

| Recipe | Size | What it does | Plain transaction? |
| --- | ---: | --- | --- |
| [AI agent payment vault](/examples/policy-vaults#ai-agent-payment-vault) | {{ facts.vaultSizes.aiAgentPaymentVault }} B | Enforce per-tx cap, branchless rolling 24 h cap in 16 B `grant.state`, and pinned recipient | No |
| [Deferred Squads swap](/examples/policy-vaults#deferred-squads-swap) | {{ facts.vaultSizes.deferredSquadsSwap }} B | Sign Monday in Squads, let any keeper run a Pyth-checked Jupiter swap Wednesday, auto-close grant | No |
| [Pyth stop-loss intent](/examples/policy-vaults#pyth-stop-loss-intent) | {{ facts.vaultSizes.pythStopLossIntent }} B | Permissionless stop-loss DvP settlement with native linear `OP_DUTCH_BOUNTY` solver auction | No |

## Protocol templates {#live-protocols}

[Twelve flagship protocol templates](/examples/protocols/) integrate Jupiter, Kamino, Orca, pump.fun, and Pyth, or settle a trade against an off-chain Ed25519 quote. Every template compiles to **{{ facts.protocolMinBytes }}–{{ facts.protocolMaxBytes }} bytes**, pins Anchor discriminators and dual `[SPL Token, Token-2022]` owners, and guards forwarded account groups with `guardSignerGroup`.

They run locally in LiteSVM against protocol programs and accounts copied from mainnet. Ballista (`BLSTAm...`) is unaudited, upgradeable, and not on mainnet; build from source to test locally or on devnet.

## Pattern cookbook

The **Plain transaction?** column shows whether ordinary instructions can achieve the same guarantee:

- **Yes:** ordinary instructions in one transaction do the same work. A template adds static verification, a readable [`CapabilityManifest`](/guide/trust-model#capability-manifest), and optional zero-rent [`RunInline`](/guide/template-lifecycle#run-inline) execution.
- **Yes, weaker:** plain instructions can send the same calls, but an invariant enforced on chain by the template is left to the transaction builder.
- **No:** no plain transaction can express it, because a branch, amount, or guard depends on live account state read during execution.

### Composition

Templates that call multiple programs in sequence with runtime checks between calls, or inline reusable modules at compile time with zero extra CPI frames.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Swap then deposit](/examples/composition#swap-then-deposit) | Swap, require a minimum output, then deposit | Yes, weaker |
| [Claim then distribute](/examples/composition#claim-then-distribute) | Claim rewards once, then pay each recipient the same amount | Yes |
| [Fallback route](/examples/composition#primary-or-fallback-route) | Run one of two routes based on a runtime condition | Yes, weaker |
| [Time-gated governance](/examples/composition#time-gated-governance-execution) | Execute only once a proposal is approved and its timelock has passed | No |
| [Keeper crank](/examples/composition#bounded-keeper-crank) | Run the same maintenance instruction across many accounts | Yes |
| [Compile-time module inlining](/examples/composition#compile-time-module-inlining) | Reuse sub-workflows inside one template with zero extra CPI frames | No |
| [Run another template](/examples/composition#run-another-template) | Invoke another template via CPI and read its return data | No |

### Payments

Templates that pay out SOL with enforced split math, deadlines, and reserve floors.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Revenue split](/examples/payments#basis-point-revenue-split) | Split an amount by basis points, losing nothing to rounding | Yes, weaker |
| [Weighted rewards](/examples/payments#index-weighted-rewards) | Pay the first recipient `1 × base`, the second `2 × base`, and so on | Yes, weaker |
| [Deadline refund](/examples/payments#deadline-refund) | Refund only at or before a deadline | Yes, weaker |
| [Reserve-preserving sweep](/examples/payments#reserve-preserving-sweep) | Move SOL up to a cap without dropping below a reserve | Yes, weaker |

### Token accounts

Templates that create, pay into, close, and check SPL Token and Token-2022 accounts.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Create then transfer](/examples/token-accounts#assert-create-then-transfer) | Check each recipient's ATA address, create it if missing, then pay | Yes |
| [Token payroll](/examples/token-accounts#existing-account-token-payroll) | Pay many existing token accounts | Yes |
| [Conditional ATA setup](/examples/token-accounts#conditional-ata-setup) | Create an ATA only if it doesn't exist yet | Yes |
| [Close empty accounts](/examples/token-accounts#close-empty-token-accounts) | Close each account whose balance is zero | Yes, weaker |
| [Exact token debit](/examples/token-accounts#exact-token-debit) | Check that the transfer debited exactly the stated amount | Yes, weaker |
