# Ballista

Ballista is a programmable execution and outcome firewall for Solana (`BVM2` + Lighthouse v2 + Policy Vaults). Instead of deploying and auditing a custom helper program for every workflow or delegation policy, you compile a bounded, statically verifiable template once — or run it inline with zero rent — and let wallets, Squads multisigs, AI agents, and solvers verify exactly what it can do before signing.

**Ballista is not a multisig.** Every `PolicyVault` has **one `owner`** (an EOA, hardware wallet, or Squads v4 Vault PDA). Ballista plugs into existing wallets and multisigs to enforce on-chain rules, scoped grants, and post-execution outcome checks. Ballista is a public good: MIT licensed, with no protocol fee.

[Documentation](https://ballista.sh/) · [Getting started](https://ballista.sh/guide/getting-started) · [Policy vaults](https://ballista.sh/guide/policy-vaults) · [How it works](https://ballista.sh/guide/mental-model) · [Ballista Studio](https://ballista.sh/guide/studio) · [Examples](https://ballista.sh/examples/)

> [!WARNING]
> **Pre-release, unaudited, not yet on mainnet.** `BVM2` (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a pre-release devnet and localnet build. No third party has audited the program, formal specs, Studio, or SDKs. Do not deploy real funds to mainnet until independent audits complete and an immutable release is published. [Details](https://ballista.sh/guide/security#audit-status)

## Why Ballista exists

A plain Solana transaction fixes its instruction data at signing time. It cannot spend *whatever balance arrived*, repay *exactly what a swap produced*, enforce an AI agent's rolling 24-hour cap, execute a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty.

Teams normally build and audit a custom Solana program for each of those workflows. Ballista delivers **Zero-Deploy, Zero-Audit Trust Compression**:

- **Bounded, verifiable bytecode (`BVM2`).** A compact 4-byte-aligned ISA with **42 orthogonal opcodes**, 4 typed register banks, and a linear-time static verifier that proves a worst-case VM compute bound (`<= 400,000 CU`) before any run. All 12 mainnet protocol templates and all 3 flagship Policy Vault templates compile under 958 bytes and upload in one transaction.
- **Scoped delegation via `PolicyVault` + `GrantAccount` + `VaultOwnerInvoke`.** One unified primitive powers AI agent wallets (`336 B`), deferred Squads execution (*"Sign Monday, Swap Wednesday"*, `840 B`), and permissionless Pyth stop-loss intents with native `OP_DUTCH_BOUNTY` (`702 B`). Every `PolicyVault` PDA is System-owned with **0 data and 0 rent**, every `GrantAccount` (`200 B` header + `0..=128 B` state) is **100% closable**, every vault template must pass the **Strict Vault Gate (`CAP_VAULT_ELIGIBLE`)**, and `owner` keeps an unconditional **`VaultOwnerInvoke`** escape hatch.
- **On-chain `CapabilityManifest` and `RunChecked`.** Every finalized template stores a 48-byte manifest of verified safety guarantees (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, `CAP_VAULT_ELIGIBLE`) and a deterministic `callee_set_hash`. Callers pin payload hashes and capability flags on chain with `RunChecked`.
- **Zero permanent rent traps.** Stored templates default to closable (`CloseTemplate` refunds 100% of rent), with opt-in `IMMUTABLE` lock-in when needed. Small workflows run ephemerally via zero-rent `RunInline`. Every `GrantAccount` closes on owner request, permissionlessly after expiry (rent returned strictly to `owner`), or automatically via `AUTO_CLOSE_ON_EXHAUST`.
- **Caller-attached Lighthouse v2 post-condition trailers.** Wallets and routers append up to 16 post-conditions (`SOL_MIN_DELTA`, `SOL_MAX_DEBIT`, `TOKEN_MIN_DELTA`, `TOKEN_MAX_DEBIT`, `TOKEN_AUTHORITY_UNCHANGED`, `ACCOUNT_OWNER_IS`, `ACCOUNT_DATA_EQ`) to any `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` inside Frame 1.
- **Signing transparency & upgraded Ballista Studio.** Deterministic disassembly (`disassembleTemplate` / `disassemble`) and [Ballista Studio](studio/) turn raw `BVM2` bytecode and `GrantAccount` hex into a Linear-Spine `Flow` canvas, a 1-click wire-free `Stack` editor, and **Action-First Natural Language** signing reports across 16 built-in templates.

## What a template can do

- [Policy vaults, grants & intents](https://ballista.sh/guide/policy-vaults): delegate bounded SOL/token spending to AI agents, schedule deferred Squads swaps, and settle permissionless intents with `OP_DUTCH_BOUNTY`.
- [Amounts read at run time](https://ballista.sh/guide/runtime-values): read a balance, then spend it.
- [Conditional calls and `if`/`else`](https://ballista.sh/guide/conditional): branch on live state or skip optional calls cleanly.
- [Loops over rows and counts](https://ballista.sh/guide/loops): iterate over batch rows or runtime counts, with early `breakIf` exit.
- [Stateless Merkle allowlists](https://ballista.sh/guide/merkle-allowlists): gate callers and per-user caps with `SHA256` + `VERIFY_MERKLE` at zero rent.
- [Safety guardrails](https://ballista.sh/guide/guardrails): enforce deadlines, oracle bands, `GUARD_SIGNER_GROUP` anti-drain checks, mid-run `revalidateAccount`, and post-call balance deltas.
- [Capability manifests & `RunChecked`](https://ballista.sh/guide/capabilities): inspect and enforce safety flags on chain before step 0.
- [`RunInline` & Lighthouse trailers](https://ballista.sh/guide/inline-and-trailers): run ephemeral bytecode with zero rent and attach wallet-side outcome guards.
- [Compile-time module composition](https://ballista.sh/guide/composition): inline reusable adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) with zero extra SVM CPI frames.
- [Ballista Studio](https://ballista.sh/guide/studio): Linear-Spine `Flow` + wire-free `Stack` toggle, Action-First natural-language signing reports, `GrantAccount` hex decoding, and a 16-template library (`126/126` Vitest tests).

The [examples](https://ballista.sh/examples/) cover payments, token accounts, composition, [twelve protocol templates](https://ballista.sh/examples/protocols/) (Jupiter, Kamino, Orca, pump.fun, Pyth, Ed25519), and three flagship [Policy Vault templates](https://ballista.sh/guide/policy-vaults).

## Example

This template pays creditors in priority order from what a treasury holds above a reserve, read while the transaction runs.

```ts
export const waterfallUntilTheMoneyRunsOut = defineTemplate({
  inputs: { reserve: { type: 'u64' } },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    treasury: { signer: true, writable: true },
  },
  batch: {
    maxIterations: 8,
    minIterations: 1,
    row: { creditor: { writable: true } },
    rowInputs: { owed: { type: 'u64' } },
  },
  steps: [
    step.let(
      'remaining',
      expression.subtract(expression.accountField(account.fixed('treasury'), 'lamports'), expression.input('reserve')),
    ),
    step.forEach(
      [
        step.let('pay', expression.min(expression.variable('remaining'), expression.rowInput('owed'))),
        systemTransfer({
          systemProgram: account.fixed('systemProgram'),
          from: account.fixed('treasury'),
          to: account.iteration('creditor'),
          lamports: expression.variable('pay'),
          when: expression.greaterThan(expression.variable('pay'), expression.u64(0)),
        }),
        step.assign('remaining', expression.subtract(expression.variable('remaining'), expression.variable('pay'))),
      ],
      { carry: ['remaining'] },
    ),
  ],
});
```

`carry` passes `remaining` from row to row with zero per-pass snapshot copies, and `when` skips transfers once funds run out. The [Loops guide](https://ballista.sh/guide/loops#waterfall-until-the-money-runs-out) has the full imports, Rust version, and run builder. For a vault-delegated example, see [AI Agent Payment Vault](https://ballista.sh/guide/policy-vaults#1-tamper-proof-ai-agent-wallet-336-b).

## When to write your own program instead

Ballista supports two clear authority boundaries:

1. **Direct runs (`Run`, `RunChecked`, `RunInline`):** Strictly non-custodial. Ballista holds no funds and never signs CPIs (`invoke_bounded(..., &[])`).
2. **Scoped Policy Vaults (`RunAsGrant` + `VaultOwnerInvoke`):** Single-owner isolated vaults (`["vault", owner, policy_template, salt]`) gated by `CAP_VAULT_ELIGIBLE` with up to `128 B` of inline per-grant state and an unconditional owner escape hatch.

Write your own Solana program when you need:

- multi-party governance or M-of-N threshold custody (use Squads v4 as the vault `owner` instead);
- pooled liquidity or shared protocol state larger than `128 B` per grant;
- more than Solana's 64-account transaction lock limit or 5-frame CPI depth;
- unbounded loops or off-chain compute without a transaction submitter.

See [When to write your own program](https://ballista.sh/guide/why-ballista#boundary).

## Try it

Neither the program nor the SDKs are published yet, so build them from this repository. You need the [Solana CLI](https://solana.com/docs/intro/installation), Rust, and (for TypeScript and Studio) Node.js 22+ and pnpm.

```bash
git clone https://github.com/Jac0xb/ballista.git && cd ballista
cargo build-sbf --manifest-path programs/ballista/Cargo.toml
solana-test-validator --reset \
  --bpf-program BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR target/deploy/ballista.so
```

In a second terminal, upload a template, run it, and decode a failed run:

```bash
pnpm install && pnpm build:sdk
pnpm --dir clients/js exec tsx examples/start/getting-started.ts           # TypeScript
cargo run --manifest-path clients/rust/examples/getting-started/Cargo.toml  # or Rust
```

Or open **Ballista Studio** directly in your browser (static offline bundle, zero server required):

```bash
node studio/build.mjs
open studio/dist/index.html
# or serve locally: python3 -m http.server -d studio/dist 4173
```

[Getting started](https://ballista.sh/guide/getting-started) walks through the same five steps and sets up a standalone project.

## Contributing

Run these from the repository root after `pnpm install`.

| Command | What it does |
| --- | --- |
| `pnpm test` | Rust core/property tests and TypeScript SDK tests |
| `pnpm check` | Rust check, SDK typecheck and tests, and a docs build |
| `pnpm build:program` | Build the onchain `BVM2` SBF program (`308,696 B`, 0 stack warnings, 0 `__multi3`/`__udivti3`) |
| `pnpm build:sdk` | Build the TypeScript SDK (`@jac0xb/ballista`) |
| `pnpm test:integration` | Run the Mollusk SBF integration suite (`build:program` first) |
| `pnpm fixtures` | Regenerate shared `BVM2` compiler fixtures |
| `node studio/build.mjs` | Build the standalone Ballista Studio static bundle (`studio/dist/`) |
| `pnpm docs:dev` | Serve the documentation site locally |

## Repository layout

- `programs/ballista`: the onchain `BVM2` + Lighthouse v2 + Policy Vaults program, built with Pinocchio (`308,696 B`, 14 instructions `0..=13`, 91 errors).
- `common`: wire format, parser, linear-time verifier, deterministic disassembler, trailer codec, `GrantAccount` codec, and `#![forbid(unsafe_code)]` security kernel (`common/src/kernel.rs`) shared by the program, Rust SDK, Kani, and Certora.
- `clients/js`, `clients/rust`: the TypeScript (`@jac0xb/ballista`) and Rust (`ballista-sdk`) SDKs, with runnable examples, Phase 2 Policy Vault helpers, and compile-time protocol adapters.
- `studio`: **Ballista Studio** — zero-dependency visual editor with Linear-Spine `Flow` (default) + 1-click wire-free `Stack` toggle, Action-First Natural Language signing reports, `GrantAccount` hex decoder, and a 16-template library (6 Starter + 3 Policy Vaults & Intents + 6 Advanced DeFi + 1 Security Demo — all 15 official templates `READY`; `126/126` Vitest tests).
- `tests/ballista`, `tests/protocols`: Mollusk SBF integration tests and LiteSVM protocol tests against mainnet snapshots.
- `kani`, `certora`, `fuzz`, `fuzz-executor`: migrated `BVM2` + Phase 2 formal verification suites (**19 Kani harnesses** with full symbolic `Address` aliasing and 17 offline mirrors; **54 Certora CVLR rules** across 4 `v1.54` confs with `-solanaAssertOnPanic true` and 4 KiB SBF-clean build; host `cargo kani` and cloud `certoraSolanaProver` runs pending before mainnet) and fuzzing.
- `docs`: the source of [ballista.sh](https://ballista.sh/).

## License

[MIT](LICENSE)
