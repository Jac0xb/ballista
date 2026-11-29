# Scope and design choices

What Ballista does, what it deliberately leaves out, and the design choices behind `BVM2`, Lighthouse post-condition trailers, Policy Vaults, and SOL-only creation fees.

## What Ballista is {#product-statement}

Ballista is a bounded execution runtime for Solana. You compile a sequence of Solana program calls and checks into compact `BVM2` bytecode, then either store it on chain once (with a verified `CapabilityManifest`), run it ephemerally with `RunInline`, or attach it to a single-owner [`PolicyVault`](/guide/policy-vaults) with revocable `GrantAccount`s.

Ballista is not a multisig (use Squads v4 as a vault's single `owner`), an automation network, a threshold-signing service, or a general-purpose smart-contract language.

[What it costs](/guide/why-ballista#cost) covers protocol creation fees (with permanently 0-fee execution), rent, and compute. Every maximum on a template, grant, fee config, and run is listed on [Limits](/reference/limits).

## Design choices {#deliberate-scope-cuts}

Terms such as register, CPI, PDA, `PolicyVault`, and `FeeConfig` are defined in the [Glossary](/reference/glossary).

| Choice | Instead of | Why |
| --- | --- | --- |
| Flat zero-copy tables + compact 4-byte-aligned variable-word ISA (`BVM2`, 42 opcodes) | Nested ASTs or wide fixed records | Templates parse in place with O(1) section offsets and stay compact enough for single-transaction uploads |
| Up to 8 non-nested loops (`forEach` / `repeat`) + structured `if`/`else` (`<= 4` deep) + `breakIf` | Arbitrary jumps, recursion, or nested loops | Every template halts with a statically proven worst-case CPI count (`<= 64`) and VM compute bound (`<= 400,000 CU`) |
| Four typed untagged register banks (`w64`, `w128`, `pk`, `bytes`) partitioned at `carry_limit_*` | Tagged `RuntimeValue` enums and per-loop snapshots | Zero runtime type-tag checks and zero loop snapshot copies |
| Zero-data System-owned `PolicyVault` PDAs + 100%-closable `GrantAccount` PDAs (`<= 128 B` state) + `VaultOwnerInvoke` | Permanent per-user state PDAs or custom multisig vaults | Native SOL/ATA/Kamino/Orca compatibility with 0 vault rent, zero permanent rent traps, strict per-`(owner, template, salt)` isolation, and an unconditional owner escape hatch |
| Strict Vault Gate (`CAP_VAULT_ELIGIBLE`) + clock-taint laundering guard | Allowing mutable or unpinned templates to sign for vaults | Vault templates must be `IMMUTABLE`, pin every callee and read, forbid self-reentry and clock branches, and guard all forwarded signer groups |
| SOL-only flat creation fees in a read-only, capped, freezeable `FeeConfig` PDA | Execution tolls, percentage fees, or SPL fee splitting | Execution (`Run`, `RunChecked`, `RunInline`, `RunAsGrant`, `VaultOwnerInvoke`) pays 0 protocol fee and 0 extra CU; hard caps and permanent freeze bound operator power |
| Closable stored templates by default + opt-in `IMMUTABLE` + ephemeral `RunInline` + stateless Merkle allowlists | Permanently locked templates and rent-bearing allowlist registries | Reclaim 100% of rent on obsolete templates via `CloseTemplate`, or lock permanently when third parties or vaults rely on immutability |
| On-chain `CapabilityManifest` + `RunChecked` + caller-attached Lighthouse post-condition trailers | SDK-only pinning conventions and rent-bearing memory-account guards | Wallets and multisigs enforce payload hashes, pinned callees, and outcome bounds on chain in Frame 1 |
| Compile-time module inlining (`defineModule` / `step.inline`) | Protocol-specific opcodes or deep nested CPIs | Reusable adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) cost zero extra SVM CPI frames |
| Isolated `#![forbid(unsafe_code)] common/src/kernel.rs` | Scattered authorization checks and global opcode byte tables | One pure, allocation-free security reference monitor shared by verifier, runtime, Kani, and Certora |

Named bindings (`let` and `snapshot`) name registers inside one run; they never outlive the transaction. Cross-run policy state lives exclusively inside a closable `GrantAccount`'s `0..=128 B` `state` buffer during `RunAsGrant`.

`assertPda` and `assertAta` derive PDAs via `sol_sha256` and `sol_curve_validate_point` (~300 CU per bump attempt instead of Solana's 1,500 CU syscall). They only compare addresses; `assertPda` never grants signing authority.

## Dependency policy

- The TypeScript package (`@jac0xb/ballista`) pins exact versions in `pnpm-lock.yaml`, with a `@solana/kit` peer dependency accepting `>= 8.2.0 < 9`.
- Dependency install scripts are blocked by default; only `esbuild` is allowed to run one.
- Wire-format changes regenerate shared fixtures in `fixtures/` (`pnpm fixtures`). Rust verifier tests, Mollusk SBF tests, Studio differential tests, and TypeScript SDK tests all verify against the same fixtures.
- Each production release will be deployed at its own immutable address with no upgrade authority; see [Deployments](/guide/trust-model#deployments). The current build is unaudited, upgradeable, and not on mainnet.
- The on-chain program pins exact Rust crate versions on Pinocchio 0.11 (`entrypoint!(process_instruction, 64)`), uses native 64-bit `mul64` + `divlu` wide arithmetic, and builds with `cargo build-sbf` (or direct `sbpf-solana-solana` + `llvm-objcopy`).

## What the examples do not imply {#product-boundary-for-use-cases}

The [examples](/examples/) and [Policy Vault templates](/guide/policy-vaults) show what `BVM2` expresses when downstream protocol instructions, signers, keepers, or solvers exist. They do not mean Ballista invents protocol operations, discovers swap routes on chain, publishes oracle prices, replaces a multisig, or runs without a transaction submitter.
