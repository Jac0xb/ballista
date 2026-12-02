# Ballista On-Chain Formal Specification (`BVM2`)

Ballista (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is a single-program SVM bytecode engine (`BVM2`) with caller-attached Lighthouse v2 post-conditions, single-owner `PolicyVault` / `GrantAccount` delegated execution, and capped SOL protocol creation fees (`FeeConfig`).

This document specifies all 39 security invariants of the on-chain program, organized by threat model and property class. Every invariant maps directly to code in `common/` and `programs/ballista/`, to its verification artifacts (Kani, Certora, violating twins, SBF tests, and unbounded Lean 4 obligations), and to the trusted Solana runtime assumptions underneath.

---

## 1. Threat Model & Assets at Risk

### Assets at Risk
1. **SOL and SPL / Token-2022 balances held by a `PolicyVault` PDA** (`["vault", owner, policy_template, salt_le, vault_bump]`).
2. **Caller SOL and SPL / Token-2022 balances** authorized during `Run`, `RunChecked`, `RunInline`, or `RunAsGrant`.
3. **Rent lamports** stored in `TemplateAccount`, `GrantAccount`, and `FeeConfig` PDAs.
4. **Protocol creation fee revenue** routed to `FeeConfig.treasury` on `CreateTemplate`, `FinalizeTemplate`, and `CreateGrant`.
5. **Integrity of on-chain program state**: finalized `TemplateAccount` bytecode and `CapabilityManifest`, `GrantAccount` counters/flags/inline state, and `FeeConfig` authority/caps/freeze status.

### Adversary Capabilities
We assume a fully adversarial transaction builder who controls:
- All instruction discriminators (`0..=15`), headers, `run_data`, `bound_params`, and post-condition trailers.
- All account lists, including **duplicate accounts (aliasing)**, substituted accounts, wrong owners, pre-funded dust PDAs, and transaction-wide writability unions from sibling instructions.
- Arbitrary unverified `BVM2` bytecode submitted to `CreateTemplate`, `WriteTemplateChunk`, `FinalizeTemplate`, or `RunInline`.
- Arbitrary third-party CPI target programs (when not pinned) and arbitrary return data from external callees.
- A malicious keeper or private delegate attempting to drain a `PolicyVault`, steal grant rent, replay a revoked/exhausted/expired grant, or branch on `Clock` to pass simulation and fail or drain on-chain.
- A compromised or hostile `FeeConfig.authority` attempting to exceed hard protocol fee caps (`0.1 / 0.02 SOL`), unfreeze a frozen config, brick governance, or redirect fees into program-owned accounts.

### Non-Goals
- Ballista is **not** a multisig. Every `PolicyVault` has one `owner` pubkey (EOA, hardware wallet, or external multisig PDA such as Squads).
- Ballista does not audit the internal business logic of external CPI callees beyond account privilege ceilings, `STRICT_READONLY` write isolation, `GUARD_SIGNER_GROUP` scanning, and Lighthouse v2 post-conditions.

---

## 2. Invariants by Property Class

### 2.1 Custody, Delegation & Aliasing (`INV-CUSTODY-01..08`)

#### `INV-CUSTODY-01` — Single-Owner `PolicyVault` Isolation
Every `PolicyVault` PDA derives uniquely from `["vault", owner, policy_template, salt_le, vault_bump]` under `crate::ID` (`BLSTAm...`), is never owned by `crate::ID`, and has no on-chain state owned by Ballista.
- **Enforcement**: `processor/grant.rs` (`create_grant`, `run_as_grant`, `vault_owner_invoke`), `kernel::authorize_vault_owner_invoke`, `kernel::check_account_constraint_ex`.
- **Failure modes**: Wrong derivation or Ballista-owned `vault_pda` returns `InvalidVaultAccount` (`6046`).

#### `INV-CUSTODY-02` — Strict PDA Signing Boundary
Ballista invokes `invoke_signed` with non-empty signer seeds in **four** contexts only:
1. `TemplateAccount` PDA creation (`["template", creator, template_id_le, bump]`) in `CreateTemplate` (`0`) and `BeginTemplate` (`1`) — System Program CPIs only.
2. `GrantAccount` PDA creation (`["grant", vault_pda, grant_id_le, grant_bump]`) in `CreateGrant` (`9`) — System Program CPIs only.
3. `FeeConfig` PDA creation (`["fee_config", bump]`) in `InitFeeConfig` (`14`) — System Program CPIs only.
4. `PolicyVault` PDA signing (`["vault", owner, policy_template, salt_le, vault_bump]`) strictly in:
   - `RunAsGrant` (`12`) via `OP_INVOKE_VAULT_SIGNED` (`38`) on a `CAP_VAULT_ELIGIBLE` template, restricted to `active_vault_pda` via `authorize_vault_cpi_signer` and `ACCOUNT_VAULT_SIGNER`;
   - `VaultOwnerInvoke` (`13`) signed by `owner`.

Standard `Run` (`6`), `RunChecked` (`7`), `RunInline` (`8`), and `OP_INVOKE` (`34`) **never** pass PDA signer seeds (`&[]`) and reject `ACCOUNT_VAULT_SIGNER` statically and dynamically.
- **Enforcement**: `lib.rs`, `processor/execute.rs` (`dispatch_invoke`, `invoke_cpi_build`, `invoke_with_vault_signer`), `kernel::authorize_cpi_account_flags_ex`, `kernel::authorize_vault_cpi_signer`.

#### `INV-CUSTODY-03` — `VaultOwnerInvoke` Safety & Privilege Ceiling
`VaultOwnerInvoke` (`13`) succeeds only if:
1. `accounts.len() <= 64` and `cpi_data.len() <= 4_096`.
2. `owner.is_signer() == true`.
3. `target_program != crate::ID` (`SelfReentryForbidden`, `6047`) and `target_program.executable() == true`.
4. `!vault_pda.owned_by(&crate::ID)` and `vault_pda == create_vault_address(owner, policy_template, salt, vault_bump)`.
5. If `VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS` is set, no bit above `cpi_accounts.len()` is set in `writable_mask | signer_mask`.
6. For every forwarded CPI account `i`:
   - `meta.is_writable => acct.is_writable()`.
   - `meta.is_signer => acct.is_signer() || acct.address() == vault_pda.address()`.
- **Enforcement**: `processor/grant.rs::vault_owner_invoke`, `kernel::authorize_vault_owner_invoke`, `kernel::authorize_owner_invoke_account`.

#### `INV-CUSTODY-04` — Unconditional `VaultOwnerInvoke` Escape-Hatch Liveness
A `PolicyVault` `owner` can always rescue SOL, SPL tokens, or arbitrary external protocol positions via `VaultOwnerInvoke` (`13`).
- `VaultOwnerInvoke` never reads `TemplateAccount`, `GrantAccount`, `Clock`, or `FeeConfig`.
- `VaultOwnerInvoke` charges `0` protocol fee regardless of `FeeConfig` state.
- Revoking, expiring, exhausting, or closing every grant—or setting protocol fees to their maximum—cannot block `VaultOwnerInvoke`.
- **Enforcement**: `processor/grant.rs::vault_owner_invoke` (structural independence from template/grant/clock/fee state).

#### `INV-CUSTODY-05` — `GrantAccount` Creation & Execution Authorization
`CreateGrant` (`9`) accepts a grant only if:
1. `owner.is_signer() && payer.is_signer() && payer.is_writable() && grant_pda.is_writable()`.
2. `template` is owned by `crate::ID`, parses as `TemplateAccount`, has `state == FINALIZED`, and satisfies `is_vault_eligible(cap_flags)` (both `CAP_VAULT_ELIGIBLE` and all 6 bits of `CAP_VAULT_ELIGIBLE_REQUIREMENTS`).
3. `flags & !GRANT_CREATE_FLAGS_MASK == 0` (`GRANT_FLAG_REVOKED` is forbidden at creation), `state_len <= 128`, `initial_state.is_empty() || initial_state.len() == state_len`, `expiry_ts >= 0`, `AUTO_CLOSE_ON_EXHAUST => max_runs > 0`, and `PUBLIC_DELEGATE <=> delegate == [0; 32]`.
4. `grant_pda` equals `get_grant_address(vault_pda, grant_id)`, is System-owned, has empty data, and `grant_pda != payer`.

`RunAsGrant` (`12`) executes only if:
1. `template` is finalized and owned by `crate::ID`, `grant_pda` is writable and owned by `crate::ID`, and both `vault_pda` and `grant_pda` match header PDA derivations (`!vault_pda.owned_by(&crate::ID)`).
2. `template.address() == grant.policy_template`, `template.payload_hash == grant.template_payload_hash`, and `is_vault_eligible(template.cap_flags)`.
3. `(grant.flags & GRANT_FLAG_REVOKED) == 0`.
4. Either `PUBLIC_DELEGATE` is set, or `caller.is_signer() && caller.address() == grant.delegate`.
5. `expiry_ts == 0 || (expiry_ts > 0 && clock.unix_timestamp <= expiry_ts)`.
6. `ready_slot == 0 || clock.slot >= ready_slot`.
7. `(max_runs == 0 || runs_used < max_runs)` and `runs_used.checked_add(1).is_some()` (blocks `u32::MAX` wrap).
8. `sha256(bound_params) == grant.bound_params_hash` (using `EMPTY_BOUND_PARAMS_HASH` when empty).
9. If `AUTO_CLOSE_ON_EXHAUST`, `rent_recipient` is present, writable, equals `grant.owner`, and does not equal `grant_pda`.
10. `runs_used` increments by exactly `1` before VM execution; `will_auto_close <=> auto_close && max_runs > 0 && new_runs_used == max_runs`.
- **Enforcement**: `processor/grant.rs::{create_grant, run_as_grant}`, `kernel::{authorize_create_grant, authorize_grant_run}`, `template/account.rs::GrantAccount::parse`.

#### `INV-CUSTODY-06` — Grant Revocation Irreversibility & Anti-Rent-Theft
1. `RevokeGrant` (`10`) succeeds iff `owner.is_signer()`, `grant_pda` is writable and owned by `crate::ID`, `grant_pda` matches its header PDA, and `owner.address() == grant.owner`. It sets `GRANT_FLAG_REVOKED` (`1 << 2`) idempotently. No instruction clears `GRANT_FLAG_REVOKED`.
2. `CloseGrant` (`11`) always rejects `rent_recipient == grant_pda` (`InvalidRentRecipient`, `6042`), even when `authority == grant.owner`, preventing self-alias lamport burn.
3. If `authority == grant.owner` (signed), `CloseGrant` closes the grant at any time to any writable non-grant `rent_recipient`.
4. If `authority != grant.owner` (permissionless expiry sweep), `CloseGrant` succeeds iff `expiry_ts > 0`, `clock.unix_timestamp > expiry_ts`, and `rent_recipient == grant.owner` (preventing rent theft).
5. On close (`CloseGrant` or `AUTO_CLOSE_ON_EXHAUST`), `grant_pda` data is zeroed, all `grant_pda` lamports transfer to `rent_recipient` via `checked_add`, `grant_pda` lamports become `0`, and `grant_pda.close()` executes.
- **Enforcement**: `processor/grant.rs::{revoke_grant, close_grant, zero_and_close_grant}`, `kernel::{authorize_grant_revoke, authorize_grant_close}`.

#### `INV-CUSTODY-07` — `TemplateAccount` Lifecycle & Immutability
1. `WriteTemplateChunk` (`2`), `FinalizeTemplate` (`3`), and `CancelTemplate` (`4`) require `creator.is_signer()`, matching header creator + PDA, and `state == UPLOADING`.
2. `WriteTemplateChunk` requires sequential `offset == written_len` and `offset + bytes.len() <= payload_len`.
3. `FinalizeTemplate` requires `written_len == payload_len`, `sha256(payload) == header.payload_hash`, and `ProgramView::parse(payload)?.verify(...) == Ok(manifest)`.
4. Uploading templates never pass `TemplateAccount::finalized_unchecked` or `TemplateAccount::finalized_program`.
5. `CloseTemplate` (`5`) requires `state == FINALIZED` and `(flags & TEMPLATE_FLAG_IMMUTABLE) == 0`; immutable templates can never be closed (`TemplateImmutable`, `6005`).
6. `RunChecked` (`7`) checks `actual_payload_hash == expected_payload_hash` before `(actual_cap_flags & required_cap_flags) == required_cap_flags`.
- **Enforcement**: `lib.rs`, `kernel::{authorize_lifecycle_transition, authorize_run_checked}`, `template/account.rs::TemplateAccount`.

#### `INV-CUSTODY-08` — Duplicate-Account & Aliasing Safety
Across all instructions, aliasing any two account slots cannot corrupt Ballista-owned state, double-borrow mutably, or burn lamports:
1. During `Run`, `RunChecked`, and `RunAsGrant`, `template` holds a shared borrow (`template.try_borrow()?`) for the entire instruction, and during `RunAsGrant`, `grant_pda` holds a shared borrow (`grant_pda.try_borrow()?`) for the entire VM execution.
2. Every writable CPI meta (fixed, row, forwarded group, or cached-loop rebound row) passes `check_writable_vault_cpi_target_masked`, rejecting any alias to `template` (when `template.is_writable()`), `grant_pda`, or any `ACCOUNT_STRICT_READONLY` slot (`StrictReadonlyViolation`, `6030`).
3. `CreateGrant` rejects `grant_pda == payer`; `CloseGrant` and `AUTO_CLOSE_ON_EXHAUST` reject `rent_recipient == grant_pda`; `InitFeeConfig` rejects `fee_config == payer`.
- **Enforcement**: `lib.rs`, `processor/{grant,execute,fee}.rs`, `kernel::{check_writable_vault_cpi_target_masked, authorize_vault_cpi, authorize_grant_close, authorize_init_fee_config}`.

---

### 2.2 Protocol Creation Fees (`INV-FEE-01..07`)

#### `INV-FEE-01` — Zero-Bypass Across All Charged Creation Paths
All three creation instructions that finalize persistent Ballista accounts charge protocol creation fees:
- `CreateTemplate` (`0`) and `FinalizeTemplate` (`3`) invoke `prepare_creation_fee(..., FeeKind::Template, ...)` and `collect_creation_fee`.
- `CreateGrant` (`9`) invokes `prepare_creation_fee(..., FeeKind::Grant, ...)` and `collect_creation_fee`.
- Chunked uploads (`BeginTemplate` -> `WriteTemplateChunk` -> `FinalizeTemplate`) cannot bypass the template fee because `FinalizeTemplate` collects the fee before marking `state = FINALIZED`.
- Whenever `FeeConfig` resolves to `Initialized` with `fee > 0`, execution cannot return `Ok(())` unless `decision.lamports == fee` and either `payer != treasury` (invoking `SystemProgram::Transfer(payer -> treasury, fee)`) or `payer == treasury` (self-payment, net `0` delta).
- **Enforcement**: `lib.rs::{create_template, finalize_template}`, `processor/grant.rs::create_grant`, `processor/fee.rs::{prepare_creation_fee, collect_creation_fee}`, `kernel::authorize_creation_fee`.

#### `INV-FEE-02` — Fail-Closed `FeeConfig` State Resolution
`resolve_fee_config_state` accepts only two states for the canonical `["fee_config"]` PDA:
1. `owner == SYSTEM_PROGRAM_ADDRESS && data.is_empty()` -> `FeeConfigAccountState::Uninitialized` (`0` fee, `should_transfer = false`).
2. `owner == crate::ID && FeeConfigAccount::parse(data).is_ok() && header.bump() == expected_bump && treasury != fee_config && treasury != crate::ID` -> `FeeConfigAccountState::Initialized { ... }`.

Any other account—wrong PDA address, non-empty System-owned account, wrong owner, wrong length (`!= 88`), corrupt header, wrong bump, or missing `fee_config` account—fails closed with `InvalidFeeConfig` (`6052`) or `NotEnoughAccountKeys`.
- **Enforcement**: `processor/fee.rs::prepare_creation_fee`, `kernel::resolve_fee_config_state`, `template/account.rs::FeeConfigAccount::parse`.

#### `INV-FEE-03` — Hard Protocol Fee Ceilings
Protocol fees can never exceed hard-coded caps under any authority or state:
- `template_fee_lamports <= MAX_TEMPLATE_FEE_LAMPORTS` (`100_000_000` lamports = `0.1 SOL`).
- `grant_fee_lamports <= MAX_GRANT_FEE_LAMPORTS` (`20_000_000` lamports = `0.02 SOL`).
- Enforced at four independent boundaries: `validate_fee_config_params` (`InitFeeConfig` / `UpdateFeeConfig`), `FeeConfigHeader::new`, `FeeConfigAccount::parse` / `fee_config_header_mut`, and defense-in-depth inside `authorize_creation_fee` (`FeeExceedsCap`, `6056`).

#### `INV-FEE-04` — BPF Upgrade Authority Gate & Pre-Fund DoS Resistance
`InitFeeConfig` (`14`) requires:
1. Exact 5 accounts `[upgrade_authority(s), payer(s,w), program_data(ro), fee_config(w), system_program(ro,exec)]`.
2. `program_data` matches `get_program_data_address()` (`[crate::ID]` under `BPFLoaderUpgradeab1e11111111111111111111111`), is owned by `BPFLoaderUpgradeab1e...`, has `len >= 45`, discriminator `== 3` (`ProgramData`), bincode `Option` tag `byte[12] == 1` (`Some`), and `bytes[13..45] == upgrade_authority.address()`. Immutable programs (`byte[12] == 0`) are rejected (`InvalidFeeAuthority`, `6054`).
3. If `fee_config` is already owned by `crate::ID`, returns `FeeConfigAlreadyInitialized` (`6053`).
4. Uses `Transfer(shortfall)` (only if `lamports < rent_min`) + `Allocate` + `Assign` (never `CreateAccount`), so dust pre-funding cannot DoS initialization.
- **Enforcement**: `processor/fee.rs::init_fee_config`, `kernel::{authorize_program_upgrade_authority, authorize_init_fee_config}`.

#### `INV-FEE-05` — Irreversible Freeze & Non-Bricking Governance
1. **Freeze biconditional**: `(flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY != 0) <=> (new_authority == [0u8; 32])`; mismatch fails with `InvalidFreezeConfig` / `InvalidInstructionData`.
2. **Non-bricking authority (Refinement B)**: A live non-zero `authority` cannot equal `fee_config` or `crate::ID` (`InvalidFeeAuthority`, `6054`).
3. **Update authority**: `UpdateFeeConfig` (`15`) requires exact 2 accounts `[authority(s), fee_config(w)]`, canonical Ballista-owned `fee_config` with valid bump, and `authority == current.authority`.
4. **Irreversible freeze**: Once `current.authority == [0u8; 32]`, every signed writable `UpdateFeeConfig` fails with `FeeConfigFrozen` (`6055`) and mutates zero bytes. No instruction closes `FeeConfig`.
- **Enforcement**: `processor/fee.rs::update_fee_config`, `kernel::{validate_fee_config_params, authorize_update_fee_config}`.

#### `INV-FEE-06` — Treasury Validity & Anti-Aliasing
1. `treasury` can never be `[0u8; 32]`, `fee_config`, or `crate::ID` (checked at config write, state resolution, and fee collection).
2. On any charged creation with `fee > 0`, the trailing `treasury` account must be present, match `config.treasury`, be writable, NOT be owned by `crate::ID`, and NOT alias any forbidden account:
   - `CreateTemplate` / `FinalizeTemplate`: `forbidden = [template]`.
   - `CreateGrant`: `forbidden = [template, grant_pda, vault_pda]`.
3. **Writable payer (Refinement C)**: When `payer != treasury` (`should_transfer == true`), `payer.is_writable()` must be true (`AccountNotWritable`, `6033`). When `payer == treasury`, `should_transfer == false` skips the System Transfer CPI.
- **Enforcement**: `processor/fee.rs::prepare_creation_fee`, `kernel::authorize_creation_fee`.

#### `INV-FEE-07` — Zero Fee on All 11 Free Instructions & Lamport Conservation
1. All 11 non-creation user instructions charge `0` protocol fee and never require `FeeConfig` or `treasury`: `BeginTemplate` (`1`), `WriteTemplateChunk` (`2`), `CancelTemplate` (`4`), `CloseTemplate` (`5`), `Run` (`6`), `RunChecked` (`7`), `RunInline` (`8`), `RevokeGrant` (`10`), `CloseGrant` (`11`), `RunAsGrant` (`12`), `VaultOwnerInvoke` (`13`).
2. On charged instructions with `fee > 0`:
   - If `payer != treasury`: `post(treasury) == pre(treasury) + fee` and `post(payer) == pre(payer) - rent_shortfall - fee`.
   - If `payer == treasury`: `post(treasury) == pre(treasury) - rent_shortfall` (no fee transfer CPI).
- **Enforcement**: `lib.rs`, `processor/{fee,grant}.rs`, SBF Mollusk & LiteSVM suites.

---

### 2.3 Static Verifier Soundness (`INV-VERIFY-01..08`)

#### `INV-VERIFY-01` — Total Wire Parsing & Canonical Instruction Framing
1. `ProgramView::parse(bytes)` never panics, prioritizes `PayloadTooLarge (> 10_240 B) > Truncated (< 48 B) > InvalidMagic (!= b"BVM2") > UnsupportedVersion (!= 2)`, rejects nonzero reserved flags, and tiles all 9 sections back-to-back from byte `48` to `bytes.len()`.
2. `ProgramView::parse_finalized(bytes)` accepts every valid `ProgramView::parse` payload with pointer-identical slices across all 9 sections.
3. Pure-`match` `verify_instruction_canonical(w0, w1, w2, pc)` never panics, agrees with `instruction_word_len(w0) ∈ {Some(1), Some(2), Some(3)}`, and rejects every unknown opcode (`0` or `> 42`), unknown sub-op, invalid flag bit, or nonzero unused byte.
- **Enforcement**: `common/src/template/wire.rs`, `common/src/kernel.rs::{instruction_word_len, verify_instruction_canonical}`.

#### `INV-VERIFY-02` — Definite Initialization & 4-Bank Type Preservation
If `ProgramView::verify` returns `Ok(_)`, then along every reachable execution path:
1. Every register read targets an index `< header.regs_for_bank(bank)` that was definitely initialized prior to the read.
2. The register's dynamic value matches the exact static `RegType` (`Bool`, `U64`, `I64` in `w64`; `U128`, `I128` in `w128`; `Pubkey` in `pk`; `Bytes` in `bytes`) required by the consuming instruction.
3. For `BANK_BYTES`, `actual_len <= slot.bytes_max_len <= MAX_RETURN_DATA_LEN (1_024)`.
- **Enforcement**: `common/src/template/verify.rs` (`Env`, `require_reg`, `require_any_in_bank`, `write_reg`).

#### `INV-VERIFY-03` — Loop Carry, Nesting, Scope & Iteration Bounds
1. Loops cannot nest (`scope.in_loop()` rejects inner `OP_FOREACH` / `OP_REPEAT`).
2. Total loops `<= MAX_LOOPS (8)`; `OP_FOREACH` appears iff `header.batch_stride() > 0`; `batch_min_iterations <= batch_max_iterations`; `fixed + stride * max_iter <= 64`; `fixed_in + row_in * max_iter <= 256`.
3. `OP_REPEAT` requires `max_passes >= 1` (`f2 > 0`), `body_words > 0`, and a `U64` count register.
4. Carried registers (`reg < carry_limit_for_bank`) written inside a loop must be initialized **before** the loop with identical `RegType` and (for `BANK_BYTES`) `new.bytes_max_len <= pre.bytes_max_len`.
5. Scratch registers (`reg >= carry_limit_for_bank`) are cleared on loop entry and loop exit, preventing uninitialized reads on iteration `0` or after zero-pass loops.
6. Row accounts (`0x80` bit) and row inputs (`0x80` bit) are accepted only inside `LoopScope::Rows` (`OP_FOREACH`).
- **Enforcement**: `common/src/template/verify.rs` (`verify_header_limits`, `verify_loop`, `write_reg`, `resolve_account_in_scope`).

#### `INV-VERIFY-04` — Structured `IF`/`ELSE`/`ENDIF` Merge Soundness
1. Branch nesting depth never exceeds `MAX_IF_DEPTH (4)`; every `OP_IF` / `OP_ELSE` has `skip >= 3` and lands cleanly on its matching `OP_ELSE` / `OP_ENDIF` within its enclosing limit; no multi-word instruction straddles a branch delimiter.
2. At `OP_ENDIF`, `Env::join` computes the sound lattice meet/join of the `then` and `else` (or fallthrough) exit states:
   - Register remains initialized iff initialized in **both** branches with identical `RegType`; `bytes_max_len = max(a, b)`; `tainted = a.tainted || b.tainted`.
   - `guarded_fixed` and `guarded_row` intersect (`&=`); `has_invoked` intersects (`&=`).
   - `has_set_return_data` and `grant_state_clock_tainted` union (`|=`).
   - Worst-case CPIs and CU take `max(then, else)` plus branch overhead (`30 CU`).
- **Enforcement**: `common/src/template/verify.rs` (`Env::join`, `verify_block`).

#### `INV-VERIFY-05` — Resource Caps & Complete Table Reference Coverage
1. `1 <= total_instructions <= MAX_VM_INSTRUCTIONS (512)`.
2. `expanded_cpis <= MAX_EXPANDED_CPIS (64)`.
3. `worst_case_vm_cu = static_base_cu(...) + body_cu <= MAX_WORST_CASE_VM_CU (400_000)` using checked arithmetic.
4. `verify_references` confirms every entry in `cpis`, `cpi_accounts`, `data_segments`, `consts_u64`, and `pubkeys` is referenced by verified instructions or account constraints—zero dead or unvalidated records can hide in a finalized template.
5. `OP_SET_RETURN_DATA` is forbidden in loops, allowed at most once, and forbids any subsequent `OP_INVOKE` / `OP_INVOKE_VAULT_SIGNED`.
6. `OP_EMIT` requires a leading literal segment of length `>= 4` not starting with `b"BEV"`.
- **Enforcement**: `common/src/template/verify.rs` (`verify`, `verify_references`), `common/src/kernel.rs::{static_base_cu, static_instruction_cu}`.

#### `INV-VERIFY-06` — Sound `CAP_NO_CLOCK_BRANCH` Taint Tracking
If `manifest.cap_flags() & CAP_NO_CLOCK_BRANCH != 0`, no control-flow decision (`OP_IF`, `OP_REPEAT` count, `OP_BREAK_IF`, or conditional `OP_INVOKE` / `OP_INVOKE_VAULT_SIGNED`) depends on `OP_CLOCK` or `OP_DUTCH_BOUNTY`.
- Both `OP_CLOCK` and `OP_DUTCH_BOUNTY` mark their output register `tainted = true` and clear `CAP_NO_CLOCK`.
- Taint propagates through every pure and memory instruction, including `OP_WRITE_GRANT_STATE` -> `env.grant_state_clock_tainted` -> `OP_READ_GRANT_STATE`.
- Loops run a bounded `<= 3`-pass conservative taint fixpoint over carried registers and `grant_state_clock_tainted` (pass 3 taints every carried register and grant state written anywhere in the loop if pass 2 did not stabilize), guaranteeing soundness in `O(body)` time.
- **Enforcement**: `common/src/template/verify.rs` (`verify_loop`, `verify_instruction`, `Env::join`).

#### `INV-VERIFY-07` — `CAP_VAULT_ELIGIBLE` 6-Bit Strict Vault Gate
`CAP_VAULT_ELIGIBLE` (`1 << 12`) is set by `derive_capability_manifest` iff all 6 bits of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` (`0x085B`) hold:
1. `CAP_IMMUTABLE` (`1 << 11`)
2. `CAP_ALL_PROGRAMS_PINNED` (`1 << 0`)
3. `CAP_ALL_READS_PINNED` (`1 << 1`)
4. `CAP_NO_SELF_REENTRY` (`1 << 3`)
5. `CAP_NO_CLOCK_BRANCH` (`1 << 4`)
6. `CAP_NO_UNSCANNED_GROUPS` (`1 << 6`)

If any vault/grant feature bit in `CAP_VAULT_FEATURE_MASK` (`CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY`) is set, `check_strict_vault_gate` rejects the template with `TemplateError::VaultPolicyNotEligible(missing_mask)` (`6138`) unless all 6 bits hold.
- **Enforcement**: `common/src/kernel.rs::{is_vault_eligible, check_strict_vault_gate, derive_capability_manifest}`, `common/src/template/verify.rs`.

#### `INV-VERIFY-08` — Static-to-Dynamic Safety Contract
`ProgramView::verify` guarantees every static precondition trusted by the executor:
1. `OP_READ_ACCOUNT(READ_BYTES)` targets only `ACCOUNT_STRICT_READONLY` or a non-writable account in a zero-CPI template.
2. Every `CpiAccountRecord` passes `authorize_cpi_account_flags_static_ex(constraint.flags, rec.flags, allow_vault_signer)`, which agrees identically with runtime `authorize_cpi_account_flags_ex`.
3. `OP_INVOKE_VAULT_SIGNED` has at least one `ACCOUNT_VAULT_SIGNER` record; `OP_INVOKE` has zero.
4. `OP_IX_META` / `OP_IX_READ` pin their sysvar slot to `INSTRUCTIONS_SYSVAR_ID`.
5. `OP_CAPTURE_RETURN_DATA` with `expected_prog == NO_INDEX` requires `env.has_invoked == true` on all incoming paths.
6. Every `OP_INVOKE*` forwarding an account group with a `SIGNER` or `VAULT_SIGNER` record clears `CAP_NO_UNSCANNED_GROUPS` unless `(group, signer_ref)` was guarded by `OP_GUARD_SIGNER_GROUP` (with `ALLOW_SIGNER_WRITABLE == 0`) on every incoming path.
- **Enforcement**: `common/src/template/verify.rs`.

---

### 2.4 VM Execution, Arithmetic & Guard Semantics (`INV-VM-01..07`)

#### `INV-VM-01` — 42-Opcode Reference Semantics Equivalence
For every verified `BVM2` program, executing all 42 opcodes (`1..=42` — including 26 `OP_ALU_64` sub-ops, 31 `OP_ALU_128` sub-ops, `OP_CMP_64`, `OP_CMP_128`, `OP_EQ_FIXED`, `OP_SELECT`, `OP_REQUIRE`, control flow, account/byte/grant/bound-param reads, Merkle/SHA-256/PDA, introspection, emit/return-data, guard, and CPI) produces the exact register state, side effects, or custom error (`6000..=6057`) defined by the canonical BVM2 reference semantics, with zero panics.
- **Enforcement**: `programs/ballista/src/processor/execute.rs`.

#### `INV-VM-02` — Exact Full-Width Arithmetic & Dutch Bounty
1. `mul64(a, b)` equals exact `(a as u128) * (b as u128)` for all `a, b: u64`; `full_product(a, b)` equals exact 256-bit `a * b` for all `a, b: u128` (zero compiler-rt `__multi3` / `__udivti3` calls).
2. `checked_mul_u128`, `checked_mul_i128`, `div_rem_u128`, `div_rem_i128` match Rust checked arithmetic (`DivisionByZero` on `b == 0`; `ArithmeticOverflow` on overflow or `i128::MIN / -1`).
3. `mul_div_u64(a, b, c, round_up)` and `mul_div_u128(a, b, c, round_up)`:
   - Reject `c == 0` (`DivisionByZero`) and `high >= c` (`ArithmeticOverflow`).
   - For `round_up == false`, return exact `q = floor(a * b / c)`, satisfying `q * c <= a * b < (q + 1) * c`.
   - For `round_up == true`, return exact `ceil(a * b / c)` (or `ArithmeticOverflow` if `q == MAX` and `rem != 0`).
4. `pow10_u64(e)` returns `10^e` iff `e <= 19`; `pow10_u128(e)` returns `10^e` iff `e <= 38`; larger exponents return `ArithmeticOverflow`.
5. `shl_u64` / `shl_u128` fail with `ArithmeticOverflow` if any `1` bit shifts out; `shr_u64` / `shr_u128` return `0` for shift `>= width`.
6. `signed_delta` computes exact `after - before` in all 4 modes (`U64_TO_I64`, `U64_TO_I128`, `I64_TO_I128`, `U128_TO_I128`), failing with `ArithmeticOverflow` iff the exact mathematical difference lies outside the destination signed type.
7. `compute_dutch_bounty(min, max, ready, dur, slot)` returns `None` iff `min > max`, returns `Some(max)` if `dur == 0` or `slot - ready >= dur` (even when `ready + dur` overflows `u64`), returns `Some(min)` if `slot <= ready`, and otherwise returns `min + floor((max - min) * (slot - ready) / dur)`, satisfying `min <= b(s1) <= b(s2) <= max` for all `s1 <= s2`.
- **Enforcement**: `common/src/math.rs` (`mul64`, `divlu`, `full_product`, `checked_mul_*`, `div_rem_*`, `mul_div_*`, `pow10_*`, `shl_*`, `shr_*`, `signed_delta_*`), `common/src/kernel.rs::compute_dutch_bounty`, `programs/ballista/src/processor/math.rs`, `processor/execute.rs::exec_signed_delta`.

#### `INV-VM-03` — Runtime Account Validation, Revalidation & CPI Ceiling
1. `validate_runtime_accounts` enforces `accounts.len() <= 64`, exact `fixed + iterations * stride + sum(group_lengths) == accounts.len()`, `batch_min_iterations <= iterations <= batch_max_iterations`, and `AccountConstraint` v2 matching `kernel::check_account_constraint_ex` (never rejecting tx-wide `is_writable == true` on `ACCOUNT_STRICT_READONLY` slots).
2. `OP_REVALIDATE_ACCOUNT` re-checks the slot's full constraint after CPI mutations.
3. Every CPI enforces `accounts_len + group_len <= MAX_CPI_ACCOUNTS (64)`, `data.len() <= min(desc.max_data_len(), 4_096)`, and `authorize_cpi_account_flags_ex`.
- **Enforcement**: `processor/execute.rs` (`validate_runtime_accounts_inner`, `validate_account`, `invoke_cpi_build`), `kernel::{check_account_constraint_ex, authorize_cpi_account_flags_ex}`.

#### `INV-VM-04` — `STRICT_READONLY`, `template`, and `grant` Write Isolation
No CPI invoked by `OP_INVOKE` or `OP_INVOKE_VAULT_SIGNED`—whether direct, forwarded via an account group, or rebound on a cached loop pass (`invoke_cpi_reused` / `invoke_cpi_reused_vault`)—can ever pass `is_writable == true` for any account whose address equals `template` (when `template.is_writable()`), `grant_pda`, or any `ACCOUNT_STRICT_READONLY` slot.
- `loop_cache_plan` caches only loops containing a single identical `(cpi_idx, is_vault)` descriptor, marks `data_invariant` only when no register read by that CPI's segments is written anywhere in the loop body, and `rebind_row_accounts` re-evaluates `ACCOUNT_DYNAMIC_WRITABLE` and `is_writable_cpi_target_allowed_origin` on every row pass.
- **Enforcement**: `processor/execute.rs` (`invoke_cpi_build`, `rebind_row_accounts`, `loop_cache_plan`), `kernel::check_writable_vault_cpi_target_masked`.

#### `INV-VM-05` — `OP_GUARD_SIGNER_GROUP` Anti-Drain & Sorted-Unique Scanner
For a runtime group slice `members` and target `signer` account:
1. Unknown flag bits (`flags & !GUARD_FLAGS_MASK != 0`) fail with `InvalidTemplateProgram`.
2. If `GUARD_FLAG_REQUIRE_SORTED_UNIQUE` is set, every adjacent pair must satisfy strict lexicographical order `members[k].address < members[k + 1].address` (rejecting both unsorted and duplicate accounts).
3. For every **writable** member not matching any runtime account whitelisted by `allowed_mask`:
   - If `GUARD_FLAG_ALLOW_SIGNER_WRITABLE == 0` and `member.address == signer.address`, fail with `SignerGroupViolation` (`6031`).
   - If `member.owner` is `TOKEN_PROGRAM_ADDRESS` or `TOKEN_2022_PROGRAM_ADDRESS`:
     - **Mint** (`data.len() == 82` or `(is_token_2022 && data.len() > 165 && data[165] == 1)`): fail if `COption<Pubkey>` `mint_authority` (`0..36`) or `freeze_authority` (`46..82`) has `tag != 0 && key == signer.address`.
     - **Token account** (`data.len() >= 165`, not a Token-2022 Mint): fail if `owner` (`32..64`) `== signer.address`, or `COption<Pubkey>` `delegate` (`72..108`) or `close_authority` (`129..165`) has `tag != 0 && key == signer.address`.
- **Enforcement**: `common/src/guard.rs` (`#![forbid(unsafe_code)]`), `programs/ballista/src/processor/guard.rs` (`#[forbid(unsafe_code)]`).

#### `INV-VM-06` — Grant-Context Execution Isolation & Output Attribution
1. `OP_INVOKE_VAULT_SIGNED`, `OP_READ_BOUND_PARAM`, `OP_READ_GRANT_STATE`, `OP_WRITE_GRANT_STATE`, `META_GRANT_*` (`8..=14`), and implicit-ready `OP_DUTCH_BOUNTY` reject execution outside `RunAsGrant` with `GrantRequired` (`6045`).
2. `OP_READ_GRANT_STATE` and `OP_WRITE_GRANT_STATE` bounds-check `offset + width <= grant.state_len <= 128` (`GrantStateOutOfBounds`, `6049`); narrowing writes (`u8`/`u16`/`u32`/`i32`) reject overflow (`ArithmeticOverflow`). Dirty grant state flushes back to `grant_pda` after VM completion and **before** Lighthouse post-conditions.
3. `OP_EMIT` logs 2 slices `[origin, payload]`: `origin` is `template` (`32 B`) for `Stored`, `b"INLINE"` (`6 B`) for `Inline`, and `template || grant_pda` (`64 B`) for `Grant`.
- **Enforcement**: `processor/execute.rs` (`exec_phase2`, `exec_read_grant_state`, `exec_write_grant_state`, `flush_grant_state_if_dirty`, `exec_output`), `lib.rs` (`GRANT_ONLY_CAPS`).

#### `INV-VM-07` — Introspection, Return-Data Provenance & PDA Equivalence
1. `OP_IX_META` and `OP_IX_READ` verify `sysvar.address() == &INSTRUCTIONS_ID` and bounds-check instruction index, account position, offset, and dynamic length (`<= 1_024`).
2. `OP_CAPTURE_RETURN_DATA` rejects zero-length return data (`MissingReturnData`, `6021`) and rejects any return-data `program_id != expected_program` (`ReturnDataMismatch`, `6022`).
3. `utils/pda.rs` (`try_find_program_address`, `create_program_address`, and all typed PDA helpers) produces byte-for-byte identical outputs to `solana_address::Address::{try_find_program_address, create_program_address}` for all seed counts `0..=16`, seed lengths `0..=32`, and bumps `1..=255`, returning `None` cleanly instead of panicking.
- **Enforcement**: `processor/introspect.rs`, `processor/execute.rs::{exec_capture_return_data, exec_pda}`, `utils/pda.rs`.

---

### 2.5 Lighthouse v2 Post-Condition Trailer (`INV-TRAILER-01..05`)

#### `INV-TRAILER-01` — Exact Trailer Framing & Account Bounds
`PostConditionTrailer::parse_for_accounts(bytes, runtime_accounts.len())`:
1. Rejects empty slices, lengths `> MAX_TRAILER_BYTES (512)`, and counts outside `1..=MAX_POST_CONDITIONS (16)` with framing context `0xFFFF`.
2. Accepts only kinds `1..=7` (`SolMinDelta`, `SolMaxDebit`, `TokenMinDelta`, `TokenMaxDebit`, `TokenAuthorityUnchanged`, `AccountOwnerIs`, `AccountDataEq`).
3. Enforces `1 <= expected.len() <= 64` for `AccountDataEq`, exact EOF (zero trailing bytes), and `account_index < runtime_accounts.len()` for every record, attributing per-record errors to their `0..15` index.
- **Enforcement**: `common/src/template/trailer.rs`.

#### `INV-TRAILER-02` — Overflow-Free SOL & Token Delta / Max-Debit Semantics
1. `SolMinDelta { min_delta: i64 }`: passes iff `(post_lamports as i128) - (pre_lamports as i128) >= (min_delta as i128)` (zero overflow across full `u64` / `i64` ranges).
2. `SolMaxDebit { max_debit: u64 }`: passes iff `pre_lamports.saturating_sub(post_lamports) <= max_debit`.
3. `TokenMinDelta { min_delta: i64 }`: captures `pre = 0` when pre-account is empty and owned by `SYSTEM_PROGRAM_ADDRESS` (supporting newly created ATAs), otherwise requires a valid SPL Token or Token-2022 account (`len >= 165`, amount at `64..72`); post-account must be a valid SPL Token / Token-2022 account (`len >= 165`) satisfying `(post as i128) - (pre as i128) >= (min_delta as i128)`.
4. `TokenMaxDebit { max_debit: u64 }`: requires BOTH pre-account and post-account to be valid SPL Token / Token-2022 accounts (`len >= 165`), passing iff `pre.saturating_sub(post) <= max_debit`.
- **Enforcement**: `common/src/template/trailer.rs` (`#![forbid(unsafe_code)]`), `programs/ballista/src/processor/trailer.rs` (`#[forbid(unsafe_code)]`).

#### `INV-TRAILER-03` — Token Authority Immutability
`TokenAuthorityUnchanged` requires a valid SPL Token / Token-2022 account (`len >= 165`) before and after execution and compares `SHA-256(data[32..64] || data[72..109] || data[121..165])` (`owner`, `delegate + state`, `delegated_amount + close_authority`).
- Any change to `owner`, `delegate`, `state`, `delegated_amount`, or `close_authority` fails with `PostConditionFailed(idx)`.
- Changes to `amount` (`64..72`) alone pass.
- **Enforcement**: `common/src/template/trailer.rs` (`#![forbid(unsafe_code)]`), `programs/ballista/src/processor/trailer.rs` (`#[forbid(unsafe_code)]`).

#### `INV-TRAILER-04` — Owner & Data Equality Post-Conditions
1. `AccountOwnerIs { expected_owner }`: passes iff `post_acct.owner() == expected_owner`.
2. `AccountDataEq { offset, expected }`: passes iff `offset.checked_add(expected.len())` fits within `post_data.len()` and `post_data[offset..end] == expected`.
3. Every post-condition failure returns `BallistaError::PostConditionFailed` (`6032`) with exact high-16-bit context `idx` (`0..15`).
- **Enforcement**: `common/src/template/trailer.rs` (`#![forbid(unsafe_code)]`), `programs/ballista/src/processor/trailer.rs` (`#[forbid(unsafe_code)]`).

#### `INV-TRAILER-05` — Execution Ordering & Duplicate-Account Snapshot Consistency
1. Pre-snapshots execute after runtime account validation and input parsing, strictly **before** VM instruction `0`.
2. Post-verification executes strictly **after** VM execution and `flush_grant_state_if_dirty`, and strictly **before** `AUTO_CLOSE_ON_EXHAUST` close and `BEV2` emission.
3. Because duplicate `AccountView`s in `runtime_accounts` share the same underlying SVM `RuntimeAccount`, pre-snapshots and post-checks observe consistent committed state with zero dangling borrows (all pre-snapshot borrows drop immediately per condition).
- **Enforcement**: `programs/ballista/src/processor/execute.rs` (`run_with_trailer`, `run_grant_with_trailer`), `processor/trailer.rs`.

---

### 2.6 `unsafe` Soundness & UB Freedom (`INV-UNSAFE-01..04`)

All code in `common/` (`ballista-common`) contains **zero** `unsafe` blocks (`common/src/{kernel,math,guard,template/trailer}.rs` enforce `#![forbid(unsafe_code)]`), and `programs/ballista/src/processor/{fee,grant,guard,math,trailer}.rs` enforce `#[forbid(unsafe_code)]`. Every release-build `unsafe` site in `programs/ballista/src/` (**15 sites total**, down from 20; excluding `#[cfg(feature = "cu-profile")]` in `profile.rs` and `#[cfg(test)]` in `execute.rs::tests_support`) falls into one of four classes:

#### `INV-UNSAFE-01` — SBF Syscall FFI Wrappers (9 Release Sites)
- **Sites**:
  - `utils/hash.rs:38, 61, 84, 112` (`sol_sha256` on 1, 2, 3, and `<= 65` slices).
  - `utils/pda.rs:208` (`sol_sha256` + `sol_curve_validate_point` on SBF only; host uses safe `solana_sha256_hasher` with 0 `unsafe`).
  - `processor/execute.rs:252` (`sol_log_64_`, scalar arguments only), `1434, 1450` (`sol_log_data` on 1 and 2 slices), `3214` (`sol_get_return_data` into `[u8; 1024]` + `[u8; 32]`).
- **Safety obligations**: Every `#[repr(C)]` `(ptr, len)` descriptor derives from a live initialized Rust slice; output buffers are valid writable arrays of exact expected size (`32 B` or `1024 B`); `sol_sha256` / `sol_log_data` slice counts match initialized array prefixes.

#### `INV-UNSAFE-02` — `utils/pda.rs` `Preimage<N>` Buffer Bounds (0 `unsafe` Buffer Sites — Eliminated)
- **Status**: All 4 historical `MaybeUninit<[u8; N]>` pointer writes in `utils/pda.rs` were replaced with safe initialized `[u8; N]` slices (`Preimage<N>`), leaving only the single SBF-only syscall wrapper (`utils/pda.rs:208`, covered by `INV-UNSAFE-01`) and 0 `unsafe` on host.
- **Bounds invariants (proved in `unsafe_contracts::proof_pda_preimage_bounds_and_layout`)**: `N >= PREIMAGE_SUFFIX_LEN (54)` (compile-time assert), `seeds_len + len <= N - PREIMAGE_SUFFIX_LEN`, `seed_count < MAX_SEEDS (16)`, and exact slice layout for `seal`/`create`/`find`.

#### `INV-UNSAFE-03` — Unchecked Read-Only Account Borrows (4 Release Sites)
- **Sites**:
  - `processor/introspect.rs:26, 91` (`Instructions::new_unchecked`) and `:136` (`account.borrow_unchecked()`).
  - `processor/execute.rs:3044` (`account.borrow_unchecked()` in `OP_READ_ACCOUNT(READ_BYTES)`).
- **Safety obligations**:
  - `introspect.rs`: `account.address() == &INSTRUCTIONS_ID` is verified before borrowing; the SVM guarantees the Instructions sysvar is read-only across the transaction, 8-byte aligned, and contains valid internal offsets.
  - `execute.rs:3044`: `safe_borrow` holds — either `program.cpis.is_empty()` (no CPI can mutate or resize any account during the run) or `(constraint.flags & ACCOUNT_STRICT_READONLY) != 0` (so `validate_runtime_accounts` sets `strict_ro_mask` when `account.is_writable()`, and `invoke_cpi_build`/`rebind_row_accounts` reject every writable CPI meta aliasing `account.address()`). Thus no mutable reference or runtime resize can alias the borrowed slice for `'data`.

#### `INV-UNSAFE-04` — CPI Staging & `invoke_signed_unchecked` (2 Release Sites — `Vec::set_len` Eliminated)
- **Sites**:
  - `processor/execute.rs:3985` (`invoke_bounded<N>`) and `:4017` (`invoke_bounded_signed<N>`): `invoke_signed_unchecked` with `core::slice::from_raw_parts(infos.as_ptr().cast::<CpiAccount>(), count)`.
  - Historical `Vec::set_len` in `invoke_cpi_build` was replaced with safe `Vec::push` (CU improvement across ceilings).
- **Safety obligations**:
  - `invoke_bounded` / `invoke_bounded_signed`: `count == instruction.accounts.len() <= N`, `views.len() >= count`, every `0..count` slot of `infos` is initialized via `CpiAccount::init_from_account_view`, and `view.check_borrow_mut()?` succeeds on every `meta.is_writable` account before invoking the syscall.
  - Non-release isolation: `profile.rs` (`11` `unsafe` sites) is gated behind `#[cfg(feature = "cu-profile")]` (never enabled in release binaries); `execute.rs:4467, 4480` are gated behind `#[cfg(test)]`.

---

## 3. Trusted Assumption Inventory

### 3.1 Solana / SVM Runtime Assumptions

| ID | Runtime Property Trusted | Consumed By | Failure Consequence If Violated |
|---|---|---|---|
| `TA-SVM-01` | **Tx-wide writability union**: All `AccountView`s with equal pubkeys in one instruction share the same `is_writable()` bit. | `RunOrigin::Stored { writable }` (`execute.rs`), `strict_ro_mask` (`execute.rs`) | Writable alias to readonly-marked `template` or `STRICT_READONLY` slot would skip alias loop. (Mitigated for `template` / `grant_pda` by live `try_borrow()`.) |
| `TA-SVM-02` | **Duplicate-account shared `RuntimeAccount`**: Duplicate accounts in `accounts: &mut [AccountView]` point to the same underlying `RuntimeAccount` header (`borrow_state`, `lamports`, `owner`, `data`, `data_len`). | `template.try_borrow()`, `grant_pda.try_borrow()`, `view.check_borrow_mut()`, Lighthouse snapshots | Shared borrow would not block mutable borrow on a duplicate `AccountView` if headers were copied. |
| `TA-SVM-03` | **Cryptographic PDA & signer enforcement**: External programs cannot sign for a Ballista PDA; `invoke_signed` grants signer status only for valid off-curve `[seeds, crate::ID]`; `is_signer()` reflects valid Ed25519 or outer PDA signature. | All signer checks, `INV-CUSTODY-01..07`, `INV-FEE-04..05` | Forged owner/creator/authority/vault signatures. |
| `TA-SVM-04` | **Account-owner write exclusivity & System/BPF Loader semantics**: Only an account's `owner` may mutate its data or debit its lamports; `BPFLoaderUpgradeab1e...` exclusively maintains the 45-byte `ProgramData` header; `SystemProgram::Transfer` conserves lamports atomically. | `TemplateAccount`, `GrantAccount`, `FeeConfig`, `InitFeeConfig`, `collect_creation_fee` | Forged Ballista accounts or spoofed upgrade authority. |
| `TA-SVM-05` | **Instructions sysvar immutability & layout**: The account at `Sysvar1nstructions1111111111111111111111111` is runtime-populated, read-only, 8-byte aligned, and internally offset-valid. | `processor/introspect.rs` (`borrow_unchecked`, `Instructions::new_unchecked`) | UB on unaligned or corrupt sysvar bytes. |
| `TA-SVM-06` | **Syscall correctness & Pinocchio ABI**: `sol_sha256`, `sol_curve_validate_point`, `sol_get_return_data`, `sol_log_data`, `sol_log_64_`, `Clock::get`, `Rent::get`, and `RuntimeAccount` C layout match Pinocchio `0.11.2`. | `utils/{hash,pda}.rs`, `processor/{execute,fee,grant,trailer}.rs` | Wrong hashes/PDAs or memory corruption at syscall boundary. |

### 3.2 Complete `kani::assume!` / `kani::any_where!` Inventory

| Location | Statement | Purpose & Scope |
|---|---|---|
| `kani/proofs/src/sym.rs:219` | `kani::any_where(\|v: &usize\| *v >= lo && *v <= hi)` | Bounded length/index generator (`any_range`) for finite slices (`FAST_PARSE_BOUND = 128`, `INSTRUCTION_BOUND = 112`, `TEMPLATE_ACCT_BOUND = 192`, `GRANT_ACCT_BOUND = 336`, `FEE_CONFIG_ACCT_BOUND = 96`, `TRAILER_BOUND = 80`, `pc <= MAX_CODE_WORDS`, `extra_len <= MAX_CPI_DATA_LEN`, `runtime_accounts <= 64`). |
| `kani/proofs/src/sym.rs:234` | `kani::any_where(\|v: &u64\| *v >= lo && *v <= hi)` | Bounded `u64` range helper (`any_u64_range`). |

*Note*: All 52 Kani harnesses contain **zero** direct `kani::assume!` calls and **zero** distinctness assumptions on addresses (`sym::any_address()` is unconstrained `kani::any::<[u8; 32]>()`). Bounded CBMC parameters (`unwind(6..113)`, concrete-divisor/constant-opcode case splits, and finite slice caps) are proof-tractability bounds; unbounded generalizations are listed in Section 4.

### 3.3 Complete `cvlr_assume!` Inventory

#### Adapter Bounds (`certora/cvlr-pinocchio/src/lib.rs`)
| Location | Statement | Purpose |
|---|---|---|
| `cvlr-pinocchio/src/lib.rs:61` | `cvlr_assume!(len <= N)` | Bounds `nondet_slice::<N>()` length to backing heap array `N`. |
| `cvlr-pinocchio/src/lib.rs:106` | `cvlr_assume!(data_len <= DATA as u64)` | Bounds `AccountSlot::<DATA>` live data length to backing buffer `DATA`. |

#### Soundness-Rule Domain / Precondition Assumptions (`run.conf`, `run-candidates.conf`, `run-blocked.conf`)
| Location | Rule | Statement | Justification |
|---|---|---|---|
| `rules/account_constraint.rs:20` | `rule_account_constraint_enforces_flags_vault_owners_and_disc` | `cvlr_assume!((flags & !ACCOUNT_FLAGS_MASK) == 0)` | Restricts to verified canonical flags (verified separately by `check_account_constraint_flags`). |
| `rules/account_constraint.rs:25` | `rule_account_constraint_enforces_flags_vault_owners_and_disc` | `cvlr_assume!(min_len <= 16)` | Keeps symbolic `min_len` comparable to 8-byte symbolic data window (`0..=8`). |
| `rules/account_constraint.rs:56` | `rule_account_constraint_enforces_flags_vault_owners_and_disc` | `cvlr_assume!(data_len <= 8)` | Bounds slice length to 8-byte `data_buf`. |
| `rules/kernel.rs:224` | `rule_kernel_strict_ro_and_template_block_aliased_writable_cpi` | `cvlr_assume!(mask_low < 8)` | Restricts 3-slot bitmask to `0..=7`. |
| `rules/kernel.rs:771, 776` | `rule_kernel_dutch_bounty_ramp_bounds_and_monotonicity` | `cvlr_assume!(min_b <= max_b); cvlr_assume!(slot1 <= slot2)` | Preconditions of the monotonicity theorem (inverted `min > max` proved in `rule_kernel_dutch_bounty_edge_cases_and_bounds`). |
| `rules/kernel.rs:805, 808` | `rule_kernel_dutch_bounty_divlu_normalized_divisor` | `cvlr_assume!(min_b <= max_b); cvlr_assume!(dur >= (1u64 << 63))` | Normalized-divisor partition (`dur.leading_zeros() == 0`). |
| `rules/kernel.rs:825` | `rule_kernel_dutch_bounty_full_symbolic_divisor_divlu` | `cvlr_assume!(min_b <= max_b)` | Precondition for non-`None` bounty probe (`run-blocked.conf`). |
| `rules/kernel.rs:849` | `rule_kernel_canonical_decode_matches_word_len` | `cvlr_assume!(pc < MAX_CODE_WORDS)` | Valid bytecode PC range (`0..1024`). |
| `rules/errors.rs:10` | `rule_error_codes_round_trip` | `cvlr_assume!(kind <= 0xffff)` | 16-bit error-kind encoding precondition. |
| `rules/errors.rs:20` | `rule_runtime_error_codes_stay_in_range` | `cvlr_assume!((index as usize) < RUNTIME_ERROR_NAMES.len())` | Quantifies over all 58 runtime error variants (`0..58`). |
| `rules/errors.rs:37` | `rule_verifier_error_codes_are_distinct_and_in_range` | `cvlr_assume!(index < VERIFIER_ERROR_NAMES.len())` | Quantifies over all 39 verifier error variants (`0..39`). |
| `rules/parser.rs:26` | `rule_parse_checks_magic_then_version_first` | `cvlr_assume!(bytes.len() >= PROGRAM_HEADER_LEN)` | Non-truncated partition (complement covered by `rule_short_payloads_are_truncated_not_misparsed`). |
| `rules/parser.rs:50` | `rule_short_payloads_are_truncated_not_misparsed` | `cvlr_assume!(bytes.len() < PROGRAM_HEADER_LEN)` | Truncated partition (`0..48 B`). |
| `rules/parser.rs:148` | `rule_trailer_parse_respects_count_and_account_bounds` | `cvlr_assume!(runtime_accounts <= MAX_RUNTIME_ACCOUNTS)` | SVM runtime account cap (`<= 64`). |
| `rules/grant_handlers.rs:140, 206` | `rule_pinocchio_close_grant_no_rent_theft_and_lamport_conservation`, `rule_pinocchio_close_grant_reaches_expired_sweep` | `cvlr_assume!(pre_rr_lamports.checked_add(pre_grant_lamports).is_some())` | Total lamports in SVM cannot overflow `u64` (`checked_add` overflow rejection tested separately). |
| `rules/guard_trailer_math.rs:675, 704` | `rule_pinocchio_trailer_sol_max_debit`, `rule_pinocchio_trailer_token_authority_and_owner_data` | `cvlr_assume!(snap_ok)` | Restricts post-condition check to valid pre-snapshots (invalid snapshot framing covered by parser rules). |

#### Violating-Twin Setup Assumptions (`run-twins.conf` — MUST FAIL with `(sat)` counterexample)
| Location | Twin Rule | Statement |
|---|---|---|
| `rules/account_constraint.rs:193` | `rule_account_constraint_twin_accepts_wrong_vault` | `cvlr_assume!(!pubkey_eq(&address, &vault))` |
| `rules/kernel.rs:127` | `rule_kernel_run_checked_twin_ignores_missing_cap` | `cvlr_assume!((actual_caps & CAP_IMMUTABLE) == 0)` |
| `rules/kernel.rs:202` | `rule_kernel_cpi_vault_signer_twin_allows_wrong_vault` | `cvlr_assume!(!pubkey_eq(&meta_addr, &active_vault))` |
| `rules/kernel.rs:300` | `rule_kernel_vault_cpi_twin_allows_writable_grant_alias` | `cvlr_assume!(pubkey_eq(&m, &grant))` |
| `rules/kernel.rs:352, 353` | `rule_kernel_strict_vault_gate_twin_allows_mutable_vault_policy` | `cvlr_assume!((cap_flags & CAP_USES_VAULT_SIGNING) != 0); cvlr_assume!((cap_flags & CAP_IMMUTABLE) == 0)` |
| `rules/kernel.rs:635, 636` | `rule_kernel_grant_close_twin_allows_non_owner_rent_theft` | `cvlr_assume!(!pubkey_eq(&attacker, &owner)); cvlr_assume!(!pubkey_eq(&attacker, &grant_pda))` |
| `rules/kernel.rs:739` | `rule_kernel_dutch_bounty_twin_allows_inverted_bounds` | `cvlr_assume!(min_b > max_b)` |
| `rules/kernel.rs:877` | `rule_kernel_canonical_decode_twin_accepts_unknown_opcode` | `cvlr_assume!(op > OP_DUTCH_BOUNTY)` |
| `rules/kernel.rs:1051` | `rule_kernel_fee_config_init_twin_allows_wrong_upgrade_authority` | `cvlr_assume!(!pubkey_eq(&caller_authority, &recorded_authority))` |
| `rules/kernel.rs:1215` | `rule_kernel_fee_config_update_twin_allows_exceeding_cap` | `cvlr_assume!(tpl_fee > MAX_TEMPLATE_FEE_LAMPORTS)` |
| `rules/parser.rs:192, 196` | `rule_fee_config_account_parse_twin_accepts_over_cap_fee` | `cvlr_assume!(bytes.len() == FEE_CONFIG_ACCOUNT_LEN); cvlr_assume!(tpl_fee > MAX_TEMPLATE_FEE_LAMPORTS)` |
| `rules/fee_handlers.rs:483` | `rule_pinocchio_init_fee_config_twin_accepts_non_exec_system_program` | `cvlr_assume!(!pubkey_eq(...))` |
| `rules/fee_handlers.rs:559` | `rule_pinocchio_update_fee_config_twin_mutates_frozen_account` | `cvlr_assume!(step1.is_ok())` |
| `rules/grant_handlers.rs:352` | `rule_pinocchio_revoke_grant_twin_allows_non_owner` | `cvlr_assume!(!pubkey_eq(stranger_slot.header.address.as_array(), &real_owner))` |
| `rules/guard_trailer_math.rs:661, 662` | `rule_pinocchio_trailer_twin_ignores_sol_max_debit` | `cvlr_assume!(max_debit < u64::MAX); cvlr_assume!(pre >= max_debit + 1)` |

---

## 4. Verification Traceability Matrix

Status legend:
- **KANI CBMC PROVED**: Host Kani `0.68.0` / CBMC `6.11.0` `VERIFICATION:- SUCCESSFUL` (`52/52` harnesses, `58,039` checks, `0` failures, `9m 11s` at `-j 8`; CI-gated in `.github/workflows/kani.yml`), plus offline SplitMix64 mirrors (`29/29`), `38/38` formal-spec security mutants killed (`scripts/critic/spec_mutants.py`), and Mollusk/LiteSVM SBF suites passing.
- **CERTORA SBF+RT READY (CLOUD PENDING)**: Certora CVLR rule + violating twin compile cleanly under Certora platform-tools `v1.53` (`0` warnings, `0` 4 KiB stack overflows, `0` stack copies, `92/92` symbols) and pass `25/25` `--features rt` host tests; cloud `certoraSolanaProver` proving requires `CERTORAKEY`.
- **UNBOUNDED LEAN TARGET**: Bounded Kani/Certora proofs hold on disk; full unbounded induction or full-width nonlinear division remains scoped for Lean 4 / Aristotle.

| Invariant | Status | Kani CBMC Harness (52/52 Verified) | Certora Rule (92 Rules, Local v1.53+RT) | Violating Twin (`run-twins.conf`) | SBF Test (`tests/ballista`, `tests/protocols`) | Lean 4 / Aristotle Obligation |
|---|---|---|---|---|---|---|
| `INV-CUSTODY-01` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_cpi_signer_only_active_vault`, `proof_vault_owner_invoke_blocks_reentry_and_ballista_vault` | `rule_kernel_cpi_privilege_ceiling_and_vault_signer`, `rule_account_constraint_enforces_flags_vault_owners_and_disc`, `rule_pinocchio_vault_owner_invoke_safety` | `rule_kernel_cpi_vault_signer_twin_allows_wrong_vault`, `rule_account_constraint_twin_accepts_wrong_vault` | `phase2_vaults::adversarial_vault_cpi_aliases_wrong_vault_and_oob_checks` | — |
| `INV-CUSTODY-02` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_cpi_signer_only_active_vault` | `rule_kernel_cpi_privilege_ceiling_and_vault_signer`, `rule_kernel_cpi_vault_signer_reaches_active_vault` | `rule_kernel_cpi_vault_signer_twin_allows_wrong_vault` | `bvm2_sbf::security_p53_template_cpi_never_signs_as_ballista_pda`, `phase2_vaults::adversarial_vault_cpi_aliases_wrong_vault_and_oob_checks` | — |
| `INV-CUSTODY-03` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_owner_invoke_blocks_reentry_and_ballista_vault` | `rule_kernel_vault_owner_invoke_no_self_reentry_and_ceiling`, `rule_pinocchio_vault_owner_invoke_safety` | `rule_kernel_vault_owner_invoke_twin_allows_self_reentry`, `rule_pinocchio_vault_owner_invoke_twin_allows_ballista_reentry` | `phase2_vaults::vault_owner_invoke_escape_hatch_sol_spl_probe_and_security`, `phase2_vault_protocols::vault_owner_invoke_rescues_spl_and_sol_in_passthrough_and_explicit_mask_modes` | — |
| `INV-CUSTODY-04` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_owner_invoke_blocks_reentry_and_ballista_vault` | `rule_pinocchio_vault_owner_invoke_safety` | `rule_pinocchio_vault_owner_invoke_twin_allows_ballista_reentry` | `phase2_vaults::vault_owner_invoke_escape_hatch_sol_spl_probe_and_security`, `phase3_fees::all_eleven_free_instructions_charge_zero_fee_at_max_fees` | — |
| `INV-CUSTODY-05` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_grant_run_authorization`, `proof_grant_account_parse_enforces_all_7_invariants` | `rule_kernel_create_grant_authorization`, `rule_kernel_grant_run_authorization`, `rule_grant_account_parse_enforces_all_invariants` | `rule_kernel_grant_run_twin_allows_revoked_grant`, `rule_grant_account_parse_twin_allows_public_with_nonzero_delegate` | `phase2_vaults::grant_lifecycle_create_revoke_close_and_strict_vault_gate`, `phase2_vaults::ai_agent_payment_vault_daily_cap_window_reset_and_guards_on_sbf`, `phase2_vault_protocols::deferred_squads_swap_monday_to_wednesday_live_mainnet` | — |
| `INV-CUSTODY-06` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_grant_close_never_steals_rent`, `proof_grant_run_authorization` | `rule_kernel_grant_revoke_owner_only`, `rule_kernel_grant_close_no_rent_theft_and_no_self_alias`, `rule_pinocchio_revoke_grant_owner_and_state`, `rule_pinocchio_close_grant_no_rent_theft_and_lamport_conservation` | `rule_kernel_grant_close_twin_allows_non_owner_rent_theft`, `rule_pinocchio_revoke_grant_twin_allows_non_owner`, `rule_pinocchio_close_grant_twin_allows_self_alias_burn` | `phase2_vault_protocols::revoke_grant_blocks_run_as_grant_and_owner_reclaims_rent`, `phase2_vault_protocols::expired_permissionless_close_grant_prevents_rent_theft_and_refunds_owner` | — |
| `INV-CUSTODY-07` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_lifecycle_and_run_checked`, `proof_template_account_parse_and_fast_path` | `rule_kernel_lifecycle_immutability`, `rule_kernel_run_checked_hash_and_caps` | `rule_kernel_lifecycle_twin_allows_closing_immutable`, `rule_kernel_run_checked_twin_ignores_missing_cap` | `bvm2_sbf::full_template_lifecycle_closable_immutable_chunked_cancel_and_writable_checks`, `bvm2_sbf::run_checked_and_run_inline_enforce_hashes_caps_verification_and_origins`, `property_findings::a_finalized_template_refuses_cancel_write_finalize_and_enforces_immutable_close` | — |
| `INV-CUSTODY-08` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_strict_ro_and_template_block_aliased_writable_cpi`, `proof_vault_cpi_blocks_grant_and_template_write_aliasing`, `proof_grant_close_never_steals_rent` | `rule_kernel_strict_ro_and_template_block_aliased_writable_cpi`, `rule_kernel_vault_cpi_blocks_symbolic_aliasing`, Pinocchio pointer-aliasing rules in `fee_handlers`, `grant_handlers` | `rule_kernel_vault_cpi_twin_allows_writable_grant_alias`, `rule_pinocchio_close_grant_twin_allows_self_alias_burn` | `property_findings::strict_readonly_blocks_writable_cpi_through_group_or_alias_slot`, `phase2_vaults::adversarial_vault_cpi_aliases_wrong_vault_and_oob_checks` | Unbounded `N <= 64` aliasing equivalence between bitmask and address set |
| `INV-FEE-01` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_creation_fee_zero_bypass_and_treasury_aliasing` | `rule_kernel_creation_fee_zero_bypass_and_treasury_guards`, `rule_pinocchio_prepare_creation_fee_aliasing` | `rule_kernel_creation_fee_twin_allows_aliased_template_treasury`, `rule_pinocchio_prepare_creation_fee_twin_allows_readonly_payer` | `phase3_fees::live_fee_collection_chunked_anti_bypass_refinement_c_treasury_guards_and_self_pay`, `tests/protocols/tests/phase3_fees::end_to_end_init_fee_config_and_live_creation_fee_collection_in_litesvm` | — |
| `INV-FEE-02` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_resolve_fee_config_state_fail_closed`, `proof_creation_fee_zero_bypass_and_treasury_aliasing`, `proof_fee_config_account_parse_enforces_all_invariants` | `rule_kernel_creation_fee_zero_bypass_and_treasury_guards`, `rule_fee_config_account_parse_enforces_invariants`, `rule_pinocchio_prepare_creation_fee_aliasing` | `rule_fee_config_account_parse_twin_accepts_over_cap_fee` | `phase3_fees::uninitialized_fee_config_allows_zero_fee_and_fails_closed_on_corrupt_or_missing` | — |
| `INV-FEE-03` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_fee_config_init_requires_upgrade_authority_and_enforces_caps`, `proof_fee_config_update_caps_authority_and_freeze_irreversibility`, `proof_fee_config_account_parse_enforces_all_invariants` | `rule_kernel_fee_config_init_requires_program_data_upgrade_authority`, `rule_kernel_fee_config_update_caps_authority_and_freeze`, `rule_fee_config_account_parse_enforces_invariants` | `rule_kernel_fee_config_update_twin_allows_exceeding_cap`, `rule_fee_config_account_parse_twin_accepts_over_cap_fee` | `phase3_fees::init_fee_config_security_prefunding_refinement_b_and_genesis_freeze`, `phase3_fees::update_fee_config_rotation_caps_refinement_b_freeze_and_non_closability` | — |
| `INV-FEE-04` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_fee_config_init_requires_upgrade_authority_and_enforces_caps` | `rule_kernel_fee_config_init_requires_program_data_upgrade_authority`, `rule_pinocchio_init_fee_config_validation` | `rule_kernel_fee_config_init_twin_allows_wrong_upgrade_authority`, `rule_pinocchio_init_fee_config_twin_accepts_non_exec_system_program` | `phase3_fees::init_fee_config_security_prefunding_refinement_b_and_genesis_freeze` | — |
| `INV-FEE-05` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_fee_config_update_caps_authority_and_freeze_irreversibility` | `rule_kernel_fee_config_update_caps_authority_and_freeze`, `rule_pinocchio_update_fee_config_and_freeze` | `rule_kernel_fee_config_update_twin_unfreezes_frozen_config`, `rule_pinocchio_update_fee_config_twin_mutates_frozen_account` | `phase3_fees::update_fee_config_rotation_caps_refinement_b_freeze_and_non_closability` | — |
| `INV-FEE-06` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_creation_fee_zero_bypass_and_treasury_aliasing` | `rule_kernel_creation_fee_zero_bypass_and_treasury_guards`, `rule_pinocchio_prepare_creation_fee_aliasing` | `rule_kernel_creation_fee_twin_allows_aliased_template_treasury`, `rule_pinocchio_prepare_creation_fee_twin_allows_readonly_payer` | `phase3_fees::live_fee_collection_chunked_anti_bypass_refinement_c_treasury_guards_and_self_pay` | — |
| `INV-FEE-07` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_creation_fee_zero_bypass_and_treasury_aliasing` | `rule_kernel_creation_fee_reaches_transfer_and_self_pay` | — | `phase3_fees::all_eleven_free_instructions_charge_zero_fee_at_max_fees`, `tests/protocols/tests/phase3_fees::end_to_end_init_fee_config_and_live_creation_fee_collection_in_litesvm` | — |
| `INV-VERIFY-01` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_program_view_parse_no_panic_and_sections_tile`, `proof_program_view_parse_refuses_over_cap`, `proof_parse_finalized_agrees_with_parse`, `proof_ballista_instruction_parse_exact_layout_variants_0_to_8`, `proof_ballista_instruction_parse_exact_layout_variants_9_to_15`, `proof_word_packers_and_reference_accessors`, `proof_canonical_decode_total_and_no_panic` | `rule_parse_checks_magic_then_version_first`, `rule_short_payloads_are_truncated_not_misparsed`, `rule_parsed_sections_exactly_consume_the_payload`, `rule_kernel_canonical_decode_matches_word_len` | `rule_parsed_sections_twin_counts_only_fixed_inputs`, `rule_kernel_canonical_decode_twin_accepts_unknown_opcode` | `common/tests/no_panic.rs`, `fuzz/targets/parse` | Unbounded payload tiling (`0..=10_240 B`) |
| `INV-VERIFY-02` | KANI CBMC PROVED (bounded) + UNBOUNDED LEAN TARGET | `proof_verify_straight_line_def_init_and_type_safety`, `proof_verify_straight_line_clock_alu128_and_cmp64` | — (bounded in Kani; out-of-line summarized in Certora) | — | `common/tests/generated.rs`, `tests/ballista/src/tests/register_reuse.rs`, `fuzz/targets/structured` | **Primary Lean target**: Unbounded `verify(p) = Ok =>` definite init & 4-bank type safety |
| `INV-VERIFY-03` | KANI CBMC PROVED (bounded) + UNBOUNDED LEAN TARGET | `proof_verify_repeat_carry_and_scratch_isolation` | — | — | `critic_loops::zero_pass_loop_leaves_carried_registers_at_pre_loop_values`, `critic_loops::verifier_enforces_carry_limit_zone_boundaries` | **Primary Lean target**: Unbounded loop carry & scratch isolation induction |
| `INV-VERIFY-04` | KANI CBMC PROVED (bounded) + UNBOUNDED LEAN TARGET | `proof_verify_if_else_merge_and_clock_taint_soundness` | — | — | `bvm2_sbf::if_else_fixture_nested_branches_and_break_if_execute_on_sbf` | **Primary Lean target**: Arbitrary-depth `<= 4` `IF`/`ELSE` lattice-join soundness |
| `INV-VERIFY-05` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_canonical_decode_total_and_no_panic`, `proof_verify_straight_line_def_init_and_type_safety`, `proof_verify_repeat_loop_and_vault_eligible_gate` | `rule_verifier_error_codes_are_distinct_and_in_range` | — | `property_findings::static_worst_case_cu_bomb_is_rejected_by_verifier`, `bvm2_sbf::security_verify_references_rejects_dead_cpi_accounts_and_table_entries`, `fuzz/scripts/mutants.py` | Unbounded `worst_case_vm_cu` upper bound over arbitrary loop/branch trees |
| `INV-VERIFY-06` | KANI CBMC PROVED (bounded) + UNBOUNDED LEAN TARGET | `proof_verify_if_else_merge_and_clock_taint_soundness`, `proof_verify_repeat_loop_and_vault_eligible_gate`, `proof_verify_repeat_vault_guard_group_gate` | — | — | `phase2_vaults::grant_lifecycle_create_revoke_close_and_strict_vault_gate` | **Primary Lean target**: Non-interference (`CAP_NO_CLOCK_BRANCH =>` clock-independent control trace) |
| `INV-VERIFY-07` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_strict_vault_gate_soundness`, `proof_verify_repeat_loop_and_vault_eligible_gate`, `proof_verify_repeat_vault_guard_group_gate` | `rule_kernel_strict_vault_gate_enforces_all_six_caps`, `rule_kernel_strict_vault_gate_reaches_missing_mask` | `rule_kernel_strict_vault_gate_twin_allows_mutable_vault_policy` | `phase2_vaults::grant_lifecycle_create_revoke_close_and_strict_vault_gate`, `phase2_vault_protocols::strict_vault_gate_requires_immutable_upload_and_run_as_grant` | — |
| `INV-VERIFY-08` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_cpi_signer_only_active_vault`, `proof_verify_straight_line_def_init_and_type_safety`, `proof_borrow_unchecked_aliasing_precondition` | `rule_kernel_cpi_privilege_ceiling_and_vault_signer` | `rule_kernel_cpi_vault_signer_twin_allows_wrong_vault` | `property_findings::strict_readonly_blocks_writable_cpi_through_group_or_alias_slot`, `runtime_scenarios::a_return_data_read_before_the_inner_call_is_refused_at_upload` | Unbounded static-to-dynamic verification preservation |
| `INV-VM-01` | KANI CBMC PROVED (14 `ref_interp` harnesses) | `ref_interp.rs` (14 per-opcode equivalence harnesses covering all 42 opcodes) | `rule_error_codes_round_trip`, `rule_runtime_error_codes_stay_in_range` | — | `fuzz/executor::fuzz_executor_differential`, `bvm2_sbf::*`, `tests/protocols/*` | Unbounded multi-step `verify + execute` refinement |
| `INV-VM-02` | KANI CBMC PROVED (bounded) + CERTORA SBF+RT READY + UNBOUNDED LEAN TARGET | `proof_dutch_bounty_bounds_and_monotonicity`, `proof_dutch_bounty_monotonicity`, `proof_mul64_divlu_algebraic`, `proof_alu64_*`, `proof_alu128_*`, `proof_mul_div_u64_exact_cross_multiplication`, `proof_full_product_u128_exact`, `proof_mul_div_u128_exact_wide_arithmetic`, `proof_pow10_and_signed_delta_all_modes` | `rule_kernel_mul64_matches_u128_product`, `rule_kernel_dutch_bounty_edge_cases_and_bounds`, `rule_kernel_dutch_bounty_ramp_bounds_and_monotonicity`, `rule_kernel_dutch_bounty_divlu_normalized_divisor`, `rule_math_mul_div_u64_pow10_signed_delta` | `rule_kernel_dutch_bounty_twin_allows_inverted_bounds`, `rule_kernel_mul64_twin_is_off_by_one`, `rule_math_pow10_twin_allows_exp_20_u64` | `bvm2_sbf::signed_delta_all_four_modes_and_overflow`, `phase2_vaults::pyth_stop_loss_intent_and_dutch_bounty_ramp_on_sbf`, `cases::math_ops` | **Primary Lean target**: Full 64-bit `divlu`, 128-bit Knuth-D `divide_3by2`/`divide_wide`, `mul_div_u64`, `mul_div_u128`, `checked_mul_u128`/`i128` Euclidean theorems |
| `INV-VM-03` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_vault_cpi_signer_only_active_vault`, `proof_word_packers_and_reference_accessors` | `rule_account_constraint_enforces_flags_vault_owners_and_disc`, `rule_account_constraint_strict_ro_allows_tx_writable` | `rule_account_constraint_twin_accepts_wrong_vault` | `bvm2_sbf::revalidate_account_catches_post_cpi_shrink_and_disc_mutation_and_dynamic_writable`, `fuzz/mutation_guards::*` | — |
| `INV-VM-04` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_strict_ro_and_template_block_aliased_writable_cpi`, `proof_vault_cpi_blocks_grant_and_template_write_aliasing`, `proof_borrow_unchecked_aliasing_precondition` | `rule_kernel_strict_ro_and_template_block_aliased_writable_cpi`, `rule_kernel_vault_cpi_blocks_symbolic_aliasing` | `rule_kernel_vault_cpi_twin_allows_writable_grant_alias` | `property_findings::strict_readonly_blocks_writable_cpi_through_group_or_alias_slot`, `phase2_vaults::adversarial_vault_cpi_aliases_wrong_vault_and_oob_checks` | Loop-cache `data_invariant` soundness |
| `INV-VM-05` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_guard_signer_group_all_account_types_and_sorted_unique` | `rule_pinocchio_guard_signer_group_sol_token_mint_sorted` | `rule_pinocchio_guard_signer_group_twin_allows_token_owner_drain` | `account_groups::guard_signer_group_fixture_enforces_anti_drain_and_sorted_unique`, `account_groups::guard_signer_group_checks_mint_authorities_and_allow_signer_writable_flag` | — |
| `INV-VM-06` | KANI CBMC PROVED | `proof_grant_state_bound_param_and_dutch_ops` | — | — | `phase2_vaults::ai_agent_payment_vault_daily_cap_window_reset_and_guards_on_sbf`, `phase2_vaults::deferred_squads_escrow_auto_close_lighthouse_trailer_and_emit_origin`, `bvm2_sbf::security_p93_mainnet_10kib_log_cap_preserves_2slice_template_attribution` | — |
| `INV-VM-07` | KANI CBMC PROVED + SBF VERIFIED | `proof_pda_preimage_bounds_and_layout` | — | — | `pda_equivalence::*` (6 tests), `cases::introspection`, `bvm2_sbf::capture_return_data_read_bytes_and_slice_bytes_multi_field_and_errors`, `runtime_scenarios::a_nested_run_cannot_pass_off_another_programs_return_data` | — |
| `INV-TRAILER-01` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_post_condition_trailer_parse_no_panic_and_exact_round_trip`, `proof_post_condition_trailer_max_count_16_boundary` | `rule_trailer_parse_respects_count_and_account_bounds`, `rule_trailer_parse_reaches_valid_trailer` | — | `bvm2_sbf::lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed` | Unbounded `0..=512 B` trailer parse round-trip |
| `INV-TRAILER-02` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_lighthouse_v2_all_7_post_conditions` | `rule_pinocchio_trailer_sol_max_debit`, `rule_pinocchio_trailer_token_authority_and_owner_data` | `rule_pinocchio_trailer_twin_ignores_sol_max_debit` | `bvm2_sbf::lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed` | — |
| `INV-TRAILER-03` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_lighthouse_v2_all_7_post_conditions` | `rule_pinocchio_trailer_token_authority_and_owner_data` | `rule_pinocchio_trailer_twin_ignores_sol_max_debit` | `bvm2_sbf::lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed` | — |
| `INV-TRAILER-04` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_lighthouse_v2_all_7_post_conditions` | `rule_pinocchio_trailer_token_authority_and_owner_data` | — | `bvm2_sbf::lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed` | — |
| `INV-TRAILER-05` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_lighthouse_v2_all_7_post_conditions` | `rule_pinocchio_trailer_sol_max_debit`, `rule_pinocchio_trailer_token_authority_and_owner_data` | — | `phase2_vaults::deferred_squads_escrow_auto_close_lighthouse_trailer_and_emit_origin`, `bvm2_sbf::lighthouse_v2_all_seven_post_conditions_approve_set_authority_and_malformed` | — |
| `INV-UNSAFE-01` | AUDITED + SBF VERIFIED | — (syscall FFI boundary) | — | — | `pda_equivalence::*`, `bvm2_sbf::sha256_and_verify_merkle_sorted_and_positional_modes`, `bvm2_sbf::capture_return_data_*` | — |
| `INV-UNSAFE-02` | ELIMINATED (0 buffer `unsafe`) + KANI CBMC PROVED | `proof_pda_preimage_bounds_and_layout` | — | — | `pda_equivalence::*` (6 tests), `utils/pda.rs` unit tests | — |
| `INV-UNSAFE-03` | KANI CBMC PROVED + CERTORA SBF+RT READY | `proof_borrow_unchecked_aliasing_precondition` | `rule_kernel_strict_ro_and_template_block_aliased_writable_cpi` | `rule_kernel_vault_cpi_twin_allows_writable_grant_alias` | `property_findings::strict_readonly_blocks_writable_cpi_through_group_or_alias_slot`, `cases::introspection` | — |
| `INV-UNSAFE-04` | `set_len` ELIMINATED + KANI CBMC PROVED | `proof_cpi_staging_init_contract` | — | — | `cases::one_transfer`, `cases::payroll`, `phase2_vaults::*`, `ceilings::compute_units_stay_under_their_ceiling` | — |
