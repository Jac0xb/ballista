# TypeScript SDK

The `@jac0xb/ballista` package authors, composes, compiles, inspects, and disassembles `BVM2` templates, encodes all 9 instructions (`0..=8`) and Lighthouse v2 post-condition trailers, and decodes errors and `BEV2` / 2-slice `OP_EMIT` logs. The core package has zero RPC dependency.

The Solana Kit adapter, `@jac0xb/ballista/kit`, wraps descriptors into Solana Kit instructions, derives PDAs, estimates compute units, and plans uploads.

## Authoring

| API | Purpose |
| --- | --- |
| `defineTemplate(document)` | Validate a `BVM2` template document with Zod and fill defaults |
| `defineModule(input)` / `inlineModule(mod, opts?)` | Define and instantiate reusable compile-time `TemplateModule`s (0 extra CPI frames) |
| `account.fixed(name)` / `account.iteration(name)` | Refer to a fixed account or a current batch-row account (`forEach` only) |
| `account.systemProgram()` | Declare the System Program pinned by address |
| `expression.*` | Literals (`bool`, `u64`, `i64`, `u128`, `i128`, `pubkey`, `bytes`), `input`, `rowInput`, `variable`, `snapshot`, `accountField` (`key`, `owner`, `lamports`, `dataLength`, `isEmpty`, `isWritable`), `accountKey`, `accountData`, `accountDataBytes`, `readBytes`, `sliceBytes`, `bytesLength`, `returnData`, `sha256`, `verifyMerkle`, `pda`, `clockSlot`, `clockUnixTimestamp`, `clockEpoch`, `loopIndex`, `groupLength`, `signedDelta`, `neg`, `abs`, `multiplyDivide`, `powerOfTen`, checked math, bit ops, comparisons, casts, `select`, and introspection |
| `step.let` / `snapshot` / `assign` / `require` | Bind, reassign carried/branched vars, or assert invariants |
| `step.if(cond, then, else?, label?)` | Structured conditional branch (`<= 4` nested deep) |
| `step.forEach(steps, { carry?, label? })` / `step.repeat(count, steps, { max, carry?, label? })` | Bounded non-nested loops (`<= 8` per template) |
| `step.breakIf(cond, label?)` | Early exit from enclosing loop |
| `step.revalidateAccount(acct, label?)` | Re-run `AccountConstraint` v2 validation mid-run |
| `step.captureReturnData(name, expectedProgram?, label?)` | Capture CPI return bytes into a `bytes` variable |
| `step.guardSignerGroup({ group, signer, allowed?, requireSortedUnique?, allowSignerWritable?, label? })` | Block unauthorized writable signer/token/mint accounts in a forwarded group |
| `step.invoke(descriptor)` | Execute a CPI (`when?`, `accountGroup?`, `programAddress?`, `dynamicWritable?` on account entries) |
| `step.emit(parts, label?)` / `step.setReturnData(parts, label?)` | Log template-attributed 2-slice `Program data:` or set run return data |
| `step.inline(module, options?)` | Splice a `TemplateModule` into the template at compile time |
| `data.literal(bytes)` / `data.encode(encoding, value)` | Build CPI, `sha256`, `emit`, or `setReturnData` bytes (`u8`..`i128`, `pubkey`, `bool`, `bytes`) |

### Template document & account constraints

A `defineTemplate` document accepts `inputs` (`bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, `bytes`), `accounts`, optional `batch` (`maxIterations: 1..=64`, `minIterations`, `row` of 1..=16 accounts, `rowInputs` up to 8), `accountGroups` (up to 8), `emitEvent` (logs 48-byte `BEV2`), and `steps`.

An `AccountConstraint` accepts:
- `signer`, `executable`, and at most one of `writable`, `dynamicWritable`, or `strictReadonly`;
- `address` (32-byte `Uint8Array`);
- `owner` (32 B) or `owners` (`[ownerA, ownerB]` — 2 distinct 32 B addresses);
- `minDataLength` (`u32`, auto-raised for static-offset reads);
- `discriminator` (1..=8-byte `Uint8Array` at offset `0`, or `{ offset, bytes }`);
- `unsafeUnpinned` (default `false`; waives compiler pin checks and clears the corresponding manifest flags).

## Compilation, inspection & disassembly

```ts
import {
  compileTemplate,
  decodeTemplateAccount,
  disassembleTemplate,
  inspectTemplate,
} from '@jac0xb/ballista';

const compiled = compileTemplate(template);
// compiled.bytes, compiled.hash, compiled.manifest, compiled.stats,
// compiled.inputOrder, compiled.rowInputOrder, compiled.fixedAccountOrder,
// compiled.batchAccountOrder, compiled.accountGroupOrder, compiled.sourceMap

const inspection = inspectTemplate(compiled.bytes); // banks, carryLimits, capFlags, worstCaseVmCu, pinnedCallees, calleeSetHash
const text = disassembleTemplate(compiled.bytes, compiled.manifest);
const stored = decodeTemplateAccount(accountBytes); // 128-byte v3 header (immutable, manifest) + payload
```

`disassembleTemplate` produces byte-identical output to Rust's `ballista_common::template::disassemble`.

## Compile-time modules & built-in adapters

```ts
import {
  defineModule,
  inlineModule,
  jupiterRouteAdapter,
  orcaPositionAdapter,
  pythPriceAdapter,
  step,
} from '@jac0xb/ballista';
```

- `defineModule` / `inlineModule` / `step.inline` compose reusable modules into one flat `BVM2` template with **0 extra SVM CPI frames**.
- Built-in adapters: `pythPriceAdapter({ feedId?, maxAgeSeconds?, requirePositive? })`, `orcaPositionAdapter()`, and `jupiterRouteAdapter({ maxPlatformFeeBps?, maxRouteArgsLength? })`. See [Compile-time composition](/guide/composition).

## Protocol, crypto & Merkle helpers

| Helper | Purpose |
| --- | --- |
| `systemTransfer` / `tokenTransfer` | System SOL transfer / SPL Token transfer CPI |
| `createAssociatedTokenAccount` / `ensureAssociatedTokenAccount` | Unconditional or `isEmpty`-guarded ATA creation |
| `assertPda` / `assertAta` (`assertAssociatedTokenAccount`) | Canonical or supplied-bump PDA/ATA check (~300 CU/bump) |
| `ed25519Signature({ sysvar, index, signer, messageLength, name? })` | Verify Ed25519 precompile instruction with strict recursive `signer` provenance check |
| `merkleAllowlist({ member \| leaf \| leafParts, domain?, root, proof, mode?, label? })` | Zero-rent stateless Merkle allowlist (`OP_SHA256` + `OP_VERIFY_MERKLE`); refuses non-constant `root` |
| `hashMerkleLeaf` / `buildMerkleTree` / `merkleHashSortedPair` / `merkleHashPositional` | Off-chain SHA-256 Merkle tree and proof builders matching `OP_VERIFY_MERKLE` |
| `addressBytes(base58)` | Base58 address → 32-byte `Uint8Array` |
| `anchorDiscriminator(name)` / `anchorAccountDiscriminator(name)` | First 8 bytes of `sha256("global:<name>")` and `sha256("account:<Name>")` |

Well-known address constants: `BALLISTA_PROGRAM_ADDRESS`, `SYSTEM_PROGRAM_ADDRESS_BYTES`, `TOKEN_PROGRAM_ADDRESS_BYTES`, `TOKEN_2022_PROGRAM_ADDRESS_BYTES`, `ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES`, `INSTRUCTIONS_SYSVAR_ADDRESS_BYTES`, `ED25519_PROGRAM_ADDRESS_BYTES`, plus `CAP_*` capability flag constants, `MAX_*` limits, `opcode`, `INSTRUCTION_*` (`0..=8`), `RUNTIME_ERROR_NAMES` (34), and `VERIFIER_ERROR_NAMES` (38).

## Lifecycle, runs & Lighthouse v2 trailers

```ts
import {
  buildCloseTemplateInstruction,
  buildRunCheckedInstruction,
  buildRunInlineInstruction,
  buildRunInstruction,
  CAP_ALL_PROGRAMS_PINNED,
  CAP_IMMUTABLE,
  encodeCloseTemplate,
  encodeRunChecked,
  encodeRunInline,
  planTemplateUpload,
  postConditions,
  resumeTemplateUpload,
} from '@jac0xb/ballista';
```

- **Upload & close (`0..=5`):** `planTemplateUpload(compiled, templateId, { immutable?, maxInstructionDataBytes? })`, `resumeTemplateUpload(compiled, account)`, `encodeCreateTemplate`, `encodeBeginTemplate`, `encodeWriteTemplateChunk`, `encodeFinalizeTemplate`, `encodeCancelTemplate`, `encodeCloseTemplate` (and `build*Instruction` descriptors). `immutable` defaults to `false` (closable via `CloseTemplate`).
- **Execution (`6..=8`):** `buildRunInstruction`, `buildRunCheckedInstruction` (pins `expectedPayloadHash` and `requiredCapFlags`), and `buildRunInlineInstruction` (zero-rent ephemeral execution, no `templateAddress`). All three accept optional `postConditions`.
- **Lighthouse v2 post-conditions:** `postConditions.solMinDelta`, `solMaxDebit`, `tokenMinDelta`, `tokenMaxDebit`, `tokenAuthorityUnchanged`, `accountOwnerIs`, `accountDataEq`, plus `encodePostConditionTrailer` / `decodePostConditionTrailer`. Fixed account slots can be passed by name or numeric `runtime_accounts` index.

## Errors, `BEV2` events & 2-slice `OP_EMIT`

```ts
import {
  decodeBallistaError,
  decodeBallistaFailure,
  decodeBallistaProgramData,
  decodeEmitEvent,
  decodeRunEvent,
  explainRunError,
  failedInvocation,
  failedProgram,
  parseProgramData,
} from '@jac0xb/ballista';
```

- `failedInvocation(logs)` returns `{ program, height, invocation }`.
- `explainRunError(code, compiled, { logs?, programAddress?, expectedHeight? })` decodes step word PCs, fixed/row `InvalidRunInputs`, `AccountConstraintFailed`, `CpiAccountLimitExceeded`, `InvalidPostCondition` / `PostConditionFailed`, and refuses to misattribute nested Ballista failures (`height > expectedHeight`) to the outer template.
- `decodeBallistaProgramData(fields)` dispatches 48-byte `BEV2` run events (`decodeRunEvent`: `{ version, origin, iterations, expanded, executed, originId, templateAddress? }`) and 2-slice `OP_EMIT` records (`decodeEmitEvent`: `{ origin, templateAddress?, data }`).

## Solana Kit adapter (`@jac0xb/ballista/kit`)

```ts
import {
  BALLISTA_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  buildKitCancelTemplateInstruction,
  buildKitCloseTemplateInstruction,
  buildKitCreateTemplateInstruction,
  buildKitResumeTemplateUploadPlan,
  buildKitRunCheckedInstruction,
  buildKitRunInlineInstruction,
  buildKitRunInstruction,
  buildKitTemplateUploadPlan,
  createComputeUnitProvider,
  findFreeTemplateId,
  getComputeUnitsConsumed,
  getTemplateAddress,
  measureInstructionInTransaction,
  measureTransactionMessage,
  toKitInstruction,
} from '@jac0xb/ballista/kit';
```

`KitAccountBinding` accepts `{ address, writable?, signer? }` (`writable` applies to account-group members and `dynamicWritable: true` accounts). `buildKitTemplateUploadPlan` with `transactionMessage` sizes instructions against the exact transaction message (`957 B` one-shot v0 cap; all 12 flagship protocol templates fit in 1 transaction).

## Run from a dApp

### Signers {#signers}

Bind a Kit `TransactionSigner` on any non-fee-payer signer account:

<<< @/../clients/js/examples/sdk/second-signer.ts#second-signer

### Lookup tables

Version 0 transactions use address lookup tables to shrink account keys from 32 bytes to 1 byte (still bounded by Solana's 64-account lock limit):

<<< @/../clients/js/examples/sdk/lookup-tables.ts#lookup-tables

### Simulation, errors & events

Simulate unsigned before asking a wallet to sign; see [Errors and events](/guide/errors-and-events).
