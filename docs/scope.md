# Scope and design choices

What Ballista does, what it deliberately leaves out, and the design choices behind `BVM2` + Lighthouse v2.

## What Ballista is {#product-statement}

Ballista is a non-custodial transaction engine for Solana. You compile a bounded sequence of Solana program calls and checks into compact `BVM2` bytecode, either store it on chain once (with a verified `CapabilityManifest`) or ship it ephemerally with `RunInline`, and run it atomically.

Callers stop rebuilding complex instruction pipelines in every bot and frontend, wallets and multisigs can inspect deterministic safety guarantees before signing, and callers can append Lighthouse v2 post-condition trailers to bound outcomes even on untrusted templates. Ballista is not an automation network, a custody service, or a general-purpose smart-contract language.

[What it costs](/guide/why-ballista#cost) covers rent and compute. Every maximum on a template and a run is listed on [Limits](/reference/limits).

## Design choices {#deliberate-scope-cuts}

Terms such as register, CPI, and PDA are defined in the [Glossary](/reference/glossary).

| Choice | Instead of | Why |
| --- | --- | --- |
| Flat zero-copy tables + compact 4-byte-aligned variable-word ISA (`BVM2`) | Nested ASTs or wide fixed records | Templates parse in place with O(1) section offsets, shrink by up to 44%, and fit all 12 flagship protocol templates in a single upload transaction |
| Up to 8 non-nested loops (`forEach` / `repeat`) + structured `if`/`else` (`<= 4` deep) + `breakIf` | Arbitrary jumps, recursion, or nested loops | Every template halts with a statically proven worst-case CPI count (`<= 64`) and VM compute bound (`<= 400,000 CU`) |
| Four typed untagged register banks (`w64`, `w128`, `pk`, `bytes`) partitioned at `carry_limit_*` | Tagged `RuntimeValue` enums and per-loop snapshots | Zero runtime type-tag checks and zero loop snapshot copies |
| Zero resting state + stateless Merkle allowlists (`SHA256` + `VERIFY_MERKLE`) | Permanent, unclosable per-user `RegistryEntry` PDAs | Zero permanent rent traps, strictly non-custodial runtime, and zero mid-run PDA creation |
| Closable stored templates by default + opt-in `IMMUTABLE` + ephemeral `RunInline` | Permanently locked templates only | Reclaim 100% of rent on obsolete templates via `CloseTemplate`, or lock permanently when third parties rely on immutability |
| On-chain `CapabilityManifest` + `RunChecked` + caller-attached Lighthouse v2 post-condition trailers | SDK-only pinning conventions and rent-bearing memory-account guards | Wallets and multisigs enforce payload hashes, pinned callees, and outcome bounds on chain in Frame 1 |
| Compile-time module inlining (`defineModule` / `step.inline`) | Protocol-specific opcodes or deep nested CPIs | Reusable adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) cost zero extra SVM CPI frames |
| Only transaction signers' authority (`invoke_signed_unchecked(..., &[])`) | Ballista signing template CPIs as a PDA | Ballista holds no resting custody or authority of its own; see [Signing](/guide/trust-model#signing) |
| Isolated `#[forbid(unsafe_code)] common/src/kernel.rs` | Scattered authorization checks and global opcode byte tables | One pure, allocation-free security reference monitor shared by verifier and runtime |

Named bindings (`let` and `snapshot`) name registers inside one run; they never outlive the transaction. Carried bindings keep their pre-loop type across loop iterations through static `carry_limit_*` bank partitioning without runtime snapshots.

`assertPda` and `assertAta` derive PDAs via `sol_sha256` and `sol_curve_validate_point` (~300 CU per bump attempt instead of Solana's 1,500 CU syscall). They only compare addresses; Ballista never signs for a derived PDA.

## Dependency policy

- The TypeScript package (`@jac0xb/ballista`) pins exact versions in `pnpm-lock.yaml`, with a `@solana/kit` peer dependency accepting `>= 8.2.0 < 9`.
- Dependency install scripts are blocked by default; only `esbuild` is allowed to run one.
- Wire-format changes regenerate shared fixtures in `fixtures/` (`pnpm fixtures`). Rust verifier tests, Mollusk SBF tests, Studio differential tests, and TypeScript SDK tests all verify against the same fixtures.
- Each production release will be deployed at its own immutable address with no upgrade authority; see [Deployments](/guide/trust-model#deployments). The current devnet build is an unaudited, upgradeable pre-release.
- The on-chain program pins exact Rust crate versions on Pinocchio 0.11 (`entrypoint!(process_instruction, 64)`), enforces zero `__multi3` calls via native `mul64`, and builds with `cargo build-sbf` (or direct `sbpf-solana-solana` + `llvm-objcopy`).

## What the examples do not imply {#product-boundary-for-use-cases}

The [examples](/examples/) show what `BVM2` templates express when downstream protocol instructions and signers already exist. They do not mean Ballista can invent a protocol operation, discover swap routes on chain, publish oracle prices, custody funds, or execute autonomously without a transaction signer.
