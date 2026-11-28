# Why Ballista?

Ballista gives Solana teams **Zero-Deploy, Zero-Audit Trust Compression**: compile a multi-step workflow into compact, statically verifiable `BVM2` bytecode once—or ship it ephemerally with zero rent—and let callers, wallets, and multisigs verify its safety guarantees on chain before signing.

::: warning Pre-release & unaudited
`BVM2` (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a pre-release devnet and localnet build, **not yet deployed to mainnet**. No third party has audited the program or SDKs. [Details](/guide/security#audit-status)

<AuditFund />
:::

Most Solana workflows start as client scripts that stitch instructions together. When logic must react to live chain state, teams usually reach for a custom Solana program—paying for deployment, rent, maintenance, and an independent audit just to orchestrate a few dozen lines of glue.

Ballista replaces that custom helper program with one audited (once released), non-custodial execution kernel. Your workflow becomes inspectable, bounded `BVM2` bytecode with a machine-verifiable `CapabilityManifest`.

## What a plain transaction cannot say

Batching independent instructions is not the reason to use Ballista. Thirty plain SOL transfers fit in a single transaction with no VM overhead.

The reason is **what a static transaction cannot express**. Solana locks instruction data when the transaction is signed, so a plain transaction cannot move *whatever balance arrived*, repay *exactly what a swap produced*, branch on an oracle's live exponent, skip an already-done step, or cap total spend across a basket. A `BVM2` template executes inside Frame 1, reads live accounts, and decides:

- [Amounts read at run time](/guide/runtime-values): read a balance or swap delta, then spend exactly that amount.
- [Conditional calls and `if`/`else`](/guide/conditional): branch cleanly on live state or skip optional CPIs without reverting.
- [Loops over rows and counts](/guide/loops): process batches with carried totals and early `breakIf` exit.
- [Stateless Merkle allowlists](/guide/merkle-allowlists): enforce caller allowlists and per-user caps with `SHA256` + `VERIFY_MERKLE` at zero rent.
- [Safety guardrails](/guide/guardrails): pin 2 owners and 8-byte Anchor discriminators, guard forwarded groups against signer drain (`GUARD_SIGNER_GROUP`), revalidate accounts after CPIs, and revert atomically if any post-check fails.

## Why `BVM2` + Lighthouse v2 matters for signers

Even when you trust your own code, **wallets and multisigs have to trust what they sign**:

- **On-chain `CapabilityManifest` and `RunChecked`:** Every stored template records its verified safety flags (`CAP_ALL_PROGRAMS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`), static worst-case VM CU (`<= 400,000`), and deterministic `callee_set_hash`. `RunChecked` enforces the payload hash and required capability flags on chain before instruction 0 runs.
- **Caller-attached Lighthouse v2 post-condition trailers:** Traditional guards like Lighthouse v1 spend extra instructions and a rent-bearing memory account to store pre-execution balances. In Ballista `BVM2`, callers append up to 16 post-conditions (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) straight onto `Run`, `RunChecked`, or `RunInline`—safely bounding even untrusted templates inside Frame 1 with zero extra rent.
- **Deterministic disassembly & Ballista Studio:** Both SDKs produce byte-identical disassembly, and [Ballista Studio](/guide/studio) turns any `BVM2` payload into a visual flowchart and plain-English signing report with Squads v4 readiness checks.

## What it costs {#cost}

Ballista charges no protocol fee. You pay standard Solana transaction fees, optional refundable rent if you store a template, and the VM's compute units on each run. Rent is 5,080 lamports per byte plus 128 bytes of Solana account metadata (`getMinimumBalanceForRentExemption` returns the current rate).

- **Zero rent with `RunInline`:** Small workflows (up to ~250–400 bytes in v0 transactions, and up to 4,096 bytes in v1 transactions) run ephemerally via [`RunInline`](/guide/inline-and-trailers) with **0 lamports of rent**.
- **Refundable rent for stored templates:** A stored template account holds a 128-byte v3 header (80-byte base + 48-byte `CapabilityManifest`) plus the compiled payload: `(128 + 128 + payloadBytes) × 5,080` lamports. The 188-byte [Getting started](/guide/getting-started) template needs **2,255,520 lamports (~0.0023 SOL)**; every one of the 12 flagship protocol templates compiles under 958 bytes and uploads in **one transaction**.
- **Zero permanent rent traps:** Stored templates are **closable by default** (`CloseTemplate` refunds 100% of rent to the creator). Opt into `immutable: true` only when third parties or multisigs require permanent lock-in. Permanent, unclosable `RegistryEntry` accounts have been removed completely.
- **Compute units:** Measured against the optimized `BVM2` SBF build in Mollusk (`benches/compute_units.md`, `fixtures/cu-*.json`): **653 CU** empty run, **2,851 CU** single transfer (**3,376 CU** with a 2-rule Lighthouse v2 trailer; **357 CU** marginal per SOL post-condition, **0 CU** when unused), **2,066 CU** empty `RunInline` (**5,443 CU** inline transfer), **46,110 CU** 30-row payroll (beating `BVM1`'s 46,435 CU), **8,741 CU** 30-row sum (−15.6% vs `BVM1`), **105 CU/member** for `GUARD_SIGNER_GROUP`, and **966 CU** for a 4-level Merkle proof (**0.00 CU/iter** loop register snapshot overhead).

## When to write your own program {#boundary}

Ballista orchestrates existing programs in bounded steps; it is not a general smart-contract language. Write your own program for:

- **Custody or PDA signing:** Ballista never holds resting assets and never signs a template's CPIs; see [Signing](/guide/trust-model#signing).
- **Mutable protocol-owned state:** Ballista has no resting state between runs. Use [stateless Merkle allowlists](/guide/merkle-allowlists) for allowlists/caps, or pair Ballista with a dedicated state program for counters, nonces, or orderbooks.
- **More than 64 accounts:** Solana caps transaction locks at 64 accounts total (leaving at most 61–63 runtime accounts); see [Limits](/reference/limits#transaction-ceilings).
- **Deep CPI routes past 5 frames:** A Ballista run executes in Frame 1, so invoked programs start at Frame 2 of Solana's 5-frame call depth. Use [compile-time module inlining](/guide/composition) instead of nested Ballista CPIs so composition costs 0 extra frames.
- **Unbounded work or signerless automation:** Every loop has a fixed static maximum (`worst_case_vm_cu <= 400,000`), and every run requires transaction signers or downstream delegate authorities.

::: tip A rule of thumb
If your workflow is a bounded sequence of program calls, live account reads, branches, and guards that relies on existing signers—and you want wallets to read and verify it before signing—it belongs in Ballista.
:::
