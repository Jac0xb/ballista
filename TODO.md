# TODO

## Pre-mainnet readiness & audit

- [ ] Complete an independent security audit of `BVM2` + Lighthouse v2 (`common/src/kernel.rs`, `common/src/template/verify.rs`, `programs/ballista/src/**`, `clients/js`, `clients/rust`) before any mainnet deployment.
- [ ] Migrate `certora/ballista-specs` and `kani/proofs` from `BVM1` (`RuntimeValue` / `RegistryEntry` / `OPERAND_FIELDS`) to `BVM2` typed register banks, `common/src/kernel.rs`, `PostConditionTrailer`, and `GUARD_SIGNER_GROUP`, then rerun all Certora confs with `-solanaAssertOnPanic true`.
- [ ] Deploy immutable mainnet release (`--final` / upgrade authority revoked) under a fresh release program ID once audit findings are resolved.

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

## Phase 2 future ideas (post-audit)

- [ ] **Squads v4 `ApprovalTicket` escrows / policy vaults:** build an optional, separately audited companion program that pairs Squads v4 spending policies with `RunChecked` + `CapabilityManifest` (`CAP_ALL_PROGRAMS_PINNED | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS | CAP_IMMUTABLE`), keeping the core Ballista execution engine strictly non-custodial.
- [ ] **First-class token-account expression sugar:** add convenience helpers (e.g., `token.amount(account)`, `token.owner(account)`, `token.mint(account)`) on top of `BVM2`'s 2-owner `[TOKEN, TOKEN_2022]` constraints so templates don't repeat offsets `0`, `32`, and `64`.
- [ ] **Inline code styling polish:** review inline code highlight contrast (`docs/.vitepress/theme/style.css`) for math formulas in `docs/guide/expressions.md`.

## Resolved in `BVM2`

- [x] **Eliminate permanent rent traps (`docs/guide/registries.md` review):** Removed `RegistryEntry`, `OPEN/READ/WRITE_REGISTRY`, and `rateLimit` completely. Replaced allowlists and per-user caps with zero-rent stateless Merkle proofs (`OP_SHA256` + `OP_VERIFY_MERKLE` + `merkleAllowlist`), made stored templates closable by default (`CloseTemplate` refunds 100% of rent) with opt-in `IMMUTABLE`, and added zero-rent ephemeral `RunInline`.
- [x] **Reusable protocol account layouts & pinning (`SDK` review):** Added `AccountConstraint` v2 with 2-owner pins (`[TOKEN, TOKEN_2022]`) and 1..=8-byte Anchor account discriminator pins, plus compile-time `TemplateModule` adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) in both SDKs with zero extra CPI frames.
- [x] **Condense `docs/guide/expressions.md`:** Tightened and updated for `BVM2` narrow inputs (`u8`/`u16`/`u32`/`i32`), `i128`, `signedDelta`, `neg`/`abs`, `readBytes`/`sliceBytes`, and `sha256`/`verifyMerkle`.
