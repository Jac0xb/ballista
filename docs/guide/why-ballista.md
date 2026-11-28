# Why Ballista?

Ballista gives Solana teams **Zero-Deploy, Zero-Audit Trust Compression**. Compile a multi-step workflow or delegation policy into compact `BVM2` bytecode once — or run it ephemerally with zero rent — and let wallets, Squads multisigs, AI agents, and solvers verify its safety guarantees on chain before signing.

**Ballista is not a multisig.** Every [`PolicyVault`](/guide/policy-vaults) has **one `owner`** (an EOA, hardware wallet, or Squads v4 Vault PDA). Ballista is the programmable execution and outcome firewall that plugs into wallets and multisigs.

::: warning Pre-release & unaudited
`BVM2` (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a pre-release devnet and localnet build, **not yet deployed to mainnet**. No third party has audited the program, formal specs, Studio, or SDKs. [Details](/guide/security#audit-status)

<AuditFund />
:::

Most Solana workflows start as client scripts that stitch instructions together. When logic must react to live chain state or delegate bounded authority, teams usually deploy a custom Solana program — paying for rent, maintenance, and an independent audit just to ship a few dozen lines of policy glue.

Ballista replaces that custom helper program with one verifiable execution kernel. Your workflow becomes bounded `BVM2` bytecode stamped with a machine-verifiable `CapabilityManifest`.

## What a plain transaction cannot say

Batching independent instructions is not the reason to use Ballista. Thirty plain SOL transfers fit in one transaction with zero VM overhead.

The reason is **what a static transaction cannot express**. Solana locks instruction data when a transaction is signed, so a plain transaction cannot move *whatever balance arrived*, repay *exactly what a swap produced*, enforce an AI agent's rolling 24-hour cap, execute a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty. A `BVM2` template executes inside Frame 1, reads live accounts, and decides:

- [Policy vaults, grants & intents](/guide/policy-vaults): delegate bounded authority via zero-rent `PolicyVault` PDAs, 100%-closable `GrantAccount`s, `OP_DUTCH_BOUNTY` solver auctions, and an unconditional `VaultOwnerInvoke` escape hatch.
- [Amounts read at run time](/guide/runtime-values): read a balance or swap delta, then spend exactly that amount.
- [Conditional calls and `if`/`else`](/guide/conditional): branch cleanly on live state or skip optional CPIs without reverting.
- [Loops over rows and counts](/guide/loops): process batches with carried totals and early `breakIf` exit.
- [Stateless Merkle allowlists](/guide/merkle-allowlists): enforce caller allowlists and per-user caps with `SHA256` + `VERIFY_MERKLE` at zero rent.
- [Safety guardrails](/guide/guardrails): pin 2 owners and 8-byte Anchor discriminators, guard forwarded groups against signer drain (`GUARD_SIGNER_GROUP`), revalidate accounts after CPIs, and revert atomically if any post-check fails.

## Why `BVM2` + Lighthouse v2 matters for signers

Even when you trust your own code, **wallets and multisigs have to trust what they sign**:

- **On-chain `CapabilityManifest`, `RunChecked`, and Strict Vault Gate:** Every stored template records verified safety flags (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, `CAP_VAULT_ELIGIBLE`), static worst-case VM CU (`<= 400,000`), and deterministic `callee_set_hash`. `RunChecked` enforces payload hashes and safety bits on chain before step 0, and vault templates must satisfy all six `CAP_VAULT_ELIGIBLE` requirements at finalization.
- **Caller-attached Lighthouse v2 post-condition trailers:** Traditional guards like Lighthouse v1 spend extra instructions and a rent-bearing memory account to store pre-execution balances. In Ballista `BVM2`, callers append up to 16 post-conditions (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) directly onto `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` inside Frame 1 with zero extra rent.
- **Deterministic disassembly & upgraded Ballista Studio:** Both SDKs produce byte-identical disassembly. [Ballista Studio](/guide/studio) renders any `BVM2` payload or `GrantAccount` hex into a Linear-Spine `Flow` canvas, a 1-click wire-free `Stack` view, and **Action-First Natural Language** signing reports.

## What it costs {#cost}

Ballista charges no protocol fee. You pay standard Solana transaction fees, optional refundable rent for stored templates or active grants, and the VM's compute units on each run. Rent is 5,080 lamports per byte plus 128 bytes of Solana account metadata (`getMinimumBalanceForRentExemption` returns the current rate).

- **Zero rent for `RunInline` and `PolicyVault` PDAs:** Small workflows run ephemerally via [`RunInline`](/guide/inline-and-trailers) with **0 lamports of rent**. Every `PolicyVault` PDA is System-owned with **0 bytes of data** and **0 rent lockup**.
- **Refundable rent for stored templates and grants:**
  - A stored template holds a 128-byte v3 header plus payload: `(128 + 128 + payloadBytes) × 5,080` lamports. Every one of the 12 flagship protocol templates (526–920 B) and all 3 flagship Policy Vault templates (336–840 B) uploads in **one transaction**. Stored templates are **closable by default** (`CloseTemplate` refunds 100% of rent) unless created `immutable: true`.
  - A `GrantAccount` holds a 200-byte header plus `0..=128` bytes of inline state (`200..=328 B`), and is **100% closable** via `CloseGrant` (owner anytime, or permissionlessly after `expiry_ts` with rent returned to `owner`) or `AUTO_CLOSE_ON_EXHAUST`.
- **Compute units:** Measured on the Phase 2 `BVM2` SBF build (`308,696 B`, `0` stack warnings, `0` `__multi3`/`__udivti3`) in Mollusk (`benches/compute_units.md`, `fixtures/cu-*.json`): **642 CU** empty run, **2,881 CU** single transfer (**3,399 CU** with a 2-rule Lighthouse v2 trailer), **2,205 CU** empty `RunInline`, **46,158 CU** 30-row payroll (**0.00 CU/row** delta vs Commit 1), **8,648 CU** 30-row sum, **5,599 CU** 30-pass count loop; and for Policy Vaults: **4,648 CU** `CreateGrant` (16 B state), **8,606 CU** `RunAsGrant` AI agent payment vault, **3,814 CU** `RunAsGrant` Dutch bounty (**366 CU** marginal `OP_DUTCH_BOUNTY`), **2,190 CU** `VaultOwnerInvoke` escape hatch, **1,103 CU** `RevokeGrant`, and **1,226 CU** `CloseGrant`.

## When to write your own program {#boundary}

Ballista orchestrates existing programs and single-owner Policy Vaults in bounded steps; it is not a general smart-contract language. Write your own program when you need:

- **Multisig or multi-party governance:** Ballista is not a multisig. Use Squads v4 as the single `owner` of a `PolicyVault`, or build a custom governance program for threshold approval logic.
- **Pooled custody or large shared state:** Each `PolicyVault` isolates one `(owner, policy_template, salt)` and each `GrantAccount` stores at most `128 B` of inline state. Build a custom program for orderbooks, AMM pools, or unbounded shared tables.
- **More than 64 accounts:** Solana caps transaction locks at 64 accounts total; see [Limits](/reference/limits#transaction-ceilings).
- **Deep CPI routes past 5 frames:** A Ballista run executes in Frame 1, so invoked programs start at Frame 2 of Solana's 5-frame call depth. Use [compile-time module inlining](/guide/composition) instead of nested Ballista CPIs so composition costs 0 extra frames.
- **Unbounded work:** Every loop has a fixed static maximum (`worst_case_vm_cu <= 400,000`).

::: tip A rule of thumb
If your workflow is a bounded sequence of program calls, live account reads, branches, outcome guards, or single-owner delegated policies — and you want wallets and multisigs to read and verify it before signing — it belongs in Ballista.
:::
