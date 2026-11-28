# Ballista

Ballista is a non-custodial transaction engine for Solana (`BVM2` + Lighthouse v2). Instead of deploying and auditing a custom helper program for every multi-step workflow, you compile a bounded, statically verifiable template once—or ship it inline with zero rent—and let wallets and signers verify exactly what it can do before signing.

As it runs, a template reads live account state, runs checked 64- and 128-bit math, branches with `if`/`else`, loops over accounts, verifies stateless Merkle allowlists, guards forwarded account groups against drain attacks, calls other programs, and enforces results atomically. Ballista is a public good: MIT licensed, with no protocol fee.

[Documentation](https://ballista.sh/) · [Getting started](https://ballista.sh/guide/getting-started) · [How it works](https://ballista.sh/guide/mental-model) · [Ballista Studio](https://ballista.sh/guide/studio) · [Examples](https://ballista.sh/examples/)

> [!WARNING]
> **Pre-release, unaudited, not yet on mainnet.** `BVM2` (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a pre-release devnet and localnet build. No third party has audited the program or SDKs. Do not deploy real funds to mainnet until an independent audit completes and an immutable release is published. [Details](https://ballista.sh/guide/security#audit-status)

## Why Ballista exists

A plain Solana transaction fixes its instruction data when it is signed. It cannot spend *whatever balance arrived*, repay *exactly what a swap produced*, skip an already-completed step, or cap total spend across a basket.

The usual fix is a custom Solana program—and a custom audit—for a few dozen lines of orchestration glue. Ballista gives you **Zero-Deploy, Zero-Audit Trust Compression**:

- **Bounded, verifiable bytecode (`BVM2`).** A compact 4-byte-aligned ISA with 37 orthogonal opcodes, 4 typed register banks, and a linear-time static verifier that computes a worst-case VM compute bound (`<= 400,000 CU`) before any run. Every one of the 12 flagship mainnet protocol templates compiles to under 958 bytes and uploads in a single transaction.
- **On-chain `CapabilityManifest` and `RunChecked`.** Every finalized template stores a 48-byte manifest of safety guarantees (pinned callees, no self-reentry, no clock branches, scanned account groups, immutability) and a deterministic `callee_set_hash`. Callers can pin both the payload hash and required capability flags on chain with `RunChecked`.
- **Zero permanent rent traps.** Stored templates default to closable (`CloseTemplate` refunds 100% of rent to the creator), with opt-in `IMMUTABLE` lock-in when third parties rely on permanence. Small workflows can skip storage altogether with zero-rent ephemeral `RunInline`. Permanent, unclosable `RegistryEntry` accounts have been removed in favor of zero-rent stateless Merkle allowlists (`SHA256` + `VERIFY_MERKLE`).
- **Caller-attached Lighthouse v2 post-condition trailers.** Wallets and routers can append up to 16 post-conditions (`SOL_MIN_DELTA`, `SOL_MAX_DEBIT`, `TOKEN_MIN_DELTA`, `TOKEN_MAX_DEBIT`, `TOKEN_AUTHORITY_UNCHANGED`, `ACCOUNT_OWNER_IS`, `ACCOUNT_DATA_EQ`) to any `Run`, `RunChecked`, or `RunInline`—safely bounding even untrusted templates inside Frame 1.
- **Signing transparency and Ballista Studio.** Deterministic disassembly (`disassembleTemplate` / `disassemble`) and [Ballista Studio](studio/) turn raw `BVM2` bytecode into a visual flowchart and plain-English signing report with Squads v4 policy readiness checks.

## What a template can do

- [Amounts read at run time](https://ballista.sh/guide/runtime-values): read a balance, then spend it.
- [Conditional calls and `if`/`else`](https://ballista.sh/guide/conditional): branch on live state or skip optional calls cleanly.
- [Loops over rows and counts](https://ballista.sh/guide/loops): iterate over batch rows or runtime counts, with early `breakIf` exit.
- [Stateless Merkle allowlists](https://ballista.sh/guide/merkle-allowlists): gate callers and per-user caps with `SHA256` + `VERIFY_MERKLE` at zero rent.
- [Safety guardrails](https://ballista.sh/guide/guardrails): enforce deadlines, oracle bands, `GUARD_SIGNER_GROUP` anti-drain checks, mid-run `revalidateAccount`, and post-call balance deltas.
- [Capability manifests & `RunChecked`](https://ballista.sh/guide/capabilities): inspect and enforce safety flags on chain before step 0.
- [`RunInline` & Lighthouse trailers](https://ballista.sh/guide/inline-and-trailers): run ephemeral bytecode with zero rent and attach wallet-side outcome guards.
- [Compile-time module composition](https://ballista.sh/guide/composition): inline reusable adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) with zero extra SVM CPI frames.
- [Ballista Studio](https://ballista.sh/guide/studio): drag-and-drop visual editor, 13-template library (6 starters, 6 DeFi workflows, 1 red-flag demo), paste-hex decoder, and natural-language signing preview.

The [examples](https://ballista.sh/examples/) cover payments, token accounts, and composition, plus [twelve protocol templates](https://ballista.sh/examples/protocols/) for Jupiter, Kamino, Orca, pump.fun, Pyth, and signed quotes, tested locally against snapshots of mainnet programs.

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

`carry` passes `remaining` from row to row with zero per-pass snapshot copies, and `when` skips transfers once funds run out. The [Loops guide](https://ballista.sh/guide/loops#waterfall-until-the-money-runs-out) has the full imports, the Rust version, and the run builder.

## When to write your own program instead

Ballista is strictly non-custodial: it never holds resting funds and never signs a template's CPIs (`invoke_signed_unchecked(..., &[])`). Write your own program when you need:

- asset custody or PDA signing authority;
- mutable protocol-owned state shared across transactions;
- more than Solana's 64-account transaction lock limit or 5-frame CPI depth;
- unbounded work or automation with no signer.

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
| `pnpm build:program` | Build the onchain `BVM2` SBF program |
| `pnpm build:sdk` | Build the TypeScript SDK (`@jac0xb/ballista`) |
| `pnpm test:integration` | Run the Mollusk SBF integration suite (`build:program` first) |
| `pnpm fixtures` | Regenerate shared `BVM2` compiler fixtures |
| `node studio/build.mjs` | Build the standalone Ballista Studio static bundle (`studio/dist/`) |
| `pnpm docs:dev` | Serve the documentation site locally |

## Repository layout

- `programs/ballista`: the onchain `BVM2` + Lighthouse v2 program, built with Pinocchio.
- `common`: wire format, parser, linear-time verifier, deterministic disassembler, trailer codec, and `#[forbid(unsafe_code)]` security kernel (`common/src/kernel.rs`) shared by the program and Rust SDK.
- `clients/js`, `clients/rust`: the TypeScript (`@jac0xb/ballista`) and Rust (`ballista-sdk`) SDKs, with runnable examples and compile-time protocol adapters.
- `studio`: **Ballista Studio** — zero-dependency visual flowchart editor styled in the Ballista Field Manual theme, 13-template library (6 starters, 6 DeFi workflows, 1 security demo — all 12 official templates `READY`), paste-hex decoder, and Template → Natural-Language signing explainer (`111/111` Vitest tests).
- `tests/ballista`, `tests/protocols`: Mollusk SBF integration tests and LiteSVM protocol tests against mainnet snapshots.
- `certora`, `kani`, `fuzz`, `fuzz-executor`: formal verification (requires migration from `BVM1` to `BVM2`) and fuzzing.
- `docs`: the source of [ballista.sh](https://ballista.sh/).

## License

[MIT](LICENSE)
