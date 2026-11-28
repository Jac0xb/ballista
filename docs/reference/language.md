# Template language

Complete reference for everything a `BVM2` + Phase 2 template can declare and execute. Function names use the TypeScript SDK (`@jac0xb/ballista`); Rust's `ballista_sdk::template` mirrors every feature in `snake_case` and compiles to byte-identical `BVM2` bytecode. See [Rust SDK](/reference/rust), [Policy vaults](/guide/policy-vaults), and [Limits](/reference/limits).

When a template is stored (`CreateTemplate` / `FinalizeTemplate`) or run ephemerally (`RunInline`), Ballista's linear-time verifier checks the bytecode once: confirming bounded termination, typed 4-bank register safety, zero dead table records, static worst-case CPI (`<= 64`) and VM CU (`<= 400,000`) limits, the Strict Vault Gate (`CAP_VAULT_ELIGIBLE`) when Phase 2 vault/grant features are used, and computing its 48-byte [`CapabilityManifest`](/guide/capabilities).

## Values & typed register banks

`BVM2` supports **seven register types** across four untagged banks:

| Type | Bank | Max regs | Width | Typical use |
| --- | --- | ---: | ---: | --- |
| `bool` | `w64` | 64 | 1 B (stored as `0`/`1` in `u64`) | Conditions and flags |
| `u64` | `w64` | 64 | 8 B | Lamports, token amounts, slots, offsets |
| `i64` | `w64` | 64 | 8 B | Timestamps, Pyth prices/exponents, signed deltas |
| `u128` | `w128` | 32 | 16 B | Wide intermediate amounts, Q64.64 sqrt prices |
| `i128` | `w128` | 32 | 16 B | Exact signed deltas (`after - before`) across full `u64`/`u128` ranges |
| `pubkey` | `pk` | 32 | 32 B | Addresses, PDA derivations, SHA-256 digests, Merkle roots |
| `bytes` | `bytes` | 32 | declared `maxLength <= 1,024` | Route args, Merkle proofs, CPI return data, bound params slices |

Numeric types never coerce implicitly. Use `expression.cast(to, value)` (`'u64' | 'i64' | 'u128' | 'i128'`), which checks bounds and fails with `ArithmeticOverflow` (`6016`) if the value does not fit.

## Inputs

A template declares up to 32 named inputs (fixed plus row). Narrow wire types (`u8`, `u16`, `u32`, `i32`) save transaction bytes and widen on load (`u8`/`u16`/`u32` → `u64`; `i32` → sign-extended `i64`):

- Wire types: `bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, `bytes` (`maxLength: 1..=1024`).
- Callers encode group lengths (`1 B` per group), fixed inputs, then batch row inputs contiguously in declaration order (`<= 1,024` bytes total, excluding any optional Lighthouse post-condition trailer).
- Up to `8` row inputs per batch row; `fixed_inputs + max_iterations * row_inputs <= 256`.

## Accounts (`AccountConstraint` v2)

Each declared account (fixed or batch row) enforces:

- **Privileges:** `signer`, `vaultSigner` (fixed slots only; mutually exclusive with `signer` and `executable`; verified equal to `vault_pda` under `RunAsGrant`, rejected outside `RunAsGrant` with `GrantRequired`, `6045`), `executable`, and at most one mutability flag:
  - `writable: true` — must be writable at run start; CPIs may mark it writable.
  - `dynamicWritable: true` — accepts read-only or writable; CPIs marked `dynamicWritable: true` forward `account.is_writable()`.
  - `strictReadonly: true` — allowed to be transaction-wide writable (for sibling instructions like `Pyth::post_update`), but blocked from being passed writable to any CPI (`StrictReadonlyViolation`, `6029`).
- **Pins:** `address` (32 B), `owner` (32 B) or `owners: [ownerA, ownerB]` (2 distinct 32 B program IDs), `minDataLength` (`u32`), and `discriminator` (`1..=8` bytes at offset `0` or `{ offset, bytes }` within `minDataLength`).

Default compiler rules (waivable per slot via `unsafeUnpinned: true`, which clears the corresponding `CAP_*` manifest flags and breaks `CAP_VAULT_ELIGIBLE`):
- Every CPI program and PDA program must be `executable` and pin `address`.
- Every account whose data is read must pin `address` or `owner`/`owners`.

Reference accounts in steps with `account.fixed(name)` or `account.iteration(name)` (inside `forEach` only).

## Reading state

| Constructor | Result | Notes |
| --- | --- | --- |
| `expression.input(name)` / `rowInput(name)` | Declared widened type | `rowInput` inside `forEach` only |
| `expression.variable(name)` / `snapshot(name)` | Binding's type | In-scope bindings |
| `expression.bool/u64/i64/u128/i128/pubkey/bytes(v)` | Literal type | `bytes <= 1,024` B |
| `expression.accountField(acct, field)` | See below | `key`, `owner`, `lamports`, `dataLength`, `isEmpty`, `isWritable` |
| `expression.accountKey(name)` | `pubkey` | Shorthand for fixed account `key` |
| `expression.accountData(acct, offset, type)` | Widened scalar | `bool`, `u8`..`i128`, `pubkey`; static `u16` or dynamic `u64` offset |
| `expression.accountDataBytes(acct, offset, len)` | `bytes` | Zero-copy borrow; requires `strictReadonly` (or zero-CPI non-writable) |
| `expression.readBytes(buf, offset, type)` | Widened scalar | Static `u16` or dynamic `u64` offset into `bytes`; OOB → `BytesOutOfRange` (`6027`) |
| `expression.sliceBytes(buf, offset, len)` | `bytes` | Zero-copy sub-slice (static or dynamic offset/len); OOB → `BytesOutOfRange` |
| `expression.bytesLength(buf)` | `u64` | Byte length of a `bytes` register |
| `expression.returnData(type, offset?)` | Widened scalar | Shorthand directly after an unguarded `invoke` (see `step.captureReturnData` for multi-field reads) |
| `expression.sha256(parts)` | `pubkey` | Hashes 1..=32 `DataPart`s (`<= 1,024` B) via `sol_sha256` |
| `expression.verifyMerkle(leaf, root, proof, mode?)` | `bool` | `'sorted'` (`<= 32` levels × 32 B) or `'positional'` (`<= 31` levels × 33 B) |
| `expression.pda(program, seeds, bump?)` | `pubkey` | 1..=15 seeds (`<= 32` B each); ~300 CU/bump |
| `expression.clockSlot()` / `clockUnixTimestamp()` / `clockEpoch()` | `u64` / `i64` / `u64` | Marks register `clock_tainted` in manifest analysis |
| `expression.loopIndex()` | `u64` | Zero-based pass index inside `forEach` or `repeat` |
| `expression.groupLength(group)` | `u64` | Number of members supplied for `group` |
| `expression.readBoundParam(offset, type)` | Widened scalar | `RunAsGrant` only (`OP_READ_BOUND_PARAM`); reads authenticated `bound_params` (`<= 1,024 B`); static or dynamic offset; OOB → `BoundParamsOutOfRange` (`6048`) |
| `expression.readBoundParamBytes(offset, len)` | `bytes` | `RunAsGrant` only; zero-copy slice of `bound_params` (static or dynamic offset/len) |
| `expression.readGrantState(offset, type)` | Widened scalar | `RunAsGrant` only (`OP_READ_GRANT_STATE`); static `off + width <= 128`; inherits `grant_state_clock_tainted`; OOB → `GrantStateOutOfBounds` (`6049`) |
| `expression.dutchBounty(min, max, duration, readySlot?)` | `u64` | `OP_DUTCH_BOUNTY`: linear ramp from `min` at `readySlot` (or `grant.ready_slot` if omitted) to `max` over `duration` slots; native `mul64+divlu`; `min > max` → `InvalidDutchBounty` (`6050`); marks `clock_tainted` |
| `expression.grantOwner()` / `grantDelegate()` / `grantCaller()` | `pubkey` | `RunAsGrant` only (`META_GRANT_*` `8..=10`) |
| `expression.grantReadySlot()` / `grantExpiryTs()` / `grantRunsUsed()` / `grantMaxRuns()` | `u64` / `i64` / `u64` / `u64` | `RunAsGrant` only (`META_GRANT_*` `11..=14`; `grantRunsUsed` is pre-increment) |

### PDAs (`~300 CU/bump`) {#pdas}

Ballista derives PDAs using `sol_sha256` + `sol_curve_validate_point` (`utils/pda.rs`), costing **~300 CU per bump attempt** (not Solana's 1,500 CU syscall). Without `bump`, `OP_DERIVE_PDA` searches canonical bumps `255..=1`; with `bump`, `OP_CREATE_PDA` runs a single derivation (~300 CU) proving `(seeds, bump)` without proving canonicity.

### Introspection {#introspection}

Declare a fixed account pinned to `INSTRUCTIONS_SYSVAR_ADDRESS_BYTES` (`unsafeUnpinned` never waives this):

- `instructionCount(sysvar)`, `currentInstructionIndex(sysvar)` (top-level instruction index)
- `instructionProgram(sysvar, index)`, `instructionAccountCount(sysvar, index)`, `instructionDataLength(sysvar, index)`
- `instructionAccount(sysvar, index, position)`, `instructionAccountFlags(...)`, `instructionAccountIsSigner(...)`, `instructionAccountIsWritable(...)`
- `instructionData(sysvar, index, offset, type)`, `instructionDataBytes(sysvar, index, offset, length)` (static or dynamic `u64` length)

Out-of-bounds introspection reads fail with `InstructionOutOfRange` (`6026`).

## Computation

All arithmetic is checked (no silent wrap or truncation):

- **Binary numeric:** `add`, `subtract`, `multiply`, `divide`, `remainder`, `min`, `max` (matching `u64`, `i64`, `u128`, or `i128`).
- **Unary numeric:** `neg(x)` (checked on `i64`/`i128`), `abs(x)` (`i64 -> u64`, `i128 -> u128`).
- **Exact wide math:** `multiplyDivide(a, b, divisor, 'down' | 'up')` (`u64` or `u128`, exact double-width product via native `mul64`), `powerOfTen(exp, 'u128' | 'u64')` (`<= 38` for `u128`, `<= 19` for `u64`), `dutchBounty(min, max, duration, readySlot?)` (native `mul64` + `divlu`, zero `__multi3`/`__udivti3`).
- **Exact signed delta:** `signedDelta(after, before, target?)` (`u64 -> i64`, `u64 -> i128`, `i64 -> i128`, `u128 -> i128`).
- **Unsigned bit ops (`u64` / `u128`):** `shiftLeft` (checked), `shiftRight` (floors; `>= width => 0`), `bitAnd`, `bitOr`, `bitXor`.
- **Comparisons & logic:** `equal`, `notEqual` (any matching type), `lessThan`..`greaterThanOrEqual` (matching numeric), `and`, `or`, `not`, `select(cond, ifTrue, ifFalse)` (eager — evaluates both operands; use `select` for branchless clock logic under `CAP_NO_CLOCK_BRANCH`, and `step.if` for lazy branching).

## Steps {#steps}

| Constructor | Effect |
| --- | --- |
| `step.require(condition, label?)` | Revert transaction (`RequirementFailed`, `6018`) if `false` |
| `step.let(name, value, label?)` / `step.snapshot(...)` | Bind a value to a named register |
| `step.assign(name, value, label?)` | Update a carried variable inside a loop or an outer variable inside `step.if`/`else` |
| `step.if(condition, thenSteps, elseSteps?, label?)` | Structured conditional branch (`<= 4` nested deep); skipped branch never executes |
| `step.forEach(steps, { carry?, label? })` | Loop over caller-supplied batch rows (top level, non-nested) |
| `step.repeat(count, steps, { max, carry?, label? })` | Counted loop (`max: 1..=255`, `count > max` → `LoopCountExceeded`, `6025`) |
| `step.breakIf(condition, label?)` | Early exit from enclosing `forEach` or `repeat` (including inside `step.if`) |
| `step.revalidateAccount(acct, label?)` | Re-run full `AccountConstraint` v2 check mid-run (`AccountConstraintFailed`, `6023`) |
| `step.captureReturnData(name, expectedProgram?, label?)` | Capture last CPI (or pinned executable program) return data into a `bytes` variable |
| `step.guardSignerGroup({ group, signer, allowed?, requireSortedUnique?, allowSignerWritable?, label? })` | Block unauthorized writable signer/vault-signer/token/mint accounts in a forwarded group (`SignerGroupViolation`, `6030`) |
| `step.invoke({ program, accounts, data, when?, accountGroup?, programAddress?, label? })` | Execute plain CPI with zero PDA signer seeds (`OP_INVOKE`) |
| `step.invokeVaultSigned({ program, accounts, data, when?, accountGroup?, programAddress?, label? })` | `RunAsGrant` only (`OP_INVOKE_VAULT_SIGNED`): requires >= 1 `vaultSigner: true` account entry, signs strictly with active `PolicyVault` PDA seeds |
| `step.writeGrantState(offset, type, value, label?)` | `RunAsGrant` only (`OP_WRITE_GRANT_STATE`): writes scalar/pubkey at `offset` (`off + width <= 128`), flushed before post-conditions; propagates clock taint |
| `step.emit(parts, label?)` | Log 2-slice attributed `Program data:` record (`[origin, payload]`) |
| `step.setReturnData(parts, label?)` | Set up to 1,024 B return data (at most once per path, outside loops, no later CPI) |
| `step.inline(module, options?)` | Compile-time splice of a `TemplateModule` (0 extra SVM CPI frames; supports Phase 2 steps & expressions) |

### Data parts

CPI data (`<= 4,096` B), `sha256` (`<= 1,024` B), `emit` (`<= 1,024` B), and `setReturnData` (`<= 1,024` B) build from:
- `data.literal(bytes)`
- `data.encode(encoding, value)` where `encoding` is `'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bool' | 'bytes'`. Narrowing integer encodings check range and fail with `ArithmeticOverflow` (`6016`).

### Assertions & helpers {#assertions}

- **`assertPda` / `assertAta`** (`assertAssociatedTokenAccount`): verify canonical or supplied-bump PDA/ATA addresses.
- **`ed25519Signature({ sysvar, index, signer, messageLength, name? })`**: verifies an Ed25519 precompile instruction and provides typed `.field(offset, type)` reads. Enforces a strict recursive provenance check on `signer`.
- **`merkleAllowlist({ member | leaf | leafParts, domain?, root, proof, mode?, label? })`**: zero-rent stateless Merkle membership assertion (`OP_SHA256` + `OP_VERIFY_MERKLE`); rejects any non-constant `root`.
- **`grantDailyLimit({ spendAmount, dailyLimit, windowSeconds, stateOffset?, name? })`** (`grant_daily_limit` in Rust): emits a 100% branchless `OP_SELECT` rolling-window spend limiter over 16 B of `grant.state` (`[windowStartTs: i64, spentInWindow: u64]`) that satisfies `CAP_NO_CLOCK_BRANCH` and `CAP_VAULT_ELIGIBLE`.
- **`vaultSystemTransfer` / `vaultTokenTransfer`** (`vault_system_transfer` / `vault_token_transfer` in Rust): convenience wrappers emitting `step.invokeVaultSigned` for vault-owned SOL and SPL/Token-2022 transfers.

### Output rules {#output}

- **`step.emit(parts)`:** First part must be `data.literal` of `>= 4` bytes not starting with `"BEV"`. Runtime emits 2 slices (`[origin, bytes]`) where `origin` is the 32-byte template address (`Run`/`RunChecked`), 6-byte `"INLINE"` (`RunInline`), or 64-byte `template[32] || grant_pda[32]` (`RunAsGrant`).
- **`step.setReturnData(parts)`:** Outside loops only, at most once per execution path, and no `step.invoke` or `step.invokeVaultSigned` may follow it.

## What the language excludes

- **No arbitrary jumps, recursion, or nested loops:** Every template halts with a statically computed `worst_case_vm_cu <= 400,000` and `max_expanded_cpis <= 64`.
- **No mutable or unpinned vault policies:** Any template using Phase 2 vault signing, grant state, or `OP_DUTCH_BOUNTY` must satisfy all six `CAP_VAULT_ELIGIBLE` requirements (including `CAP_IMMUTABLE` and `CAP_NO_CLOCK_BRANCH`) or verification fails with `VaultPolicyNotEligible` (`6138`).
- **No unguarded account discovery:** Group members cannot be read arbitrarily and never sign; use `step.guardSignerGroup` whenever forwarding a group alongside an external signer or `vaultSigner`.
