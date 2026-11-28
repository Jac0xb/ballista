# TODO

## Pre-mainnet readiness & audit

- [ ] Run full host symbolic Kani verification (`cargo kani setup && cd kani && cargo kani -p ballista-kani -j` across all 19 migrated `BVM2` + Phase 2 harnesses) outside the offline sandbox and record commit-stamped timings in `kani/README.md`.
- [ ] Run full cloud Certora Solana Prover verification (`certoraSolanaProver` across `run.conf` 30 rules, `run-candidates.conf` 9 rules, `run-twins.conf` 14 twins, and `run-blocked.conf` 1 probe — all pinned to `v1.54` + `-solanaAssertOnPanic true` + `-solanaStackSize 4096`) with `CERTORAKEY` and record report URLs in `certora/README.md`.
- [ ] Complete **dual Tier-1 independent security audits** of `BVM2` + Lighthouse v2 + Phase 2 Policy Vaults (`common/src/kernel.rs`, `common/src/template/{account,verify,wire,trailer}.rs`, `programs/ballista/src/**`, `clients/js`, `clients/rust`, `studio`) before any mainnet deployment.
- [ ] Deploy immutable mainnet release (`--final` / upgrade authority revoked) under a fresh release program ID once audit findings and formal verification reports are finalized.

## After publishing the packages

Once the release program is deployed and `@jac0xb/ballista` (npm) and `ballista-sdk` (crates.io) are published, replace every build-from-the-repository instruction with the published packages.

- [ ] `docs/guide/getting-started.md`, Install:
  - Drop "Neither the program nor the SDKs are published yet, so you build them from the repository" and the clone / `cargo build-sbf` steps.
  - Start the local validator with the deployed program (`--bpf-program` from a released `.so`) instead of a local build.
  - TypeScript: `npm install @jac0xb/ballista @solana/kit@8` instead of `pnpm build:sdk`, `npm pack`, and the `.tgz` install.
  - Rust: `cargo add ballista-sdk` instead of `--git https://github.com/Jac0xb/ballista`.
  - "Run the shipped examples" still needs the clone; say so there.
- [ ] `clients/rust/examples/getting-started/Cargo.toml`: switch `ballista-sdk` from `path = "../.."` to the published version.
- [ ] `docs/reference/rust.md`: drop "The crate is not on crates.io yet", use a versioned `ballista-sdk = "x.y"` dependency and `cargo add ballista-sdk`.
- [ ] `clients/rust/README.md`: same change as `rust.md`.
- [ ] `clients/js/README.md` and the root `README.md`: add the `npm install` line.
- [ ] Search again before closing this out:
  `grep -rniE 'not published|not on crates|npm pack|\.tgz|--git https://github.com/Jac0xb/ballista' docs clients README.md`

## Future DX polish

- [ ] **First-class token-account expression sugar:** add convenience helpers (e.g., `token.amount(account)`, `token.owner(account)`, `token.mint(account)`) on top of `BVM2`'s 2-owner `[TOKEN, TOKEN_2022]` constraints so templates don't repeat offsets `0`, `32`, and `64`.
- [ ] **Inline code styling polish:** review inline code highlight contrast (`docs/.vitepress/theme/style.css`) for math formulas in `docs/guide/expressions.md`.

## Resolved in `BVM2` + Phase 2

- [x] **Phase 2 Policy Vaults, Grants & Intents:** Implemented single-owner zero-data System-owned `PolicyVault` PDAs, 100%-closable `GrantAccount` PDAs (`200 B` header + `0..=128 B` inline state), `VaultOwnerInvoke` unconditional owner escape hatch (refusing `target_program == BALLISTA_ID`), Strict Vault Gate (`CAP_VAULT_ELIGIBLE`, `6138`), instructions `9..=13`, opcodes `38..=42` (`OP_INVOKE_VAULT_SIGNED`, `OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`, `OP_WRITE_GRANT_STATE`, native `mul64+divlu` `OP_DUTCH_BOUNTY`), `META_GRANT_*` (`8..=14`), `BEV2` `origin = 2` + 64B `OP_EMIT`, 91 error codes (`6000..=6051` + `6100..=6138`), full TypeScript & Rust SDKs, and 3 flagship templates (`ai-agent-payment-vault` 336 B, `deferred-squads-swap` 840 B, `pyth-stop-loss-intent` 702 B).
- [x] **Formal verification migration (`kani/` & `certora/`):** Deleted obsolete `BVM1` harnesses/rules and migrated both suites to `BVM2` + Phase 2 `common/src/kernel.rs` and zero-copy parsers: **19 Kani harnesses** with full symbolic `Address` aliasing (`17/17` offline mirrors passing) and **54 Certora CVLR rules** across 4 `v1.54` confs with `-solanaAssertOnPanic true` (`12/12` offline RT/conf tests passing, SBF-clean with 0 stack overflows).
- [x] **Upgraded Ballista Studio:** Added Linear-Spine `Flow` canvas (default) + 1-click wire-free `Flow | Stack` block stack toggle, Action-First Natural Language signing summaries (working on graphs and bare pasted bytecode), `GrantAccount` hex decoding, and 16 built-in templates (`15/15` official `READY`, `126/126` Vitest tests).
- [x] **Eliminate permanent rent traps (`docs/guide/registries.md` review):** Removed `RegistryEntry`, `OPEN/READ/WRITE_REGISTRY`, and `rateLimit` completely. Replaced allowlists and per-user caps with zero-rent stateless Merkle proofs (`OP_SHA256` + `OP_VERIFY_MERKLE` + `merkleAllowlist`), made stored templates closable by default (`CloseTemplate` refunds 100% of rent) with opt-in `IMMUTABLE`, and added zero-rent ephemeral `RunInline`.
- [x] **Reusable protocol account layouts & pinning (`SDK` review):** Added `AccountConstraint` v2 with 2-owner pins (`[TOKEN, TOKEN_2022]`) and 1..=8-byte Anchor account discriminator pins, plus compile-time `TemplateModule` adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) in both SDKs with zero extra CPI frames.
- [x] **Condense `docs/guide/expressions.md`:** Tightened and updated for `BVM2` narrow inputs (`u8`/`u16`/`u32`/`i32`), `i128`, `signedDelta`, `neg`/`abs`, `readBytes`/`sliceBytes`, and `sha256`/`verifyMerkle`.
