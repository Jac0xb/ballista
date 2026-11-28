# Ballista

Ballista is a programmable execution engine and outcome firewall for Solana. Instead of deploying a custom helper program for every workflow or delegation policy, you compile a bounded `BVM2` template once (or run it inline with zero rent) and let wallets, Squads multisigs, AI agents, and solvers verify what it can do before signing.

**Ballista is not a multisig.** Every `PolicyVault` has one `owner`: an EOA, a hardware wallet, or a Squads v4 Vault PDA. Ballista plugs into existing wallets and multisigs to enforce on-chain rules, scoped grants, and post-execution checks. It is MIT-licensed and charges no protocol fee.

[Documentation](https://ballista.sh/) · [Getting started](https://ballista.sh/guide/getting-started) · [Policy vaults](https://ballista.sh/guide/policy-vaults) · [How it works](https://ballista.sh/guide/mental-model) · [Ballista Studio](https://ballista.sh/guide/studio) · [Examples](https://ballista.sh/examples/)

> [!WARNING]
> **Pre-release, unaudited, not on mainnet.** The devnet and localnet build (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is unaudited and upgradeable. Do not use it with real mainnet funds until independent audits finish and an immutable release is deployed. [Security details](https://ballista.sh/guide/security#audit-status)

## Why Ballista exists

A plain Solana transaction locks its instruction data at signing time. It cannot spend whatever balance arrived, repay what a swap produced, enforce an AI agent's rolling 24-hour cap, run a Squads swap on Wednesday after Monday approval, or pay a Dutch-auction solver bounty.

Teams usually write and audit a custom Solana program for each workflow. Ballista replaces those one-off programs with one verifiable execution runtime:

- **Bounded, statically verified bytecode (`BVM2`).** A compact 4-byte-aligned ISA with 42 opcodes and four typed register banks. A linear-time verifier proves termination, type safety, and a worst-case VM compute bound (`<= 400,000 CU`) before any run. Every protocol and Policy Vault example compiles below the single-transaction upload limit.
- **Scoped delegation (`PolicyVault` + `GrantAccount` + `VaultOwnerInvoke`).** One primitive covers AI agent spending limits, deferred Squads swaps (*"Sign Monday, Swap Wednesday"*), and permissionless stop-loss intents with native `OP_DUTCH_BOUNTY`. Every `PolicyVault` PDA is System-owned with 0 bytes of data and 0 rent. Every `GrantAccount` (200 B header + up to 128 B state) is closable, every vault policy must pass the Strict Vault Gate (`CAP_VAULT_ELIGIBLE`), and the `owner` keeps an unconditional `VaultOwnerInvoke` escape hatch.
- **On-chain `CapabilityManifest` and `RunChecked`.** Finalization stamps a 48-byte manifest into the template header recording verified safety guarantees (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, `CAP_VAULT_ELIGIBLE`) and a `callee_set_hash`. Callers pin payload hashes and required flags on chain with `RunChecked`.
- **No permanent rent traps.** Stored templates default to closable (`CloseTemplate` refunds 100% of rent), with opt-in `immutable: true` when signers require permanent lock-in. Small workflows run ephemerally via zero-rent `RunInline`. Every `GrantAccount` closes on owner request, after expiry (refunding strictly to `owner`), or automatically via `AUTO_CLOSE_ON_EXHAUST`.
- **Caller-attached Lighthouse post-condition trailers.** Wallets and routers append up to 16 post-conditions (`SOL_MIN_DELTA`, `SOL_MAX_DEBIT`, `TOKEN_MIN_DELTA`, `TOKEN_MAX_DEBIT`, `TOKEN_AUTHORITY_UNCHANGED`, `ACCOUNT_OWNER_IS`, `ACCOUNT_DATA_EQ`) to any `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` inside Frame 1 with zero extra rent.
- **Signing transparency and Ballista Studio.** Deterministic disassembly and [Ballista Studio](studio/) turn raw `BVM2` bytecode and `GrantAccount` hex into a `Flow` canvas, a wire-free `Stack` editor, and plain-English signing reports across 16 built-in templates.

## What a template can do

- [Expressions & branching](https://ballista.sh/guide/expressions): read live balances and account fields, run checked 64- and 128-bit math, and branch with `step.if` or conditional `when` calls.
- [Loops & batching](https://ballista.sh/guide/loops): iterate over batch rows or runtime counts with carried totals and `breakIf` early exit.
- [Accounts, CPIs & composition](https://ballista.sh/guide/accounts-and-cpis): declare account pins, forward dynamic account groups safely, and inline reusable protocol modules with zero extra CPI frames.
- [Guards & assertions](https://ballista.sh/guide/guardrails): enforce deadlines, oracle bands, `guardSignerGroup` anti-drain checks, `revalidateAccount`, PDA/ATA checks, and stateless Merkle allowlists.
- [Lifecycle, `RunInline` & trailers](https://ballista.sh/guide/template-lifecycle): upload closable or immutable templates, run small bytecode inline at zero rent, and attach Lighthouse post-conditions.
- [Policy vaults & grants](https://ballista.sh/guide/policy-vaults): delegate bounded SOL and token execution to AI agents, keepers, and solvers with an unconditional owner escape hatch.
- [Trust & capabilities](https://ballista.sh/guide/trust-model): inspect verified `CapabilityManifest` flags and enforce them on chain with `RunChecked`.
- [Ballista Studio](https://ballista.sh/guide/studio): edit templates visually, inspect raw bytecode or `GrantAccount` hex, and review plain-English signing previews.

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

`carry` passes `remaining` across rows with zero snapshot copies, and `when` skips transfers once funds run out. See the [Loops & batching guide](https://ballista.sh/guide/loops#waterfall-until-the-money-runs-out) for full imports, the Rust version, and the run builder. For delegated execution, see the [AI agent payment vault example](https://ballista.sh/examples/policy-vaults#ai-agent-payment-vault).

## When to write your own program instead

Ballista supports two clear authority models:

1. **Direct runs (`Run`, `RunChecked`, `RunInline`):** Non-custodial. Ballista holds no funds and never signs CPIs.
2. **Scoped Policy Vaults (`RunAsGrant` + `VaultOwnerInvoke`):** Single-owner isolated vaults (`["vault", owner, policy_template, salt]`) gated by `CAP_VAULT_ELIGIBLE`, with up to 128 B of inline grant state and an unconditional owner escape hatch.

Write a custom Solana program when you need:

- multi-party governance or threshold custody (use Squads v4 as the vault `owner` instead);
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

- `programs/ballista`: on-chain Pinocchio SBF program implementing the 14 instructions, verifier, interpreter, Lighthouse post-conditions, and Policy Vaults.
- `common`: wire format, zero-copy parsers, linear-time verifier, deterministic disassembler, trailer codec, `GrantAccount` codec, and `#![forbid(unsafe_code)]` security kernel (`common/src/kernel.rs`).
- `clients/js`, `clients/rust`: TypeScript (`@jac0xb/ballista`) and Rust (`ballista-sdk`) SDKs with runnable examples, Policy Vault helpers, and compile-time protocol adapters.
- `studio`: standalone visual editor with `Flow` and `Stack` views, plain-English signing previews, `GrantAccount` decoding, and 16 built-in templates.
- `tests/ballista`, `tests/protocols`: Mollusk SBF integration tests and LiteSVM protocol tests against mainnet snapshots.
- `kani`, `certora`, `fuzz`, `fuzz-executor`: formal verification suites (see [kani/README.md](kani/README.md) and [certora/README.md](certora/README.md)) and fuzzers.
- `benches`: compute-unit benchmarks ([benches/compute_units.md](benches/compute_units.md)) and engineering changelog ([benches/CHANGELOG.md](benches/CHANGELOG.md)).
- `docs`: source of [ballista.sh](https://ballista.sh/).

## License

[MIT](LICENSE)
