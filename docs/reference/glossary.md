# Glossary

Short definitions of Solana and Ballista terms used throughout these docs.

## Solana terms

### CPI

Cross-program invocation: one program calling another inside the same transaction. Plain `OP_INVOKE` calls run with zero PDA signer seeds (`invoke_bounded(..., &[])`). Inside `RunAsGrant`, `OP_INVOKE_VAULT_SIGNED` signs strictly with the active `PolicyVault` PDA's seeds.

### PDA

Program-derived address: an off-curve address derived from a program ID, seeds, and a bump (`255..=1`). Ballista derives PDAs via `sol_sha256` + `sol_curve_validate_point` (~300 CU per bump attempt). `assertPda` only compares addresses; PDA signing occurs strictly in the four categories listed under [Signing](/guide/trust-model#signing).

### ATA

Associated token account: the canonical token account PDA for `(owner, tokenProgram, mint)`. `assertAta` verifies it on chain. `PolicyVault` PDAs own ATAs natively with `allowOwnerOffCurve = true`.

### Lamports

The smallest unit of SOL (`1 SOL = 1,000,000,000 lamports`).

### Rent

The rent-exempt minimum lamports an on-chain account must hold for its byte size. Closable templates (`immutable: false`), unfinished uploads (`CancelTemplate`), and all `GrantAccount`s (`CloseGrant` / `AUTO_CLOSE_ON_EXHAUST`) return 100% of rent; `IMMUTABLE` templates and `FeeConfig` keep rent locked permanently; `RunInline` and `PolicyVault` PDAs require **0 rent**. Account rent is separate from protocol creation fees, which go to `FeeConfig.treasury` and are non-refundable.

### Compute units

Solana's execution budget unit (CU). Every `BVM2` template has a statically verified worst-case VM compute bound (`worst_case_vm_cu <= 400,000 CU`). See [Compute](/reference/limits#compute).

### Discriminator

Leading bytes that identify an instruction or account type. Anchor uses 8 bytes (`sha256("global:<handler>")` for instructions, `sha256("account:<Name>")` for accounts). `AccountConstraint` v2 pins 1–8 byte account discriminators natively.

### Instructions sysvar

Read-only account `Sysvar1nstructions1111111111111111111111111` listing all instructions in the transaction; see [Introspection](/reference/language#introspection).

## Ballista terms

### Template

A reusable rulebook compiled into verified `BVM2` bytecode declaring accounts, inputs, optional batch rows or account groups, and steps. You can store a template on chain once (`CreateTemplate` or chunked upload), attach an immutable one to a `PolicyVault`, or run small bytecode ephemerally with `RunInline`.

### PolicyVault

An isolated pocket of funds tied to one owner (an EOA, hardware wallet, or Squads v4 Vault PDA) and one immutable rulebook (`policy_template`). You fund it with only that policy's budget, and the owner can always withdraw assets directly via `VaultOwnerInvoke`.

On chain, a `PolicyVault` is a System-owned, 0-byte, zero-rent PDA at `["vault", owner, policy_template, salt_le]` that holds native SOL, ATAs, Kamino obligations, and Orca positions directly. See [Policy vaults & grants](/guide/policy-vaults).

### GrantAccount

A revocable, closable permission slip an owner issues on a `PolicyVault`. A grant specifies who can act (a named delegate or any public solver), when it starts and expires, how many times it can run, and what limits apply (`bound_params`), plus up to 128 bytes of scratch state (`grant.state`) for counters like daily spend.

On chain, a `GrantAccount` is a Ballista-owned PDA at `["grant", vault_pda, grant_id_le]` with a 200-byte header (`disc = 2, ver = 1`) plus `0..=128` bytes of inline state.

### `FeeConfig`

The singleton on-chain account controlling Ballista's optional flat SOL creation fees for `CreateTemplate`, `FinalizeTemplate`, and `CreateGrant`. Execution instructions never touch `FeeConfig` and are permanently free.

On chain, `FeeConfig` is a non-closable, 88-byte PDA at `["fee_config"]` (`disc = 3, ver = 1`), initialized strictly by the program's BPF Loader v3 `ProgramData` upgrade authority, read-only during creations, hard-capped (`<= 0.1 SOL` template, `<= 0.02 SOL` grant), and permanently freezeable. See [Protocol creation fees](/guide/template-lifecycle#protocol-creation-fees).

### `RunAsGrant`

Instruction `12`: authorizes a `GrantAccount`, verifies `SHA-256(bound_params)`, runs the `CAP_VAULT_ELIGIBLE` template with `PolicyVault` signing and inline `grant.state`, checks any Lighthouse post-condition trailer, optionally auto-closes on exhaust (`AUTO_CLOSE_ON_EXHAUST`), and emits `BEV2` (`origin = 2`) and 64-byte `OP_EMIT` origin slices. Permanently 0 protocol fee.

### `VaultOwnerInvoke`

Instruction `13`: mandatory unconditional escape hatch allowing a `PolicyVault`'s `owner` to invoke any non-Ballista program (`SelfReentryForbidden`, `6047`) signed by `vault_pda` to rescue native SOL, tokens, Kamino obligations, or Orca positions regardless of template or grant state. Permanently 0 protocol fee.

### Strict Vault Gate (`CAP_VAULT_ELIGIBLE`)

Verifier check (`kernel::check_strict_vault_gate`) rejecting any template using vault signing, grant state, or `OP_DUTCH_BOUNTY` unless all six requirements hold (`CAP_IMMUTABLE | CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS`), else failing with `VaultPolicyNotEligible` (`6138`).

### Bound parameters (`bound_params`)

Up to `1,024` bytes of little-endian policy parameters committed by `SHA-256` in `grant.bound_params_hash` at `CreateGrant`, supplied on `RunAsGrant`, authenticated before step 0 (`BoundParamsHashMismatch`, `6043`), and read by templates via `OP_READ_BOUND_PARAM`.

### Dutch bounty (`OP_DUTCH_BOUNTY`)

Opcode `42`: deterministic linear solver bounty ramping from `min_bounty` at `ready_slot` (defaulting to `grant.ready_slot`) to `max_bounty` over `duration_slots`, implemented with overflow-free 64-bit `mul64` + `divlu` arithmetic and marked `clock_tainted`.

### CapabilityManifest

A 48-byte deterministic summary computed by the on-chain verifier and stamped into bytes `80..128` of every finalized `TemplateAccountHeader`: `cap_flags`, `worst_case_vm_cu`, `max_expanded_cpis`, `max_cpi_accounts`, `max_signer_slots`, `max_writable_slots`, `pinned_callee_count`, `max_cpi_data_len`, and `callee_set_hash`. See [Trust & capabilities](/guide/trust-model#capability-manifest).

### `RunChecked`

Instruction `7`: runs a stored template only if its stored `payload_hash` matches `expected_payload_hash` and its `CapabilityManifest.cap_flags` includes every bit in `required_cap_flags`.

### `RunInline`

Instruction `8`: verifies and executes ephemeral `BVM2` bytecode carried directly in instruction data (`<= 4,096 B`) with no template PDA, zero rent, and zero protocol fee.

### Post-condition trailer

A compact caller-attached binary block (`1..=16` assertions, `<= 512 B`) appended after `run_inputs` when `RUN_FLAG_HAS_TRAILER` is set on `Run`, `RunChecked`, `RunInline`, or `RunAsGrant`. Ballista snapshots pre-state before instruction 0 and checks post-state after execution in Frame 1. See [Lighthouse post-condition trailers](/guide/template-lifecycle#post-condition-trailers).

### Merkle allowlist

A zero-rent, stateless membership and per-caller parameter check built from `OP_SHA256` and `OP_VERIFY_MERKLE` against a pinned 32-byte Merkle root (`merkleAllowlist`). See [Stateless Merkle allowlists](/guide/guardrails#merkle-allowlists).

### TemplateModule

A reusable compile-time template fragment (`defineModule` / `TemplateModule`) spliced into a host template via `step.inline` / `inlineModule` with zero extra SVM CPI frames.

### Step

One item in a template's step list: `let`/`snapshot`, `assign`, `require`, `if`/`else`, `forEach`, `repeat`, `breakIf`, `revalidateAccount`, `captureReturnData`, `guardSignerGroup`, `invoke`, `invokeVaultSigned`, `writeGrantState`, `emit`, `setReturnData`, or compile-time `inline`.

### Run input

A typed value passed with each run (`bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, or `bytes`). **Row inputs** repeat once per batch row.

### Batch & row

A repeated row of 1–16 accounts (and up to 8 row inputs) processed by `step.forEach`.

### Account group

A caller-sized list of remaining accounts (up to 8 groups per template) forwarded to a CPI. Protect signer- or vault-signer-delegating group CPIs with `step.guardSignerGroup`.

### Runtime accounts

Accounts passed to a run excluding prefix accounts (`template` on `Run`/`RunChecked`, none on `RunInline`, or 4/5 grant prefix accounts on `RunAsGrant`): fixed accounts, batch rows, then account-group members.

### Register bank

One of four untagged typed register banks (`w64` <= 64, `w128` <= 32, `pk` <= 32, `bytes` <= 32), partitioned at `carry_limit_*` into root/carried registers and loop-local scratch. Registers never outlive a transaction.

### Verifier

The linear-time static checker (`ProgramView::verify` + `common/src/kernel.rs`) that validates `BVM2` payloads before `CreateTemplate`, `FinalizeTemplate`, or `RunInline`, enforces the Strict Vault Gate, and computes `CapabilityManifest`.

### Finalize

The verification step that stamps `CapabilityManifest` and locks a stored template's bytecode against edits. Closable templates (`immutable: false`) can later be closed with `CloseTemplate` to reclaim rent; `IMMUTABLE` templates (`immutable: true`) stay permanent and are required for `PolicyVault`s.
