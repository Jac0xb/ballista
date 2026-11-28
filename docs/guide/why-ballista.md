<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Why Ballista?

Ballista compiles multi-step Solana workflows and delegation policies into compact, statically verified `BVM2` bytecode. You upload a template once, or run small bytecode inline with zero rent, and wallets, Squads multisigs, AI agents, and solvers can verify what it does before signing.

**Ballista is not a multisig.** Every [`PolicyVault`](/guide/policy-vaults) has one `owner`: an EOA, a hardware wallet, or a Squads v4 Vault PDA. Ballista plugs into existing wallets and multisigs to enforce on-chain rules, scoped grants, and post-execution checks.

::: warning Pre-release & unaudited
Ballista (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a pre-release devnet and localnet build, not yet on mainnet. No third party has audited the program, formal specs, Studio, or SDKs. [Security details](/guide/security#audit-status)

<AuditFund />
:::

Most Solana workflows start as client scripts that stitch instructions together. When logic must react to live chain state or delegate bounded spending authority, teams usually build and audit a custom Solana program just to ship a few dozen lines of policy glue.

Ballista replaces that custom helper program with one verifiable execution runtime. Every template carries a machine-verifiable `CapabilityManifest` stamped on chain.

## What a plain transaction cannot say

Batching independent instructions is not the reason to use Ballista. Thirty plain SOL transfers fit in one transaction with zero VM overhead.

A plain Solana transaction locks its instruction data when it is signed. It cannot move whatever balance arrived, repay what a swap produced, enforce an AI agent's rolling 24-hour cap, run a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty. A `BVM2` template runs inside Frame 1, reads live accounts, and decides:

- [Expressions & branching](/guide/expressions): read live balances and swap deltas, run checked 64- and 128-bit math, and branch with `step.if` or conditional `when` calls.
- [Loops & batching](/guide/loops): process batch rows or runtime counts with carried totals and `breakIf` early exit.
- [Accounts, CPIs & composition](/guide/accounts-and-cpis): forward dynamic account groups safely and inline reusable protocol modules with zero extra CPI frames.
- [Guards & assertions](/guide/guardrails): pin dual token owners and 8-byte Anchor discriminators, guard forwarded groups against signer drain, revalidate accounts mid-run, check PDAs/ATAs, and verify stateless Merkle allowlists.
- [Policy vaults & grants](/guide/policy-vaults): delegate bounded SOL and token execution through zero-rent `PolicyVault` PDAs, closable `GrantAccount`s, `OP_DUTCH_BOUNTY`, and an unconditional `VaultOwnerInvoke` escape hatch.

## Why verification matters for signers

Even when you trust your own client code, wallets and multisigs have to trust what they sign:

- **On-chain `CapabilityManifest`, `RunChecked`, and Strict Vault Gate:** Every stored template stores verified safety flags (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, `CAP_VAULT_ELIGIBLE`), a static worst-case VM compute bound (`<= 400,000 CU`), and a `callee_set_hash`. [`RunChecked`](/guide/trust-model#run-checked) enforces payload hashes and safety bits before step 0, and vault policies must pass all six `CAP_VAULT_ELIGIBLE` checks at finalization.
- **Caller-attached Lighthouse post-condition trailers:** Callers can append up to 16 post-conditions (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, and more) directly onto `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` inside Frame 1 with zero extra instructions and zero rent. See [Lighthouse post-condition trailers](/guide/template-lifecycle#post-condition-trailers).
- **Deterministic disassembly and Ballista Studio:** Both SDKs produce byte-identical disassembly. [Ballista Studio](/guide/studio) renders raw `BVM2` payloads and `GrantAccount` hex into a `Flow` canvas, a wire-free `Stack` editor, and plain-English signing reports.

## What it costs {#cost}

Ballista charges no protocol fee. You pay standard Solana transaction fees, optional refundable rent for stored templates or active grants, and the VM's compute units on each run. Solana rent is `5,080` lamports per byte plus `128` bytes of account metadata (`getMinimumBalanceForRentExemption` returns the live rate).

- **Zero rent for `RunInline` and `PolicyVault` PDAs:** Small workflows run ephemerally via [`RunInline`](/guide/template-lifecycle#run-inline) with zero rent. Every `PolicyVault` PDA is System-owned with `0` bytes of data and `0` rent.
- **Refundable rent for stored templates and grants:**
  - A stored template holds a 128-byte header plus its payload: `(128 + 128 + payloadBytes) × 5,080` lamports. All {{ facts.protocolExamples }} protocol templates ({{ facts.protocolMinBytes }}–{{ facts.protocolMaxBytes }} B) and all three flagship Policy Vault templates ({{ facts.vaultSizes.aiAgentPaymentVault }}–{{ facts.vaultSizes.deferredSquadsSwap }} B) upload in one transaction. Stored templates default to closable (`CloseTemplate` refunds 100% of rent) unless created with `immutable: true`.
  - A `GrantAccount` holds a 200-byte header plus `0..=128` bytes of inline state (`200..=328 B`) and is always closable via `CloseGrant` or `AUTO_CLOSE_ON_EXHAUST`.
- **Compute units:** Live Mollusk measurements (`fixtures/cu-ceilings.json`, detailed in `benches/compute_units.md`):
  - Direct runs: **{{ fmt(facts.cu.emptyRun) }} CU** empty run, **{{ fmt(facts.cu.singleTransfer) }} CU** single transfer (**{{ fmt(facts.cu.singleTransferTrailer) }} CU** with a 2-rule Lighthouse trailer), **{{ fmt(facts.cu.inlineEmpty) }} CU** empty `RunInline`, **{{ fmt(facts.cu.payrollBatch) }} CU** 30-row payroll.
  - Policy vaults and grants: **{{ fmt(facts.cu.createGrantAiAgent) }} CU** `CreateGrant` (16 B state), **{{ fmt(facts.cu.runAsGrantAiAgent) }} CU** AI agent `RunAsGrant`, **{{ fmt(facts.cu.runAsGrantDutchBounty) }} CU** Dutch-bounty `RunAsGrant`, **{{ fmt(facts.cu.vaultOwnerInvoke) }} CU** `VaultOwnerInvoke`, **{{ fmt(facts.cu.revokeGrant) }} CU** `RevokeGrant`, and **{{ fmt(facts.cu.closeGrant) }} CU** `CloseGrant`.

## When to write your own program {#boundary}

Ballista runs bounded sequences of program calls and single-owner Policy Vaults. It is not a general smart-contract language. Write a custom Solana program when you need:

- **Multisig or threshold governance:** Ballista is not a multisig. Use Squads v4 as the single `owner` of a `PolicyVault`, or build a custom governance program for threshold approval logic.
- **Pooled custody or large shared state:** Each `PolicyVault` isolates one `(owner, policy_template, salt)` and each `GrantAccount` stores at most `128 B` of inline state. Build a custom program for orderbooks, AMM pools, or unbounded shared tables.
- **More than 64 accounts:** Solana caps transaction locks at 64 accounts total; see [Limits](/reference/limits#transaction-ceilings).
- **Deep CPI routes past 5 frames:** A Ballista run executes in Frame 1, so invoked programs start at Frame 2 of Solana's 5-frame depth limit. Use [compile-time module inlining](/guide/accounts-and-cpis#compile-time-composition) instead of nested Ballista CPIs so composition costs zero extra frames.
- **Unbounded work:** Every loop has a fixed static ceiling, and static worst-case VM compute must stay within `400,000 CU`.

::: tip Rule of thumb
If your workflow is a bounded sequence of program calls, live account reads, branches, outcome guards, or single-owner delegated policies, and you want wallets and multisigs to verify it before signing, it belongs in Ballista.
:::
