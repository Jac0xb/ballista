<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Why Ballista?

Ballista lets you turn multi-step Solana workflows and spending rules into small, verified programs called templates. You store a template once (or run a small one inline with zero rent), and wallets, Squads multisigs, AI agents, and solvers can inspect exactly what it does before signing.

::: warning Pre-release & unaudited
Ballista (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is unaudited, upgradeable, and not on mainnet. Build from this repository to test locally or on devnet. [Security details](/guide/security#audit-status)

<AuditFund />
:::

Most Solana workflows start as client scripts that stitch instructions together. When logic must react to live account state or delegate a bounded budget, teams usually write and audit a custom Solana program just to ship a few dozen lines of policy glue.

Ballista replaces that custom helper program with one verified runtime. Every stored template carries a machine-readable safety summary stamped on chain.

## What a plain transaction cannot say

Batching independent instructions is not the reason to use Ballista. Thirty plain SOL transfers fit in one transaction with zero VM overhead.

A plain Solana transaction locks its instruction data before signing. It cannot move whatever balance arrived, repay what a swap produced, cap an AI agent's rolling 24-hour spend, run a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty. A Ballista template runs inside Frame 1, reads live accounts, and decides:

- [Expressions & branching](/guide/expressions): read live balances and swap deltas, run checked 64- and 128-bit math, and branch with `step.if` or conditional `when` calls.
- [Loops & batching](/guide/loops): process batch rows or runtime counts with carried totals and `breakIf` early exit.
- [Accounts, CPIs & composition](/guide/accounts-and-cpis): forward dynamic account groups safely and inline reusable protocol modules with zero extra CPI frames.
- [Guards & assertions](/guide/guardrails): pin dual token owners and 8-byte Anchor discriminators, guard forwarded groups against signer drain, revalidate accounts mid-run, check PDAs/ATAs, and verify stateless Merkle allowlists.
- [Policy vaults & grants](/guide/policy-vaults): isolate a budget in a zero-rent `PolicyVault`, issue revocable permission slips (`GrantAccount`s) with caps and expiry, and keep an unconditional `VaultOwnerInvoke` escape hatch for the owner.

## Why verification matters for signers

Even when you trust your own client code, wallets and multisigs need proof of what they are signing:

- **On-chain `CapabilityManifest` and `RunChecked`:** Every stored template records verified safety flags (pinned programs, pinned reads, no self-reentry, no clock branches, guarded account groups, immutability, and vault eligibility), a static worst-case compute bound (`<= 400,000 CU`), and a `callee_set_hash`. Callers use [`RunChecked`](/guide/trust-model#run-checked) to enforce the payload hash and required safety bits before step 0 runs.
- **Caller-attached post-condition trailers:** Callers can append up to 16 SOL, token, owner, authority, or data assertions directly onto `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` inside Frame 1 with zero extra rent. See [Post-condition trailers](/guide/template-lifecycle#post-condition-trailers).
- **Deterministic disassembly and Ballista Studio:** Both SDKs produce byte-identical disassembly. [Ballista Studio](/guide/studio) renders raw bytecode, `GrantAccount`, and `FeeConfig` hex into a `Flow` canvas, a wire-free `Stack` editor, and plain-English signing reports.

## What it costs {#cost}

Running templates and grants is **permanently free** (`0` protocol fee). Only creating a stored template or creating a grant carries a small flat SOL fee when the singleton [`FeeConfig`](/guide/template-lifecycle#protocol-creation-fees) account is initialized.

- **Zero protocol fee on execution and cleanup:** `Run`, `RunChecked`, `RunInline`, `RunAsGrant`, `VaultOwnerInvoke`, `BeginTemplate`, `WriteTemplateChunk`, `CancelTemplate`, `CloseTemplate`, `RevokeGrant`, and `CloseGrant` always charge `0` protocol fee.
- **Flat SOL creation fees (`FeeConfig`):**
  - `CreateTemplate` and `FinalizeTemplate`: default **`0.01 SOL`** (`10,000,000` lamports), hard-capped at `0.1 SOL`.
  - `CreateGrant`: default **`0.002 SOL`** (`2,000,000` lamports), hard-capped at `0.02 SOL`.
  - When `FeeConfig` is uninitialized (such as a fresh local validator), effective creation fees are `0`. Failed creations roll back atomically and charge `0` fee. Creation fees sent to `treasury` are non-refundable, while account rent remains refundable on close.
- **Zero rent for `RunInline` and `PolicyVault` PDAs:** Small workflows run ephemerally via [`RunInline`](/guide/template-lifecycle#run-inline) with zero rent. Every `PolicyVault` PDA is System-owned with `0` bytes of data and `0` rent.
- **Refundable rent for stored templates and grants:** Solana rent is `5,080` lamports per byte plus `128` bytes of account metadata (`getMinimumBalanceForRentExemption` returns the live rate).
  - A stored template holds a 128-byte header plus its payload: `(128 + 128 + payloadBytes) × 5,080` lamports. Stored templates default to closable (`CloseTemplate` refunds 100% of rent) unless created with `immutable: true`.
  - A `GrantAccount` holds a 200-byte header plus `0..=128` bytes of inline state (`200..=328 B`) and is always closable via `CloseGrant` or `AUTO_CLOSE_ON_EXHAUST`.
- **Compute units:** Live Mollusk measurements (`fixtures/cu-ceilings.json`, detailed in `benches/compute_units.md`):
  - Direct runs: **{{ fmt(facts.cu.emptyRun) }} CU** empty run, **{{ fmt(facts.cu.singleTransfer) }} CU** single transfer (**{{ fmt(facts.cu.singleTransferTrailer) }} CU** with a 2-rule Lighthouse trailer), **{{ fmt(facts.cu.inlineEmpty) }} CU** empty `RunInline`, **{{ fmt(facts.cu.payrollBatch) }} CU** 30-row payroll.
  - Policy vaults and grants: **{{ fmt(facts.cu.createGrantAiAgent) }} CU** `CreateGrant` (16 B state), **{{ fmt(facts.cu.runAsGrantAiAgent) }} CU** AI agent `RunAsGrant`, **{{ fmt(facts.cu.runAsGrantDutchBounty) }} CU** Dutch-bounty `RunAsGrant`, **{{ fmt(facts.cu.vaultOwnerInvoke) }} CU** `VaultOwnerInvoke`, **{{ fmt(facts.cu.revokeGrant) }} CU** `RevokeGrant`, and **{{ fmt(facts.cu.closeGrant) }} CU** `CloseGrant`.

## When to write your own program {#boundary}

Ballista runs bounded sequences of program calls and single-owner Policy Vaults. It is not a general smart-contract language. Write a custom Solana program when you need:

- **Multisig or threshold governance:** Use Squads v4 as the single `owner` of a `PolicyVault`, or build a custom governance program for threshold approval logic.
- **Pooled custody or large shared state:** Each `PolicyVault` isolates one `(owner, policy_template, salt)` and each `GrantAccount` stores at most `128 B` of inline state. Build a custom program for orderbooks, AMM pools, or unbounded shared tables.
- **More than 64 accounts:** Solana caps transaction locks at 64 accounts total; see [Limits](/reference/limits#transaction-ceilings).
- **Deep CPI routes past 5 frames:** A Ballista run executes in Frame 1, so invoked programs start at Frame 2 of Solana's 5-frame depth limit. Use [compile-time module inlining](/guide/accounts-and-cpis#compile-time-composition) instead of nested Ballista CPIs so composition costs zero extra frames.
- **Unbounded work:** Every loop has a fixed static ceiling, and static worst-case VM compute must stay within `400,000 CU`.

::: tip Rule of thumb
If your workflow is a bounded sequence of program calls, live account reads, branches, outcome guards, or single-owner delegated policies, and you want wallets and multisigs to verify it before signing, it belongs in Ballista.
:::
