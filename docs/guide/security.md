# Security posture

What protects a `BVM2` + Phase 2 run, what stays the caller's or vault owner's responsibility, and the exact current state of audits and formal verification.

## Audit status

**`BVM2` + Phase 2 is a pre-release build, unaudited, and not yet deployed to mainnet.** No third party has audited the on-chain program, `common`, formal specifications, Ballista Studio, or either SDK. <AuditFund />

- **Devnet & localnet pre-release (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`):** Built from this repository with an active [upgrade authority](/guide/trust-model#deployments). Do not trust it with real mainnet funds.
- **Future mainnet releases:** Each production release requires completed host/cloud formal proofs and dual Tier-1 independent audits first, then deployment under a fresh, immutable address with its upgrade authority revoked.

Treat Ballista as pre-release, unaudited software until independent audit reports are published.

## Defense-in-depth architecture

1. **Isolated zero-`unsafe` security kernel (`common/src/kernel.rs`):** Annotated `#![forbid(unsafe_code)]`, this pure, allocation-free module centralizes every authorization and arithmetic decision shared verbatim by the verifier, on-chain program, Kani harnesses, and Certora specs: lifecycle transitions, `RunChecked`, CPI privilege ceilings, `STRICT_READONLY` and `grant_pda` writable-CPI alias checks, Strict Vault Gate (`CAP_VAULT_ELIGIBLE`), `CreateGrant` / `RunAsGrant` / `RevokeGrant` / `CloseGrant` authorization, `VaultOwnerInvoke` anti-self-reentry and privilege ceilings, pure-`match` canonical decode (zero global lookup tables), native 64-bit `mul64`/`divlu` (`OP_DUTCH_BOUNTY` with zero `__multi3`/`__udivti3`), static worst-case VM CU accounting (`<= 400,000`), and `CapabilityManifest` derivation.
2. **Linear-time static verification (`ProgramView::verify`):** Runs on every `CreateTemplate`, `FinalizeTemplate`, and `RunInline`. Verifies all 10 sections, canonical 42-opcode encodings, typed 4-bank register flow (`w64`, `w128`, `pk`, `bytes`), loop-partitioned `carry_limit_*` invariants, clock-taint laundering through `grant.state`, complete 5-table reference coverage, static WC-CU (`<= 400,000`), and the **Strict Vault Gate** (`VaultPolicyNotEligible`, `6138`).
3. **On-chain `CapabilityManifest` + `RunChecked` + Strict Vault Gate:** `BVM2` computes `CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, and `CAP_VAULT_ELIGIBLE` on chain. Any template using vault signing, grant state, or `OP_DUTCH_BOUNTY` cannot finalize unless all six `CAP_VAULT_ELIGIBLE` requirements hold.
4. **Scoped custody boundary (`PolicyVault` + `GrantAccount` + `VaultOwnerInvoke`):**
   - **Direct runs (`Run`, `RunChecked`, `RunInline`)** remain strictly non-custodial: zero PDA CPI signing (`invoke_bounded(..., &[])`), and templates with `CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE` fail immediately with `GrantRequired` (`6045`).
   - **Vault runs (`RunAsGrant`)** isolate custody strictly per `(owner, policy_template, salt)` inside a System-owned 0-byte `PolicyVault` PDA, hold a shared borrow of `grant_pda` throughout VM execution, block writable CPI aliases to `template_pda`, `grant_pda`, and `strict_ro_mask`, and allow `OP_INVOKE_VAULT_SIGNED` to sign strictly with the active vault's seeds.
   - **Unconditional owner escape (`VaultOwnerInvoke`):** The single `owner` can always invoke any non-Ballista program (`SelfReentryForbidden`, `6047`) signed by `vault_pda` to rescue native SOL, ATAs, Kamino obligations, or Orca positions, regardless of template or grant state.
5. **Caller-attached Lighthouse v2 post-condition trailers:** Attaching a [post-condition trailer](/guide/inline-and-trailers) (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) enforces strict pre/post balance and token-authority invariants inside Frame 1 on `Run`, `RunChecked`, `RunInline`, and `RunAsGrant`.
6. **Anti-drain & read-only enforcement:**
   - `OP_GUARD_SIGNER_GROUP` scans writable account-group members against both external `ACCOUNT_SIGNER` and `ACCOUNT_VAULT_SIGNER` slots (checking SOL, SPL/Token-2022 `owner`/`delegate`/`close_authority`, and Mint `mint_authority`/`freeze_authority`).
   - `ACCOUNT_STRICT_READONLY` blocks any CPI from passing a read-only declared account, `template_pda`, or `grant_pda` as writable (`StrictReadonlyViolation`, `6029`), without breaking sibling instructions earlier in the transaction.
   - `OP_REVALIDATE_ACCOUNT` re-checks owner, executable, size, and discriminator mid-run after any CPI to close TOCTOU gaps.

## What SDK compilers enforce by default

Both `compileTemplate` (TypeScript) and `Template::compile` (Rust) enforce stricter defaults than the raw bytecode format:

- Every invoked program or PDA program must pin its `address` (unless opted out with `unsafeUnpinned: true` / `.unsafe_unpinned()`).
- Every account read must pin `owner`/`owners` or `address` (unless opted out).
- `ed25519Signature` runs a strict recursive provenance check on `signer`, rejecting caller inputs, row inputs, untraceable variables, account reads, and introspected values.
- `merkleAllowlist` rejects any non-constant Merkle `root`.
- Templates using Phase 2 vault/grant/Dutch-bounty features compile with `TEMPLATE_FLAG_IMMUTABLE` (or fail the Strict Vault Gate with human-readable missing capability names).

Remember: `unsafeUnpinned` is a compile-time opt-out only — it is not stored on chain. On chain, inspect `CapabilityManifest` or enforce bits via `RunChecked` and `CAP_VAULT_ELIGIBLE`.

## Formal verification and fuzzing status

Both formal verification suites have been migrated cleanly from retired `BVM1` to `BVM2` + Phase 2 and target `common/src/kernel.rs` and zero-copy parsers directly:

- **Kani (`kani/`): migrated — 19 `#[cfg_attr(kani, kani::proof)]` harnesses, 17 offline mirrors passing (`0` warnings).**
  - Uses `sym::any_address()` so every harness proves properties under **full symbolic `Address` aliasing** across `template_pda`, `grant_pda`, `vault_pda`, `owner`, `rent_recipient`, `strict_ro` slots, and CPI metas (`11` kernel harnesses in `kani/proofs/src/kernel.rs` + `8` zero-copy parser harnesses in `{wire,account,trailer}.rs`).
  - **Offline verified:** `cargo check --offline` and `cargo test --offline` (`17/17` deterministic/exhaustive property mirrors, `0` warnings).
  - **Host prover pending:** Full symbolic CBMC solver execution (`cargo kani setup && cd kani && cargo kani -p ballista-kani -j`) has not yet been recorded outside the offline sandbox; see [`kani/README.md`](https://github.com/Jac0xb/ballista/blob/main/kani/README.md).
- **Certora (`certora/`): migrated — 54 CVLR rules across 4 `v1.54` confs, SBF-clean (`0` warnings, zero 4 KiB stack overflows).**
  - Partitioned across `run.conf` (`30` primary gating rules + `cvlr_satisfy!` reachability), `run-candidates.conf` (`9` arithmetic/decode/GrantAccount/Trailer rules), `run-twins.conf` (`14` violating twins), and `run-blocked.conf` (`1` report-only full-symbolic-divisor `divlu` probe). Every `.conf` pins `"cargo_tools_version": "v1.54"`, `"-solanaAssertOnPanic true"`, and `"-solanaStackSize 4096"` (checked automatically by `tests/confs.rs`).
  - Models full symbolic `Address` aliasing via `nondet_pubkey()` (`CVT_nondet_pubkey`).
  - **Offline verified:** `cargo check --offline` (host + `--features certora`), `cargo test --offline --features rt` (`12/12` passed, `0` warnings), and `sbpf-solana-solana` release SBF build (`0` warnings, `0` stack overflows).
  - **Cloud prover pending:** Cloud `certoraSolanaProver` runs require `CERTORAKEY` and network access; exact commands are in [`certora/README.md`](https://github.com/Jac0xb/ballista/blob/main/certora/README.md).
- **Automated testing & property fuzzing:** Active across `common` (`49/49` unit + `proptest` tests), `programs/ballista` (`38/38` host tests + stripped `308,696 B` SBF ELF with `0` stack warnings and `0` `__multi3`/`__udivti3` calls), `tests/ballista` (Mollusk SBF execution), `tests/protocols` (mainnet snapshot LiteSVM execution), `clients/js` & `clients/rust` (100% byte-for-byte cross-compiler differential parity), and `studio` (`126/126` Vitest tests).
- **Not covered by local tests:** Arbitrary external callee behavior, upgradeable callee program changes, and mainnet live deployment.

## Callee error attribution

Anchor programs and Ballista both start custom errors at `6000`, and callee errors pass through unchanged. Always inspect transaction logs via `failedInvocation` / `explainRunError(..., { logs, expectedHeight })` before attributing a custom error code to Ballista or to an outer vs nested template; see [Errors and events](/guide/errors-and-events#which-program-failed).

See also [Policy vaults, grants & intents](/guide/policy-vaults), [Trust model](/guide/trust-model), and [Failure modes and recovery](/guide/failure-modes).
