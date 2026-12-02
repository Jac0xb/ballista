# Ballista

Ballista lets you turn multi-step Solana workflows and spending rules into small, verified programs called templates. Instead of writing and auditing a custom Solana program for every workflow, you compile a template once (or run it inline with zero rent) and let wallets, Squads multisigs, AI agents, and solvers inspect what it can do before signing.

[Documentation](https://ballista.sh/) · [Getting started](https://ballista.sh/guide/getting-started) · [Policy vaults](https://ballista.sh/guide/policy-vaults) · [How it works](https://ballista.sh/guide/mental-model) · [Ballista Studio](https://ballista.sh/guide/studio) · [Examples](https://ballista.sh/examples/)

> [!WARNING]
> **Pre-release, unaudited, not on mainnet.** The program (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is unaudited, upgradeable, and not deployed to mainnet. Build from this repository to test locally or on devnet, and do not use it with real mainnet funds until independent audits finish and an immutable release is deployed. [Security details](https://ballista.sh/guide/security#audit-status)

## Why Ballista exists

A plain Solana transaction locks its instruction data before signing. It cannot spend whatever balance arrived, repay what a swap produced, cap an AI agent's rolling 24-hour spend, run a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty.

Teams usually build and audit a one-off Solana program for each workflow. Ballista replaces that glue code with one verified runtime:

- **Verified templates (`BVM2`).** A template declares its accounts, inputs, checks, loops, and program calls in a compact 42-opcode bytecode format. A linear-time verifier proves termination, type safety, and a worst-case compute bound (`<= 400,000 CU`) before the template can run.
- **PolicyVaults and Grants.** Delegate bounded SOL or token authority to an AI agent, keeper, or solver without handing over your wallet key. A `PolicyVault` is a zero-rent isolated pocket of funds with one owner (an EOA, hardware wallet, or Squads v4 Vault PDA). A `Grant` is a revocable, closable permission slip setting caps, expiry, delegate, and up to 128 bytes of counter state. The owner always keeps `VaultOwnerInvoke`, an unconditional escape hatch to rescue funds directly. See [Policy vaults & grants](https://ballista.sh/guide/policy-vaults).
- **On-chain safety manifests and `RunChecked`.** Finalizing a stored template stamps a 48-byte `CapabilityManifest` recording pinned programs, read safety, immutability, and worst-case compute. Callers use `RunChecked` to enforce the exact payload hash and required safety flags on chain before step 0 runs. See [Trust & capabilities](https://ballista.sh/guide/trust-model).
- **Post-condition trailers.** Wallets and routers can append up to 16 balance, debit, owner, authority, or data checks directly onto any run (`Run`, `RunChecked`, `RunInline`, or `RunAsGrant`) inside Frame 1, with zero extra rent. See [Post-condition trailers](https://ballista.sh/guide/template-lifecycle#post-condition-trailers).
- **Zero-fee execution, flat SOL creation fees.** Every execution (`Run`, `RunChecked`, `RunInline`, `RunAsGrant`, `VaultOwnerInvoke`), chunk upload, cancellation, revocation, and close is permanently free (`0` protocol fee). Creating a stored template or a grant charges a small flat SOL fee when the singleton `FeeConfig` account is initialized (defaults: `0.01 SOL` per template, `0.002 SOL` per grant; hard-capped in code at `0.1 SOL` and `0.02 SOL`; `0` when uninitialized on localnet). Stored templates default to closable (`CloseTemplate` refunds 100% of account rent), and small workflows run rent-free via `RunInline`.
- **Ballista Studio.** Inspect and edit templates visually, paste raw bytecode, `TemplateAccount`, `GrantAccount`, or `FeeConfig` hex, and read plain-English signing reports across 16 built-in templates in [Ballista Studio](studio/).

## What a template can do

- [Expressions & branching](https://ballista.sh/guide/expressions): read live balances and account fields, run checked 64- and 128-bit math, and branch with `step.if` or conditional `when` calls.
- [Loops & batching](https://ballista.sh/guide/loops): iterate over batch rows or runtime counts with carried totals and `breakIf` early exit.
- [Accounts, CPIs & composition](https://ballista.sh/guide/accounts-and-cpis): declare account pins, forward dynamic account groups safely, and inline reusable protocol modules with zero extra CPI frames.
- [Guards & assertions](https://ballista.sh/guide/guardrails): enforce deadlines, oracle bands, `guardSignerGroup` anti-drain checks, `revalidateAccount`, PDA/ATA checks, and stateless Merkle allowlists.
- [Lifecycle, `RunInline` & trailers](https://ballista.sh/guide/template-lifecycle): upload closable or immutable templates, run small bytecode inline at zero rent, configure protocol creation fees, and attach post-conditions.
- [Policy vaults & grants](https://ballista.sh/guide/policy-vaults): delegate bounded SOL and token execution to AI agents, keepers, and solvers with an unconditional owner escape hatch.
- [Trust & capabilities](https://ballista.sh/guide/trust-model): inspect verified `CapabilityManifest` flags and enforce them on chain with `RunChecked`.
- [Ballista Studio](https://ballista.sh/guide/studio): edit templates visually, inspect raw bytecode, `GrantAccount`, or `FeeConfig` hex, and review plain-English signing previews.

The [examples](https://ballista.sh/examples/) include three [Policy Vault templates](https://ballista.sh/examples/policy-vaults), payment and token-account recipes, composition patterns, and [twelve protocol templates](https://ballista.sh/examples/protocols/) for Jupiter, Kamino, Orca, pump.fun, Pyth, and Ed25519.

## Example

This template pays creditors in order from whatever a treasury holds above `reserve`, read while the transaction runs.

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

`carry` passes `remaining` across rows with zero snapshot copies, and `when` skips transfers once funds run out. See [Loops & batching](https://ballista.sh/guide/loops#waterfall-until-the-money-runs-out) for full imports, the Rust version, and the run builder. For delegated execution, see the [AI agent payment vault example](https://ballista.sh/examples/policy-vaults#ai-agent-payment-vault).

## When to write your own program instead

Ballista supports two authority models:

1. **Direct runs (`Run`, `RunChecked`, `RunInline`):** Non-custodial. Ballista holds no funds and never signs CPIs.
2. **Scoped Policy Vaults (`RunAsGrant` + `VaultOwnerInvoke`):** Single-owner isolated vaults gated by the Strict Vault Gate, with up to 128 B of inline grant state and an unconditional owner escape hatch.

Write a custom Solana program when you need:

- multi-party governance or threshold custody (plug Squads v4 in as a vault `owner` instead);
- pooled liquidity or shared protocol state larger than 128 B per grant;
- more than Solana's 64-account transaction limit or 5-frame CPI depth;
- unbounded loops or execution without a transaction submitter.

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

Or open Ballista Studio locally with zero validator setup:

```bash
node studio/build.mjs
open studio/dist/index.html
# or serve locally: python3 -m http.server -d studio/dist 4173
```

[Getting started](https://ballista.sh/guide/getting-started) walks through the same five steps in a standalone project.

## Contributing

Run these commands from the repository root after `pnpm install`.

| Command | What it does |
| --- | --- |
| `pnpm test` | Run Rust core/property tests and TypeScript SDK tests |
| `pnpm check` | Run Rust checks, SDK typecheck and tests, and a docs build |
| `pnpm build:program` | Build the on-chain SBF program (see [benches/compute_units.md](benches/compute_units.md) for measured CU and binary metrics) |
| `pnpm build:sdk` | Build the TypeScript SDK (`@jac0xb/ballista`) |
| `pnpm test:integration` | Run the Mollusk SBF integration suite (`build:program` first) |
| `pnpm fixtures` | Regenerate shared compiler fixtures |
| `node studio/build.mjs` | Build the standalone Ballista Studio static bundle (`studio/dist/`) |
| `pnpm docs:dev` | Serve the documentation site locally |

## Repository layout

- `programs/ballista`: on-chain Pinocchio SBF program implementing all 16 instructions (`0..=15`), verifier, interpreter, Lighthouse post-conditions, Policy Vaults, and `FeeConfig` creation fees.
- `common`: wire format, zero-copy parsers (`TemplateAccount`, `GrantAccount`, `FeeConfig`), linear-time verifier, deterministic disassembler, trailer codec, and `#![forbid(unsafe_code)]` security kernel (`common/src/kernel.rs`).
- `clients/js`, `clients/rust`: TypeScript (`@jac0xb/ballista`) and Rust (`ballista-sdk`) SDKs with runnable examples, Policy Vault helpers, fee-config builders, and compile-time protocol adapters.
- `studio`: standalone visual editor with `Flow` and `Stack` views, plain-English signing previews, `GrantAccount` and `FeeConfig` decoding, and 16 built-in templates.
- `tests/ballista`, `tests/protocols`: Mollusk SBF integration tests and LiteSVM protocol tests against mainnet snapshots.
- `specs`, `kani`, `certora`, `fuzz`, `fuzz-executor`: canonical 39-invariant formal specification ([specs/INVARIANTS.md](specs/INVARIANTS.md)), formal verification suites (52 host-verified Kani CBMC harnesses, 92 Certora CVLR rules, 38 formal-spec security mutants; see [kani/README.md](kani/README.md) and [certora/README.md](certora/README.md)), and fuzzers.
- `benches`: compute-unit benchmarks ([benches/compute_units.md](benches/compute_units.md)) and engineering changelog ([benches/CHANGELOG.md](benches/CHANGELOG.md)).
- `docs`: source of [ballista.sh](https://ballista.sh/).

## License

[MIT](LICENSE)
