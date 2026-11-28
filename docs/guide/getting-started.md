# Getting started

In this walkthrough you upload a `BVM2` template to a local Solana validator and run it in TypeScript or Rust. The template sweeps a vault: it reads the vault's live balance, checks that it sits above `reserve`, and transfers the surplus to a destination account.

::: warning Pre-release & unaudited
`BVM2` is a pre-release devnet and localnet build, **not yet deployed to mainnet**. No third party has audited the program or SDKs. [Details](/guide/security#audit-status)
:::

Each step appends to the same file. Pick TypeScript or Rust on any tab and the rest follow.

## Install {#install-the-workspace}

Neither the program nor the SDKs are published yet, so build them from this repository. You need the [Solana CLI](https://solana.com/docs/intro/installation), Rust, and (for TypeScript) Node.js 22+ and pnpm.

```bash
git clone https://github.com/Jac0xb/ballista.git
cargo build-sbf --manifest-path ballista/programs/ballista/Cargo.toml
solana-test-validator --reset \
  --bpf-program BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR ballista/target/deploy/ballista.so
```

Leave the validator running. In a second terminal, set up your project:

::: code-group

```bash [TypeScript]
# Node.js 22 or later, and pnpm to build the SDK. Pack it, then install the package.
pnpm --dir ballista install && pnpm --dir ballista build:sdk
(cd ballista/clients/js && npm pack)
mkdir sweep && cd sweep && npm init -y
npm install ../ballista/clients/js/jac0xb-ballista-1.0.0.tgz @solana/kit@8
```

```bash [Rust]
# ballista-sdk uses solana-program 4.1.0, so the client crates must match it.
cargo new sweep && cd sweep
cargo add ballista-sdk --git https://github.com/Jac0xb/ballista
cargo add solana-program@=4.1.0 solana-rpc-client@4 solana-keypair@3 solana-signer@3 \
  solana-transaction@4 solana-transaction-error@3 solana-commitment-config@3
```

:::

When the file is complete, run it with `npx tsx sweep.mts` or `cargo run`.

## 1. Connect

::: code-group

<<< @/../clients/js/examples/start/connect.ts#connect [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#connect [Rust]

:::

`fundedSigner` creates a wallet and requests 1 SOL from the local faucet. `send` signs and sends one transaction (version 0 in TypeScript, legacy in Rust). In TypeScript, `emptyMessage` builds the base message that step 3 uses to size the upload.

## 2. Define the template

::: code-group

<<< @/../clients/js/examples/start/sweep.ts#define [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#define [Rust]

:::

This template takes one input (`reserve`) and three accounts (`systemProgram`, `vault`, `destination`). Each account entry declares its constraints (`signer`, `writable`, `executable`, `address`). The steps read the vault's [lamports](/reference/glossary#lamports), require the balance to exceed `reserve` (labeled `aboveReserve`), and transfer the difference.

Compilation is deterministic: the TypeScript and Rust definitions compile to the exact same **188-byte `BVM2` payload**. Both compilers enforce program address pins and account read pins by default.

## 3. Upload

::: code-group

<<< @/../clients/js/examples/start/getting-started.ts#upload [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#upload [Rust]

:::

Uploading creates a template PDA derived from `["template", creator, template_id_le]`, verifies the `BVM2` bytecode, stamps its 48-byte [`CapabilityManifest`](/guide/capabilities), and finalizes it. Here `7` is the template ID (`0..=65,535`).

- By default, templates are **closable**: the creator can call `CloseTemplate` later to reclaim 100% of rent. Pass `immutable: true` (TypeScript) or `true` as the third argument to `create_template_instruction` (Rust) when third parties or multisigs require permanent lock-in.
- A legacy transaction holds up to 1,232 bytes, fitting a one-shot `CreateTemplate` payload of up to **959 bytes** (957 bytes in v0). All 12 flagship protocol templates fit in one transaction; larger payloads upload in chunks via [Template lifecycle](/guide/template-lifecycle#upload).
- For a 188-byte template like this sweep, you can also skip upload altogether and run it with zero rent via [`RunInline`](/guide/inline-and-trailers).

## 4. Run

::: code-group

<<< @/../clients/js/examples/start/getting-started.ts#run [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#run [Rust]

:::

Anyone can run a finalized template; the creator does not sign runs. The run instruction puts the read-only template account first, followed by the declared runtime accounts in order and the encoded inputs. Both SDKs bind accounts and inputs by name and validate them against `compiled`. The run leaves `vault` with exactly `2,000,000` lamports.

::: tip Production runs: prefer `RunChecked`
When calling a stored template in production—especially a closable template or one published by someone else—use [`buildKitRunCheckedInstruction` / `compiled.run_checked(...)`](/guide/capabilities) to pin `expectedPayloadHash` and `requiredCapFlags` on chain before step 0 runs.
:::

## 5. Read a failure

::: code-group

<<< @/../clients/js/examples/start/getting-started.ts#failure [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#failure [Rust]

:::

This run requests a reserve larger than the vault's balance, so `step.require` aborts and reverts everything. Ballista returns a custom `u32` error packed as `kind | (context << 16)`:

- The low 16 bits (`6018`, `0x1782`) identify `RequirementFailed`.
- The high 16 bits (`3`) carry the failing word program counter (`pc = 3`), giving `202626` (`0x00031782`).

`explainRunError` (TypeScript) and `compiled.explain_error` (Rust) resolve `pc` through `compiled.sourceMap` back to `RequirementFailed at steps[1] (aboveReserve)`. [Error codes](/reference/errors#context) lists every error kind and context meaning.

## 6. Call your own program

To call a custom program, pass its 32-byte address and build its instruction data. For an Anchor program, start with the 8-byte instruction discriminator followed by Borsh arguments.

::: code-group

<<< @/../clients/js/examples/start/own-program.ts#own-program [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#own-program [Rust]

:::

`addressBytes` converts a base58 address into 32 raw bytes. `anchorDiscriminator('deposit')` (and `ballista_sdk::anchor_discriminator("deposit")`) computes the first 8 bytes of `sha256("global:deposit")`. For Anchor **account** type pinning in `AccountConstraint` v2, use `anchorAccountDiscriminator('MyAccount')` / `anchor_account_discriminator("MyAccount")`. See [Accounts and CPIs](/guide/accounts-and-cpis#generic-cpi).

## Run the shipped examples

With the local validator from [Install](#install-the-workspace) running, execute steps 1–5 directly from the cloned repository (run `pnpm install && pnpm build:sdk` first for TypeScript):

```bash
pnpm --dir clients/js exec tsx examples/start/getting-started.ts
cargo run --manifest-path clients/rust/examples/getting-started/Cargo.toml
```

Or explore `BVM2` visually with zero validator setup in [Ballista Studio](/guide/studio):

```bash
node studio/build.mjs && open studio/dist/index.html
```

## Next

- See [what templates can do](/guide/runtime-values) that plain transactions cannot.
- Learn [Capability manifests & `RunChecked`](/guide/capabilities) and [`RunInline` & Lighthouse trailers](/guide/inline-and-trailers).
- Understand the [template lifecycle](/guide/template-lifecycle) (including closable vs immutable templates).
