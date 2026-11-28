<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Limits

Every limit enforced by the `BVM2` program, SDK compilers, and the Solana runtime. Values match `common/src/template/{wire,account,trailer}.rs`.

## Program limits

Enforced on chain across all 16 instructions (`0..=15`):

### Accounts & groups

| Limit | Constant | Maximum |
| --- | --- | ---: |
| Total accounts per instruction (`entrypoint!`) / `RunInline` runtime accounts | `MAX_RUNTIME_ACCOUNTS` | **64** |
| Runtime accounts on `Run` / `RunChecked` (excluding `template`) | `MAX_RUNTIME_ACCOUNTS - 1` | **63** |
| Runtime accounts on `RunAsGrant` (excluding 4 prefix accounts, or 5 with `AUTO_CLOSE_ON_EXHAUST`) | None | **60** (or **59**) |
| CPI accounts on `VaultOwnerInvoke` (excluding `owner`, `vault_pda`, `target_program`) | `MAX_RUNTIME_ACCOUNTS - 3` | **61** |
| Accounts per batch row | `MAX_BATCH_STRIDE` | **16** (min 1) |
| Account groups per template | `MAX_ACCOUNT_GROUPS` | **8** |
| Accounts per CPI (declared + forwarded group) | `MAX_CPI_ACCOUNTS` | **64** |
| Owner pins per `AccountConstraint` v2 | None | **2** |
| Discriminator pin length per `AccountConstraint` v2 | `MAX_DISC_LEN` | **8 bytes** (1..=8 when enabled) |

### Policy vaults, grants & creation fees

| Limit | Constant | Value / Maximum |
| --- | --- | ---: |
| `PolicyVault` PDA account data | None | **0 bytes** (System-owned, 0 rent) |
| `GrantAccountHeader` v1 size | `GRANT_ACCOUNT_HEADER_LEN` | **200 bytes** (exact, 8B-aligned) |
| Inline mutable `grant.state` per `GrantAccount` | `MAX_GRANT_STATE_LEN` | **128 bytes** (total `GrantAccount` `200..=328 B`) |
| `bound_params` per `RunAsGrant` (hashed via `SHA-256`) | `MAX_BOUND_PARAMS_BYTES` | **1,024 bytes** |
| Vault salts per `(owner, policy_template)` | `u16` | **65,536** (`0..=65,535`) |
| Grant IDs per `vault_pda` | `u16` | **65,536** (`0..=65,535`) |
| `OP_EMIT` origin slice on `RunAsGrant` | `GRANT_EMIT_ORIGIN_LEN` | **64 bytes** (`template[32] \|\| grant_pda[32]`) |
| `FeeConfigHeader` v1 account size | `FEE_CONFIG_ACCOUNT_LEN` | **88 bytes** (exact, non-closable) |
| Default / hard cap template creation fee | `DEFAULT_TEMPLATE_FEE_LAMPORTS` / `MAX_TEMPLATE_FEE_LAMPORTS` | **0.01 SOL** / **0.1 SOL** (`100,000,000` lamports) |
| Default / hard cap grant creation fee | `DEFAULT_GRANT_FEE_LAMPORTS` / `MAX_GRANT_FEE_LAMPORTS` | **0.002 SOL** / **0.02 SOL** (`20,000,000` lamports) |
| Execution, staging, revocation & close protocol fees | None | **0 lamports** (permanently free) |

### CPIs, compute & control flow

| Limit | Constant | Maximum |
| --- | --- | ---: |
| CPI descriptors per template | `MAX_CPI_DESCRIPTORS` | **64** |
| Worst-case expanded CPIs across loops & branches | `MAX_EXPANDED_CPIS` | **64** |
| Instruction data per CPI (including `VaultOwnerInvoke`) | `MAX_CPI_DATA_LEN` | **4,096 bytes** |
| Static worst-case VM compute units | `MAX_WORST_CASE_VM_CU` | **400,000 CU** |
| Loops per template (`forEach` + `repeat`, non-nested) | `MAX_LOOPS` | **8** |
| Count-loop `max` passes (`repeat`) | None | **255** (min 1) |
| Structured `IF` / `ELSE` nesting depth | `MAX_IF_DEPTH` | **4** |

### Inputs & post-condition trailers

| Limit | Constant | Maximum |
| --- | --- | ---: |
| Input declarations (fixed + row) | `MAX_INPUTS` | **32** |
| Row inputs per batch row | `MAX_ROW_INPUTS` | **8** |
| Total input values (`fixed + max_iter * row`) | `MAX_INPUT_VALUES` | **256** |
| Encoded `run_inputs` (group lengths + input values) | `MAX_INPUT_BYTES` | **1,024 bytes** |
| Single `bytes` value (input, literal, read, bound param, emit, return data, sha256) | `MAX_RETURN_DATA_LEN` | **1,024 bytes** |
| Caller-attached Lighthouse post-conditions per run | `MAX_POST_CONDITIONS` | **16** (min 1 when flag set) |
| Caller-attached post-condition trailer bytes | `MAX_TRAILER_BYTES` | **512 bytes** |
| `PC_ACCOUNT_DATA_EQ` expected slice length | None | **64 bytes** (min 1) |

### Bytecode, typed banks & crypto

| Limit | Constant | Maximum |
| --- | --- | ---: |
| Stored `BVM2` template payload | `MAX_TEMPLATE_PAYLOAD_LEN` | **10,240 bytes** |
| Ephemeral `RunInline` `BVM2` payload | `MAX_INLINE_PAYLOAD_LEN` | **4,096 bytes** |
| Code words (4-byte aligned) | `MAX_CODE_WORDS` | **1,024 words** (4,096 B) |
| Decoded VM instructions (`42` opcodes) | `MAX_VM_INSTRUCTIONS` | **512** (min 1) |
| `w64` bank registers (`bool`, `u64`, `i64`) | `MAX_REGS_W64` | **64** |
| `w128` bank registers (`u128`, `i128`) | `MAX_REGS_W128` | **32** |
| `pk` bank registers (`pubkey`) | `MAX_REGS_PK` | **32** |
| `bytes` bank registers (`bytes`) | `MAX_REGS_BYTES` | **32** |
| `ConstU64[]` pool entries | `MAX_CONSTS_U64` | **128** |
| `PubkeyRecord[]` entries | `MAX_PUBKEYS` | **128** |
| PDA seeds per derivation (excluding bump) | `MAX_PDA_SEEDS` | **15** (<= 32 B each) |
| Merkle proof depth (`VERIFY_MERKLE`) | `MAX_MERKLE_DEPTH` | **32** sorted / **31** positional |
| `SHA256` input segments | None | **32** (`<= 1,024` B total) |
| `EMIT` / `SET_RETURN_DATA` segments | None | **64** (`<= 1,024` B total) |

### Registers & loop partitioning {#registers}

Both SDK compilers run linear-scan register allocation independently across the four typed banks (`w64`, `w128`, `pk`, `bytes`) and partition each bank into two zones at `carry_limit_*`:

- **`0 .. carry_limit_B`:** Root / carried registers. Written inside loops only if already initialized before the loop with the exact same `RegType` (and `bytes` `max_len <= pre_loop_max_len`).
- **`carry_limit_B .. regs_B`:** Loop-local scratch, cleared statically at loop entry and exit.

This partition guarantees type soundness across every pass (including `BREAK_IF` and 0-iteration loops) with **zero runtime loop snapshot memory**. Inspect bank usage with `compiled.stats.banks` and `compiled.stats.carryLimits` (or `inspectTemplate(bytes)`).

## SDK compiler limits

| Limit | Maximum |
| --- | ---: |
| Top-level steps (before module inlining) | 512 |
| Steps inside a loop or `if`/`else` body | 256 |
| Data parts per CPI / `emit` / `setReturnData` | 64 |
| Step label length | 64 characters |

## Transaction limits {#transaction-ceilings}

Solana's runtime ceilings often bind before Ballista's:

### Transaction size {#transaction-size}

A legacy or version 0 transaction holds at most **1,232 bytes**. With the creator as sole signer and fee payer, these are the exact measured single-instruction ceilings:

| Instruction | Accounts (incl. program) | Legacy tx ceiling | Version 0 tx ceiling |
| --- | --- | ---: | ---: |
| `CreateTemplate` (no `treasury`, 4 accts) | 5 keys | **926 bytes** max payload | **924 bytes** max payload |
| `CreateTemplate` (with `treasury`, 5 accts) | 6 keys | **893 bytes** max payload | **891 bytes** max payload |
| `WriteTemplateChunk` (2 accts) | 3 keys | **1,023 bytes** max chunk | **1,021 bytes** max chunk |
| `FinalizeTemplate` (no `treasury` / with `treasury`) | 5 / 6 keys | **270 B** / **303 B** total tx | **272 B** / **305 B** total tx |

All **{{ facts.protocolExamples }} flagship protocol templates ({{ facts.protocolMinBytes }}–{{ facts.protocolMaxBytes }} B)** and all **3 flagship Policy Vault templates ({{ facts.vaultSizes.aiAgentPaymentVault }}–{{ facts.vaultSizes.deferredSquadsSwap }} B)** upload in one legacy transaction without a `treasury` account (`<= 926 B`). When `treasury` is attached (`893 B` legacy / `891 B` v0), all 3 Policy Vault templates and 11 of 12 protocol templates still upload in one transaction, while `jupiterOracleCheckedSwap` ({{ facts.protocolSizes.jupiterOracleCheckedSwap }} B) chunks automatically via `buildKitTemplateUploadPlan` or `upload_with_fee`.

For `RunInline`, v0 transactions comfortably carry **~250–400 byte** templates alongside accounts and inputs; Solana's 4,096-byte version 1 transactions carry full multi-protocol templates inline (`MAX_INLINE_PAYLOAD_LEN = 4,096`).

### Accounts per transaction {#accounts-per-transaction}

Solana caps transaction locks at **64 accounts** total (lookup tables included). On a stored `Run`/`RunChecked`, Ballista and the template account use 2 slots (leaving up to 62 runtime accounts, or 61 if the fee payer is distinct). On `RunInline`, Ballista uses 1 slot (leaving up to 63 runtime accounts). On `RunAsGrant`, prefix accounts use 4 slots (or 5 with `AUTO_CLOSE_ON_EXHAUST`) plus Ballista itself, leaving up to 59 (or 58) unique runtime accounts when `vault_pda` or `caller` is reused.

### Instruction trace {#instruction-trace}

A transaction runs at most **64 total instructions** including every nested CPI at every depth. Ballista's static `max_expanded_cpis <= 64` counts only direct CPIs from the template; size loops to include callees' internal CPIs (for example, Jupiter + pool + events + transfers).

### Call depth {#call-depth}

Solana nests calls at most **5 frames** deep (Frame 1 = top-level transaction instruction). A Ballista run executes in Frame 1, so invoked programs start at Frame 2. Use [compile-time module inlining](/guide/accounts-and-cpis#compile-time-composition) instead of nested Ballista CPIs so composed workflows keep 0 extra CPI frames.

### Compute {#compute}

Simulate the exact transaction and set a compute-unit limit with headroom (`createComputeUnitProvider` in `@jac0xb/ballista/kit` defaults to +10% margin). Live Mollusk baselines (`fixtures/cu-ceilings.json`; full per-op profile in `benches/compute_units.md`): **{{ fmt(facts.cu.emptyRun) }} CU** empty stored run, **{{ fmt(facts.cu.inlineEmpty) }} CU** empty `RunInline`, **{{ fmt(facts.cu.singleTransfer) }} CU** single transfer (**{{ fmt(facts.cu.singleTransferTrailer) }} CU** with a 2-rule Lighthouse trailer; `0 CU` when unused), **{{ fmt(facts.cu.createGrantAiAgent) }} CU** `CreateGrant` (16 B state), **{{ fmt(facts.cu.runAsGrantAiAgent) }} CU** AI agent `RunAsGrant`, **{{ fmt(facts.cu.runAsGrantDutchBounty) }} CU** Dutch-bounty `RunAsGrant`, **{{ fmt(facts.cu.vaultOwnerInvoke) }} CU** `VaultOwnerInvoke`, **{{ fmt(facts.cu.revokeGrant) }} CU** `RevokeGrant`, **{{ fmt(facts.cu.closeGrant) }} CU** `CloseGrant`, **~300 CU/bump** PDA derivation, and **0.00 CU/iter** loop snapshot overhead. Note that `sol_log_data` charges `100 CU` per call + `100 CU` per slice + `1 CU` per byte.

## Static vs runtime enforcement {#static-versus-runtime}

- **Static (`CreateTemplate`, `FinalizeTemplate`, `RunInline`):** Payload size, section tiling, canonical 42-opcode encodings, all 4 register banks and `carry_limit_*`, `IF`/`ELSE` and loop nesting, clock-taint laundering through `grant.state`, Strict Vault Gate (`CAP_VAULT_ELIGIBLE`), dead table records across all 5 tables, static account/bound-param/grant-state bounds, worst-case CPI count (`<= 64`), worst-case CPI/output/hash byte lengths, and `worst_case_vm_cu <= 400,000`.
- **Runtime (every run & creation):** `FeeConfig` PDA/header resolution, cap bounds, and treasury anti-aliasing on `CreateTemplate`/`FinalizeTemplate`/`CreateGrant`; `RunChecked` `payload_hash` & `required_cap_flags`; `RunAsGrant` authorization (`CAP_VAULT_ELIGIBLE`, `template_payload_hash`, revoked/delegate/expiry/ready_slot/max_runs, `sha256(bound_params)`); runtime account count and exact batch row count (`min..=max`); every `AccountConstraint` (including `ACCOUNT_VAULT_SIGNER`, 2 owners, and 1–8 B discriminator); streaming `run_inputs` validation; `PostConditionTrailer` pre-snapshots and post-assertions; dynamic offsets/lengths; `REPEAT` counts; `GUARD_SIGNER_GROUP` scans; `STRICT_READONLY` / `grant_pda` / `template_pda` writable-CPI checks; `OP_DUTCH_BOUNTY` `min <= max`; and CPI account count (`<= 64`).

## Heap & stack

`Scratch` allocates zero CPI buffers for zero-CPI templates, right-sizes CPI buffers to `max_cpi_accounts` and `max_cpi_data_len` otherwise, allocates `output` and `return_bufs` lazily, and carries no loop snapshot. CPI execution uses tiered `invoke_bounded::<8/16/32/64>` and `invoke_bounded_signed::<8/16/32/64>` monomorphizations. Vault/grant opcodes, fee handlers, and the 512-byte post-condition snapshot buffer live in isolated `#[inline(never)]` frames to stay comfortably inside SBPF's 4 KiB stack frame and 32 KiB default heap. See `benches/compute_units.md` for current binary metrics.
