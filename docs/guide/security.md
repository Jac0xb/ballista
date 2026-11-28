# Security & failure modes

Audit status, defense-in-depth architecture, formal verification posture, and how to recover when a run, template, or grant fails.

## Audit status {#audit-status}

**Ballista is pre-release, unaudited software and is not deployed to mainnet.** No third party has audited the on-chain program, `common`, formal specifications, Ballista Studio, or either SDK. <AuditFund />

- **Devnet and localnet pre-release (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`):** Built from this repository with an active [upgrade authority](/guide/trust-model#deployments). Do not trust it with real mainnet funds.
- **Production mainnet releases:** Mainnet deployment requires completed host/cloud formal verification runs and dual independent audits first, followed by an immutable deployment under a fresh program ID with upgrade authority revoked.

## Defense-in-depth architecture

1. **Isolated zero-`unsafe` security kernel (`common/src/kernel.rs`):** Marked `#![forbid(unsafe_code)]`, this pure, allocation-free module centralizes authorization, CPI privilege ceilings, `STRICT_READONLY` and `grant_pda` writable-CPI alias checks, Strict Vault Gate (`CAP_VAULT_ELIGIBLE`), grant lifecycle authorization, `VaultOwnerInvoke` anti-self-reentry, canonical instruction decode, overflow-free 64-bit `mul64`/`divlu` arithmetic, static worst-case VM CU accounting (`<= 400,000`), and `CapabilityManifest` derivation. The verifier, on-chain program, Kani harnesses, and Certora specs all invoke this same kernel.
2. **Linear-time static verification (`ProgramView::verify`):** Runs on every `CreateTemplate`, `FinalizeTemplate`, and `RunInline`. Checks all 10 binary sections, canonical 42-opcode encodings, typed 4-bank register flow, loop-partitioned `carry_limit_*` invariants, clock-taint propagation across `grant.state`, complete table reference coverage, static worst-case CU, and `CAP_VAULT_ELIGIBLE`.
3. **Scoped custody (`PolicyVault` + `GrantAccount` + `VaultOwnerInvoke`):**
   - Direct runs (`Run`, `RunChecked`, `RunInline`) are strictly non-custodial with zero PDA CPI signing; vault/grant templates fail outside `RunAsGrant` with `GrantRequired` (`6045`).
   - Vault runs (`RunAsGrant`) isolate custody per `(owner, policy_template, salt)` inside a System-owned 0-byte `PolicyVault` PDA, hold a shared borrow of `grant_pda` during VM execution, and block writable CPI aliases to `template_pda`, `grant_pda`, and `STRICT_READONLY` slots.
   - `VaultOwnerInvoke` lets the single `owner` invoke any non-Ballista program signed by `vault_pda` to rescue assets regardless of template or grant state.
4. **Caller-attached Lighthouse post-condition trailers:** Wallets and routers append up to 16 pre/post assertions (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, and more) to any run inside Frame 1 without trusting the template author.
5. **Anti-drain and TOCTOU guards:** `OP_GUARD_SIGNER_GROUP` scans writable account-group members against external signers and `vaultSigner` slots; `OP_REVALIDATE_ACCOUNT` re-verifies owner, executable, size, and discriminator mid-run after any CPI.

## SDK compiler defaults

Both `compileTemplate` (TypeScript) and `Template::compile` (Rust) enforce stricter defaults than the raw wire format:

- Every invoked program or PDA program must pin its `address` (unless waived via `unsafeUnpinned`).
- Every account read must pin `address` or `owner`/`owners` (unless waived).
- `ed25519Signature` enforces recursive provenance on `signer`, rejecting caller inputs, row inputs, account reads, and introspected values.
- `merkleAllowlist` rejects any non-constant Merkle `root`.
- Templates using vault signing, grant state, or `OP_DUTCH_BOUNTY` must compile immutable and satisfy the Strict Vault Gate.

`unsafeUnpinned` is a compile-time opt-out only. On chain, inspect `CapabilityManifest` or enforce required bits via [`RunChecked`](/guide/trust-model#run-checked).

## Formal verification and testing

Both formal verification suites target `common/src/kernel.rs` and the zero-copy parsers under full symbolic `Address` aliasing:

- **Kani (`kani/`):** Symbolic harnesses covering the security kernel and zero-copy parsers (`wire`, `account`, `trailer`) with offline deterministic property mirrors. Host CBMC runs (`cargo kani -p ballista-kani`) are scheduled before mainnet; see [`kani/README.md`](https://github.com/Jac0xb/ballista/blob/main/kani/README.md).
- **Certora (`certora/`):** CVLR rules partitioned across primary gating rules, candidate rules, violating twins, and probes pinned to platform-tools `v1.54` with panic assertions enabled and 4 KiB SBF stack checks. Cloud `certoraSolanaProver` runs require `CERTORAKEY` and are scheduled before mainnet; see [`certora/README.md`](https://github.com/Jac0xb/ballista/blob/main/certora/README.md).
- **Automated testing and fuzzing:** Covers `common` unit/proptest suites, `programs/ballista` host tests, Mollusk SBF integration tests (`tests/ballista`), LiteSVM mainnet-snapshot protocol tests (`tests/protocols`), cross-compiler TypeScript/Rust byte-identity checks, Studio tests, and `fuzz` / `fuzz-executor`.
- **Not covered by local tests:** Arbitrary external callee behavior, upgradeable callee changes, and live mainnet execution.

## Callee error attribution

Anchor programs and Ballista both start custom errors at `6000`, and callee errors pass through unchanged. Always inspect transaction logs with `failedInvocation` / `explainRunError(..., { logs, expectedHeight })` before attributing a code to Ballista; see [Which program failed](/guide/errors-and-events#which-program-failed).

## Failure modes and recovery {#failure-modes}

### A run fails partway through

**What happens:** Nothing persists. Solana rolls back every state change in the transaction. The fee payer still pays the transaction fee.

**Recover:** Decode the error code and logs (`explainRunError` / `compiled.explain_error`), confirm which program and stack height failed, fix the inputs or accounts, and retry. See [Errors & events](/guide/errors-and-events).

### `RunChecked` rejects a template

**What happens:** Before step 0, `RunChecked` fails with `HashMismatch` (`6008`) if the stored payload hash differs from `expected_payload_hash`, or `CapabilityMismatch` (`6009`) if `CapabilityManifest` lacks a bit in `required_cap_flags`.

**Recover:** Fetch and inspect the template (`decodeTemplateAccount` / `inspectTemplate`), determine why the hash or capability bits changed (for instance, a closable template was replaced), and update the expected hash only after reviewing its disassembly.

### A Lighthouse post-condition fails

**What happens:** A malformed trailer fails before step 0 with `InvalidPostCondition` (`6031`, context `0..15` or `0xFFFF`). A violated balance, debit, owner, authority, or data check fails after execution with `PostConditionFailed` (`6032`, context `0..15`), reverting the run.

**Recover:** Check the failing assertion index (`context`). Verify that `acct_idx` indexes `runtime_accounts` (`0` = first runtime account after prefix accounts), and inspect whether slippage, fees, or an unauthorized `SPL::Approve`/`SetAuthority` triggered the failure.

### `StrictReadonlyViolation` or `SignerGroupViolation`

**What happens:**

- **`StrictReadonlyViolation` (`6029`):** A CPI tried to pass a writable account aliasing `template_pda`, `grant_pda` (during `RunAsGrant`), or a `STRICT_READONLY` slot.
- **`SignerGroupViolation` (`6030`):** `GUARD_SIGNER_GROUP` found an unauthorized writable group member matching a signer's or `vaultSigner`'s key, token owner/delegate/close authority, or mint/freeze authority—or found an unsorted/duplicate group when `requireSortedUnique` was set.

**Recover:** Inspect the caller's accounts and route accounts. Never disable `GUARD_SIGNER_GROUP` to silence an unexpected violation.

### A `PolicyVault` grant is compromised, stuck, or expired

**What happens:** A delegate key leaks, a protocol upgrades, or a scheduled grant is no longer needed. Running a revoked, expired, unready, or exhausted grant fails before step 0 with `GrantRevoked` (`6037`), `GrantExpired` (`6038`), `GrantNotReady` (`6039`), or `GrantExhausted` (`6040`).

**Recover:**

1. **Stop the delegate:** Call `RevokeGrant` (`10`) or `CloseGrant` (`11`) as `owner` (closing zeroes all grant data and refunds 100% of rent).
2. **Rescue vault assets unconditionally:** Call [`VaultOwnerInvoke`](/guide/policy-vaults#vaultownerinvoke) (`13`) as `owner` to withdraw native SOL, SPL/Token-2022 tokens, Kamino obligations, or Orca positions out of `vault_pda`.
3. **Sweep expired grant rent:** After `expiry_ts`, anyone can call `CloseGrant` (`11`) to refund 100% of rent strictly to `grant.owner`.

### Instruction trace or call depth exceeded

**What happens:** Solana caps transactions at 64 total instructions (`MaxInstructionTraceLengthExceeded`) and 5 call frames (`CallDepth`).

**Recover:** Count nested `invoke` lines in simulation logs and reduce batch rows or `repeat` counts. Replace nested Ballista CPIs with [compile-time module inlining](/guide/accounts-and-cpis#compile-time-composition) so composed workflows stay in Frame 1.

### A stored template has a bug or the creator key is compromised

- **Closable finalized template (`immutable: false`):** Call `CloseTemplate` (`5`) as `creator` to reclaim 100% of rent and publish a fixed version. If the creator key is compromised, callers using `RunChecked` automatically reject a swapped template.
- **Immutable finalized template (`immutable: true`):** Bytecode can never be modified or closed (`TemplateImmutable`, `6005`), even by a compromised creator key. Publish fixes under a new `templateId` (`findFreeTemplateId`) and migrate callers.
- **Unfinished upload (`state == UPLOADING`):** Cancel with `CancelTemplate` (`4`) to reclaim 100% of rent.

### A called protocol changes its layout

**What happens:** If a callee upgrades its struct layout or instruction ABI, discriminator pins, `minDataLength`, `revalidateAccount`, or `require` checks reject the run—or the callee itself errors.

**Recover:** Close obsolete closable templates (or publish a new `templateId`), update offsets and discriminators against the callee's new IDL, and test on localnet before switching callers.
