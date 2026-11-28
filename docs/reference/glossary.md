# Glossary

Short definitions of Solana and Ballista `BVM2` terms used throughout these docs.

## Solana terms

### CPI

Cross-program invocation: one program calling another inside the same transaction. Every call a template makes is a CPI from Ballista (`invoke_signed_unchecked(..., &[])`).

### PDA

Program-derived address: an off-curve address derived from a program ID, seeds, and a bump (`255..=1`). Ballista derives PDAs via `sol_sha256` + `sol_curve_validate_point` (~300 CU per bump attempt) solely to compare addresses (`assertPda`), never to sign template CPIs; see [Signing](/guide/trust-model#signing).

### ATA

Associated token account: the canonical token account PDA for `(owner, tokenProgram, mint)`. `assertAta` verifies it on chain.

### Lamports

The smallest unit of SOL (`1 SOL = 1,000,000,000 lamports`).

### Rent

The rent-exempt minimum lamports an on-chain account must hold for its byte size. Closable templates (`immutable: false`, default) and unfinished uploads (`CancelTemplate`) return 100% of rent to the creator; `IMMUTABLE` templates keep their rent locked permanently; `RunInline` requires zero rent.

### Compute units

Solana's execution budget unit (CU). Every `BVM2` template has a statically verified worst-case VM compute bound (`worst_case_vm_cu <= 400,000 CU`). See [Compute](/reference/limits#compute).

### Discriminator

Leading bytes that identify an instruction or account type. Anchor uses 8 bytes (`sha256("global:<handler>")` for instructions, `sha256("account:<Name>")` for accounts). `AccountConstraint` v2 pins 1–8 byte account discriminators natively.

### Instructions sysvar

Read-only account `Sysvar1nstructions1111111111111111111111111` listing all instructions in the transaction; see [Introspection](/reference/language#introspection).

## Ballista `BVM2` terms

### Template

A compiled `BVM2` bytecode payload declaring accounts, inputs, optional batch rows/groups, and steps. It can be stored on chain once (`CreateTemplate` / chunked upload) or executed ephemerally (`RunInline`).

### CapabilityManifest

A 48-byte deterministic summary computed by the on-chain verifier and stamped into bytes `80..128` of every finalized `TemplateAccountHeader` v3: `cap_flags`, `worst_case_vm_cu`, `max_expanded_cpis`, `max_cpi_accounts`, `max_signer_slots`, `max_writable_slots`, `pinned_callee_count`, `max_cpi_data_len`, and `callee_set_hash`. See [Capabilities & `RunChecked`](/guide/capabilities).

### `RunChecked`

Instruction `7`: runs a stored template only if its stored `payload_hash` matches `expected_payload_hash` and its `CapabilityManifest.cap_flags` includes every bit in `required_cap_flags`.

### `RunInline`

Instruction `8`: verifies and executes ephemeral `BVM2` bytecode carried directly in instruction data (`<= 4,096 B`) with no template PDA and zero rent.

### Post-condition trailer

A compact caller-attached binary block (`1..=16` assertions, `<= 512 B`) appended after `run_inputs` when `RUN_FLAG_HAS_TRAILER` is set. Ballista snapshots pre-state before instruction 0 and checks post-state after execution in Frame 1, enabling safe runs of untrusted templates. See [`RunInline` & Lighthouse trailers](/guide/inline-and-trailers).

### Merkle allowlist

A zero-rent, stateless membership and per-caller parameter check built from `OP_SHA256` and `OP_VERIFY_MERKLE` against a pinned 32-byte Merkle root (`merkleAllowlist`). Replaces `BVM1`'s removed `RegistryEntry` accounts.

### TemplateModule

A reusable compile-time template fragment (`defineModule` / `TemplateModule`) spliced into a host template via `step.inline` / `inlineModule` with zero extra SVM CPI frames.

### Step

One item in a template's step list: `let`/`snapshot`, `assign`, `require`, `if`/`else`, `forEach`, `repeat`, `breakIf`, `revalidateAccount`, `captureReturnData`, `guardSignerGroup`, `invoke`, `emit`, `setReturnData`, or compile-time `inline`.

### Run input

A typed value passed with each run (`bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, or `bytes`). **Row inputs** repeat once per batch row.

### Batch & row

A repeated row of 1–16 accounts (and up to 8 row inputs) processed by `step.forEach`.

### Account group

A caller-sized list of remaining accounts (up to 8 groups per template) forwarded to a CPI. Protect signer-delegating group CPIs with `step.guardSignerGroup`.

### Runtime accounts

Accounts passed to a run excluding the template PDA: fixed accounts, batch rows, then account-group members (`<= 63` on `Run`/`RunChecked`, `<= 64` on `RunInline`).

### Register bank

One of four untagged typed register banks (`w64` ≤ 64, `w128` ≤ 32, `pk` ≤ 32, `bytes` ≤ 32), partitioned at `carry_limit_*` into root/carried registers and loop-local scratch. Registers never outlive a transaction.

### Verifier

The linear-time static checker (`ProgramView::verify` + `common/src/kernel.rs`) that validates `BVM2` payloads before `CreateTemplate`, `FinalizeTemplate`, or `RunInline` and computes `CapabilityManifest`.

### Finalize

The verification step that stamps `CapabilityManifest` and locks a stored template's bytecode against edits. Closable templates (`immutable: false`) can later be closed with `CloseTemplate` to reclaim rent; `IMMUTABLE` templates (`immutable: true`) stay permanent.
