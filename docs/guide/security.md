# Security posture

What protects a `BVM2` run, what stays the caller's responsibility, and the exact current state of audits and formal verification.

## Audit status

**`BVM2` is a pre-release build, unaudited, and not yet deployed to mainnet.** No third party has audited the `BVM2` program, `common`, Ballista Studio, or either SDK. <AuditFund />

- **Devnet & localnet pre-release (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`):** Built from this repository with an active [upgrade authority](/guide/trust-model#deployments). Do not trust it with real mainnet funds.
- **Future mainnet releases:** Each production release will be audited first and deployed under a fresh, immutable address with its upgrade authority revoked.

Treat Ballista as pre-release, unaudited software until an independent audit report is published.

## Defense-in-depth architecture in `BVM2`

1. **Isolated zero-`unsafe` security kernel (`common/src/kernel.rs`):** Annotated `#[forbid(unsafe_code)]`, this pure, allocation-free module centralizes lifecycle transition rules, `RunChecked` verification, CPI privilege ceilings, `STRICT_READONLY` alias checks, `AccountConstraint` v2 matching, pure-`match` canonical instruction decoding (zero `OPERAND_FIELDS` global tables), static worst-case VM CU accounting (`<= 400,000`), and `CapabilityManifest` derivation.
2. **Linear-time static verification (`ProgramView::verify`):** Runs on every `CreateTemplate`, `FinalizeTemplate`, and `RunInline`. Verifies all 10 sections, canonical encodings, typed 4-bank register flow (`w64`, `w128`, `pk`, `bytes`), loop-partitioned `carry_limit_*` invariants, complete 5-table reference coverage (zero dead CPI/segment/const/pubkey records), and static WC-CU (`<= 400,000`).
3. **On-chain `CapabilityManifest` + `RunChecked`:** Unlike `BVM1` (where program pinning was an SDK-only convention), `BVM2` computes `CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, and `CAP_IMMUTABLE` on chain. Any caller or policy can enforce them on chain with [`RunChecked`](/guide/capabilities).
4. **Caller-attached Lighthouse v2 post-condition trailers:** Even if a caller runs an untrusted or unreviewed template, attaching a [post-condition trailer](/guide/inline-and-trailers) (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) enforces strict pre/post balance and token-authority invariants inside Frame 1.
5. **Anti-drain & read-only enforcement:**
   - `OP_GUARD_SIGNER_GROUP` scans writable account-group members against a signer's SOL account, SPL/Token-2022 `owner`/`delegate`/`close_authority`, and Mint `mint_authority`/`freeze_authority`.
   - `ACCOUNT_STRICT_READONLY` blocks any CPI from passing a read-only declared account (or the template account itself) as writable, without breaking sibling instructions that write the same account earlier in the transaction.
   - `OP_REVALIDATE_ACCOUNT` re-checks owner, executable, size, and discriminator mid-run after any CPI to close TOCTOU gaps.

## What SDK compilers enforce by default

Both `compileTemplate` (TypeScript) and `Template::compile` (Rust) enforce stricter defaults than the raw bytecode format:

- Every invoked program or PDA program must pin its `address` (unless opted out with `unsafeUnpinned: true` / `.unsafe_unpinned()`).
- Every account read must pin `owner`/`owners` or `address` (unless opted out).
- `ed25519Signature` performs a strict recursive provenance check on `signer`, rejecting caller inputs, row inputs, untraceable variables, account reads, and introspected values.
- `merkleAllowlist` rejects any non-constant Merkle `root`.

Remember: `unsafeUnpinned` is a compile-time opt-out only—it is not stored on chain. On chain, inspect `CapabilityManifest` (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`) or require them via `RunChecked`.

## Formal verification and fuzzing status

Honest status after the `BVM2` refactor:

- **Certora (`certora/`) & Kani (`kani/`): migration required.** Historical proofs (`cb2fb2d` / `f1acfa1` in Certora, `bcb85f8` in Kani) verified the retired `BVM1` codebase (`RuntimeValue`, `RegistryEntry`, 16-byte instructions). **Those proofs do not cover `BVM2`.** `BVM2` removes `OPERAND_FIELDS` (which caused Certora's unsound global-table prune at `f1acfa1`), isolates `common/src/kernel.rs`, and enables `-solanaAssertOnPanic true` in all Certora `.conf` files so migrated `BVM2` specs will verify cleanly without silent panic prunes. See [`certora/README.md`](https://github.com/Jac0xb/ballista/blob/main/certora/README.md) and [`kani/README.md`](https://github.com/Jac0xb/ballista/blob/main/kani/README.md).
- **Automated testing & property fuzzing on `BVM2`:** Active across `common` (`proptest` no-panic and generated-program suites), `programs/ballista` (host + stripped `sbpf-solana-solana` ELF with zero stack-frame warnings and zero `__multi3` calls), `tests/ballista` (Mollusk SBF end-to-end execution), `clients/js` & `clients/rust` (100% byte-for-byte cross-compiler differential parity), and `studio` (live differential tests against `clients/js`).
- **Not covered by local tests:** Arbitrary external callee behavior, upgradeable callee program changes, and mainnet live deployment.

## Key security properties

- **Strictly non-custodial:** Ballista never holds resting user funds and never signs a template's CPIs (`invoke_signed_unchecked(..., &[])`). PDA signing occurs strictly in `CreateTemplate` / `BeginTemplate` to create the template account itself.
- **Zero resting state:** Deleting `RegistryEntry` eliminated mid-run account creation, permanent per-user rent traps, and `core::mem::forget(try_borrow_mut)` borrow tricks.
- **Callee errors pass through unchanged:** Anchor programs and Ballista both start custom errors at `6000`. Always inspect transaction logs via `failedInvocation` / `explainRunError(..., { logs, expectedHeight })` before attributing a custom error code to Ballista or to an outer vs nested template; see [Errors and events](/guide/errors-and-events#which-program-failed).

See also [Trust model](/guide/trust-model) and [Failure modes and recovery](/guide/failure-modes).
