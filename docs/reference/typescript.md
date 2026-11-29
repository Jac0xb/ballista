# TypeScript SDK

The `@jac0xb/ballista` package authors, composes, compiles, inspects, and disassembles `BVM2` templates, encodes all **16 instructions (`0..=15`)**, `bound_params`, and Lighthouse post-condition trailers, decodes `TemplateAccount`, `GrantAccount`, and `FeeConfig` accounts, and decodes all 97 errors and `BEV2` / 2-slice `OP_EMIT` logs. The core package has zero RPC dependency.

The Solana Kit adapter, `@jac0xb/ballista/kit`, wraps descriptors into Solana Kit instructions, derives template, `PolicyVault`, `GrantAccount`, `FeeConfig`, and `ProgramData` PDAs, fetches live `GrantAccount` and `FeeConfig` accounts, estimates compute units, and plans uploads.

## Authoring

| API | Purpose |
| --- | --- |
| `defineTemplate(document)` | Validate a `BVM2` template document with Zod and fill defaults |
| `defineModule(input)` / `inlineModule(mod, opts?)` | Define and instantiate reusable compile-time `TemplateModule`s (0 extra CPI frames; supports vault and grant steps/expressions) |
| `account.fixed(name)` / `account.iteration(name)` | Refer to a fixed account or a current batch-row account (`forEach` only) |
| `account.systemProgram()` | Declare the System Program pinned by address |
| `expression.*` | Literals (`bool`, `u64`, `i64`, `u128`, `i128`, `pubkey`, `bytes`), `input`, `rowInput`, `variable`, `snapshot`, `accountField`, `accountKey`, `accountData`, `accountDataBytes`, `readBytes`, `sliceBytes`, `bytesLength`, `returnData`, `sha256`, `verifyMerkle`, `pda`, `clockSlot`, `clockUnixTimestamp`, `clockEpoch`, `loopIndex`, `accountGroupLength`, `signedDelta`, `neg`, `abs`, `multiplyDivide`, `powerOfTen`, checked math, bit ops, comparisons, casts, `select`, introspection, and grant expressions (`readBoundParam`, `readBoundParamBytes`, `readGrantState`, `dutchBounty`, `grantOwner`, `grantDelegate`, `grantCaller`, `grantReadySlot`, `grantExpiryTs`, `grantRunsUsed`, `grantMaxRuns`) |
| `step.let` / `snapshot` / `assign` / `require` | Bind, reassign carried/branched vars, or assert invariants |
| `step.if(cond, then, else?, label?)` | Structured conditional branch (`<= 4` nested deep) |
| `step.forEach(steps, { carry?, label? })` / `step.repeat(count, steps, { max, carry?, label? })` | Bounded non-nested loops (`<= 8` per template) |
| `step.breakIf(cond, label?)` | Early exit from enclosing loop |
| `step.revalidateAccount(acct, label?)` | Re-run `AccountConstraint` v2 validation mid-run |
| `step.captureReturnData(name, expectedProgram?, label?)` | Capture CPI return bytes into a `bytes` variable |
| `step.guardSignerGroup({ group, signer, allowed?, requireSortedUnique?, allowSignerWritable?, label? })` | Block unauthorized writable signer/vault-signer/token/mint accounts in a forwarded group |
| `step.invoke(descriptor)` | Execute a plain CPI with zero PDA signer seeds (`when?`, `accountGroup?`, `programAddress?`, `dynamicWritable?`) |
| `step.invokeVaultSigned(descriptor)` | Execute a `PolicyVault`-signed CPI under `RunAsGrant` (requires >= 1 `{ vaultSigner: true }` account) |
| `step.writeGrantState(offset, type, value, label?)` | Update inline `0..=128 B` `grant.state` under `RunAsGrant` |
| `step.emit(parts, label?)` / `step.setReturnData(parts, label?)` | Log attributed 2-slice `Program data:` or set run return data |
| `step.inline(module, options?)` | Splice a `TemplateModule` into the template at compile time |
| `data.literal(bytes)` / `data.encode(encoding, value)` | Build CPI, `sha256`, `emit`, or `setReturnData` bytes (`u8`..`i128`, `pubkey`, `bool`, `bytes`) |

### Template document & account constraints

A `defineTemplate` document accepts `inputs` (`bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, `bytes`), `accounts`, optional `batch` (`maxIterations: 1..=64`, `minIterations`, `row` of 1..=16 accounts, `rowInputs` up to 8), `accountGroups` (up to 8), `emitEvent` (logs 48-byte `BEV2`), and `steps`.

An `AccountConstraint` accepts:
- `signer`, `vaultSigner` (fixed slots only; mutually exclusive with `signer` and `executable`), `executable`, and at most one of `writable`, `dynamicWritable`, or `strictReadonly`;
- `address` (32-byte `Uint8Array`);
- `owner` (32 B) or `owners` (`[ownerA, ownerB]`, 2 distinct 32 B addresses);
- `minDataLength` (`u32`, auto-raised for static-offset reads);
- `discriminator` (1..=8-byte `Uint8Array` at offset `0`, or `{ offset, bytes }`);
- `unsafeUnpinned` (default `false`; waives compiler pin checks and clears the corresponding manifest flags).

## Compilation, inspection & disassembly

```ts
import {
  TEMPLATE_FLAG_IMMUTABLE,
  checkStrictVaultGate,
  compileTemplate,
  decodeFeeConfigAccount,
  decodeGrantAccount,
  decodeMissingVaultCapabilities,
  decodeTemplateAccount,
  disassembleTemplate,
  inspectTemplate,
  isVaultEligible,
  missingVaultEligibilityCaps,
} from '@jac0xb/ballista';

const compiled = compileTemplate(template, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
// compiled.bytes, compiled.hash, compiled.manifest, compiled.stats,
// compiled.inputOrder, compiled.rowInputOrder, compiled.fixedAccountOrder,
// compiled.batchAccountOrder, compiled.accountGroupOrder, compiled.sourceMap

const inspection = inspectTemplate(compiled.bytes); // banks, carryLimits, capFlags, worstCaseVmCu, pinnedCallees, calleeSetHash
const text = disassembleTemplate(compiled.bytes, compiled.manifest);
const stored = decodeTemplateAccount(accountBytes); // 128-byte v3 header (immutable, manifest) + payload
const grant = decodeGrantAccount(grantAccountBytes); // 200-byte v1 header + 0..=128 B state (all 7 invariants)
const feeConfig = decodeFeeConfigAccount(feeConfigBytes); // 88-byte v1 header (all 7 invariants)
```

`disassembleTemplate` produces byte-identical output to Rust's `ballista_common::template::disassemble` (including `S|VS|W|DW|SRO|X`, `-` for `0`, `META_GRANT_*`, and opcodes `38..=42`).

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
- Built-in adapters: `pythPriceAdapter({ feedId?, maxAgeSeconds?, requirePositive? })`, `orcaPositionAdapter()`, and `jupiterRouteAdapter({ maxPlatformFeeBps?, maxRouteArgsLength?, allowSignerWritable? })`. See [Compile-time module composition](/guide/accounts-and-cpis#compile-time-composition).

## Protocol, crypto, Merkle & PolicyVault helpers

| Helper | Purpose |
| --- | --- |
| `systemTransfer` / `tokenTransfer` | Plain System SOL transfer / SPL Token transfer CPI (`OP_INVOKE`) |
| `vaultSystemTransfer` / `vaultTokenTransfer` | Vault-signed SOL / SPL Token transfer CPI (`OP_INVOKE_VAULT_SIGNED`) |
| `grantDailyLimit({ spendAmount, dailyLimit, windowSeconds, stateOffset?, name? })` | Branchless `OP_SELECT` rolling-window spend cap over 16 B of `grant.state` |
| `encodeBoundParams(fields)` / `hashBoundParams(bytes)` | Encode typed little-endian `bound_params` (`0..=1,024 B`) and compute `SHA-256` (`EMPTY_BOUND_PARAMS_HASH` when empty) |
| `computeDutchBounty(min, max, readySlot, durationSlots, currentSlot)` | Exact pure-TS mirror of `OP_DUTCH_BOUNTY` (`undefined` iff `min > max`) |
| `createAssociatedTokenAccount` / `ensureAssociatedTokenAccount` | Unconditional or `isEmpty`-guarded ATA creation |
| `assertPda` / `assertAta` (`assertAssociatedTokenAccount`) | Canonical or supplied-bump PDA/ATA check (~300 CU/bump) |
| `ed25519Signature({ sysvar, index, signer, messageLength, name? })` | Verify Ed25519 precompile instruction with strict recursive `signer` provenance check |
| `merkleAllowlist({ member \| leaf \| leafParts, domain?, root, proof, mode?, label? })` | Zero-rent stateless Merkle allowlist (`OP_SHA256` + `OP_VERIFY_MERKLE`); refuses non-constant `root` |
| `hashMerkleLeaf` / `buildMerkleTree` / `merkleHashSortedPair` / `merkleHashPositional` | Off-chain SHA-256 Merkle tree and proof builders matching `OP_VERIFY_MERKLE` |
| `addressBytes(base58)` | Base58 address → 32-byte `Uint8Array` |
| `anchorDiscriminator(name)` / `anchorAccountDiscriminator(name)` | First 8 bytes of `sha256("global:<name>")` and `sha256("account:<Name>")` |

Well-known address constants: `BALLISTA_PROGRAM_ADDRESS`, `SYSTEM_PROGRAM_ADDRESS_BYTES`, `TOKEN_PROGRAM_ADDRESS_BYTES`, `TOKEN_2022_PROGRAM_ADDRESS_BYTES`, `ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES`, `INSTRUCTIONS_SYSVAR_ADDRESS_BYTES`, `ED25519_PROGRAM_ADDRESS_BYTES`, `BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES`, plus `capabilityFlag` (with `CAP_VAULT_ELIGIBLE_REQUIREMENTS`, `CAP_SAFETY_MASK`, `CAP_EFFECT_MASK`, `CAP_FLAGS_MASK`), `GRANT_FLAG_*`, `EMPTY_BOUND_PARAMS_HASH`, `FEE_CONFIG_*`, `FEE_UPDATE_FLAG_FREEZE_AUTHORITY`, `DEFAULT_TEMPLATE_FEE_LAMPORTS`, `DEFAULT_GRANT_FEE_LAMPORTS`, `MAX_TEMPLATE_FEE_LAMPORTS`, `MAX_GRANT_FEE_LAMPORTS`, `MAX_*` limits, `opcode` (`1..=42`), `INSTRUCTION_*` (`0..=15`), `RUNTIME_ERROR_NAMES` (58), and `VERIFIER_ERROR_NAMES` (39).

## Lifecycle, runs, grants & fee config (`0..=15`)

```ts
import {
  CAP_VAULT_ELIGIBLE_REQUIREMENTS,
  buildCloseGrantInstruction,
  buildCloseTemplateInstruction,
  buildCreateGrantInstruction,
  buildInitFeeConfigInstruction,
  buildRevokeGrantInstruction,
  buildRunAsGrantInstruction,
  buildRunCheckedInstruction,
  buildRunInlineInstruction,
  buildRunInstruction,
  buildUpdateFeeConfigInstruction,
  buildVaultOwnerInvokeInstruction,
  capabilityFlag,
  encodeCloseGrant,
  encodeCreateGrant,
  encodeInitFeeConfig,
  encodeRevokeGrant,
  encodeRunAsGrant,
  encodeUpdateFeeConfig,
  encodeVaultOwnerInvoke,
  planTemplateUpload,
  postConditions,
  resumeTemplateUpload,
} from '@jac0xb/ballista';
```

- **Template upload & close (`0..=5`):** `planTemplateUpload(compiled, templateId, { immutable?, maxInstructionDataBytes? })`, `resumeTemplateUpload(compiled, account)`, `encode{Create,Begin,Write,Finalize,Cancel,Close}Template`, and `build*Instruction` descriptors. `buildCreateTemplateInstruction` and `buildFinalizeTemplateInstruction` require `feeConfigAddress` (readonly) and accept optional `feeTreasuryAddress` (writable when active fee `> 0`). `immutable` defaults to `false` (must be `true` for `PolicyVault` templates).
- **Direct execution (`6..=8`):** `buildRunInstruction`, `buildRunCheckedInstruction` (pins `expectedPayloadHash` and `requiredCapFlags`), and `buildRunInlineInstruction` (zero-rent ephemeral execution). All three are permanently 0 protocol fee and accept optional `postConditions`.
- **Policy vaults & grants (`9..=13`):**
  - `buildCreateGrantInstruction` / `encodeCreateGrant`: creates a `GrantAccount` (`owner`, optional separate `payer`, `template`, `feeConfigAddress`, optional `feeTreasuryAddress`, `salt`, `grantId`, `flags`, `stateLength`, `initialState`, `maxRuns`, `expiryTs`, `readySlot`, `delegate`, `boundParamsHash`).
  - `buildRevokeGrantInstruction` / `encodeRevokeGrant`: idempotently revokes a grant as `owner` (0 fee).
  - `buildCloseGrantInstruction` / `encodeCloseGrant`: closes a grant (`owner` anytime, or anyone after `expiryTs` returning rent strictly to `owner`; 0 fee).
  - `buildRunAsGrantInstruction` / `encodeRunAsGrant`: executes a `CAP_VAULT_ELIGIBLE` template with `boundParams`, optional `rentRecipient` (required when `AUTO_CLOSE_ON_EXHAUST` is set), and optional `postConditions` (0 fee).
  - `buildVaultOwnerInvokeInstruction` / `encodeVaultOwnerInvoke`: unconditional `owner` escape hatch in passthrough or explicit `(writableMask, signerMask)` mode (0 fee).
- **Protocol creation fee config (`14..=15`):**
  - `buildInitFeeConfigInstruction` / `encodeInitFeeConfig`: initializes the singleton 88 B `FeeConfig` PDA (signed by the BPF Loader v3 `ProgramData` upgrade authority; supports `freezeAuthority: true` for genesis freeze).
  - `buildUpdateFeeConfigInstruction` / `encodeUpdateFeeConfig`: updates fees (within hard caps), rotates `newAuthority` / `newTreasury`, or permanently freezes `FeeConfig` with `freezeAuthority: true`.
- **Lighthouse post-conditions:** `postConditions.solMinDelta`, `solMaxDebit`, `tokenMinDelta`, `tokenMaxDebit`, `tokenAuthorityUnchanged`, `accountOwnerIs`, `accountDataEq`, plus `encodePostConditionTrailer` / `decodePostConditionTrailer`.

## Errors, `BEV2` events & 2-slice `OP_EMIT`

```ts
import {
  decodeBallistaError,
  decodeBallistaFailure,
  decodeBallistaProgramData,
  decodeEmitEvent,
  decodeMissingVaultCapabilities,
  decodeRunEvent,
  explainRunError,
  failedInvocation,
  failedProgram,
  parseProgramData,
} from '@jac0xb/ballista';
```

- `failedInvocation(logs)` returns `{ program, height, invocation }`.
- `explainRunError(code, compiled, { logs?, programAddress?, expectedHeight? })` decodes step word PCs, fixed/row `InvalidRunInputs`, `AccountConstraintFailed`, `CpiAccountLimitExceeded`, `InvalidPostCondition` / `PostConditionFailed`, `VaultPolicyNotEligible` missing capability bits, fee errors `6052..=6057`, and refuses to misattribute nested Ballista failures (`height > expectedHeight`).
- `decodeBallistaProgramData(fields)` dispatches 48-byte `BEV2` run events (`decodeRunEvent`: `origin = 'stored' | 'inline' | 'grant'`, with `templateAddress?` and `grantAddress?`) and 2-slice `OP_EMIT` records (`decodeEmitEvent`: 32 B template, 6 B `"INLINE"`, or 64 B `template || grantPda`).

## Solana Kit adapter (`@jac0xb/ballista/kit`)

```ts
import {
  BALLISTA_ADDRESS,
  BPF_LOADER_UPGRADEABLE_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  buildKitCancelTemplateInstruction,
  buildKitCloseGrantInstruction,
  buildKitCloseTemplateInstruction,
  buildKitCreateGrantInstruction,
  buildKitCreateTemplateInstruction,
  buildKitFinalizeTemplateInstruction,
  buildKitInitFeeConfigInstruction,
  buildKitResumeTemplateUploadPlan,
  buildKitRevokeGrantInstruction,
  buildKitRunAsGrantInstruction,
  buildKitRunCheckedInstruction,
  buildKitRunInlineInstruction,
  buildKitRunInstruction,
  buildKitTemplateUploadPlan,
  buildKitUpdateFeeConfigInstruction,
  buildKitVaultOwnerInvokeInstruction,
  createComputeUnitProvider,
  decodeFeeConfigAccount,
  decodeGrantAccount,
  fetchFeeConfigAccount,
  fetchGrantAccount,
  findFeeConfigAddress,
  findFreeTemplateId,
  findGrantAddress,
  findPolicyVaultAddress,
  findProgramDataAddress,
  getComputeUnitsConsumed,
  getTemplateAddress,
  measureInstructionInTransaction,
  measureTransactionMessage,
  toKitInstruction,
} from '@jac0xb/ballista/kit';
```

`KitAccountBinding` accepts `{ address, writable?, signer? }`. `findPolicyVaultAddress` (alias `getPolicyVaultAddress`), `findGrantAddress` (alias `getGrantAddress`), `findFeeConfigAddress` (alias `getFeeConfigAddress`), and `findProgramDataAddress` (alias `getProgramDataAddress`) derive canonical PDAs. `fetchGrantAccount` and `fetchFeeConfigAccount` fetch and strictly validate live accounts over RPC.

The Kit creation builders (`buildKitCreateTemplateInstruction`, `buildKitFinalizeTemplateInstruction`, `buildKitCreateGrantInstruction`, `buildKitTemplateUploadPlan`, `buildKitResumeTemplateUploadPlan`) derive `feeConfigAddress` automatically and accept an optional `feeTreasury?: Address` when active creation fees are `> 0`.

## Run from a dApp

### Signers {#signers}

Bind a Kit `TransactionSigner` on any non-fee-payer signer account:

<<< @/../clients/js/examples/sdk/second-signer.ts#second-signer

### Lookup tables

Version 0 transactions use address lookup tables to shrink account keys from 32 bytes to 1 byte (still bounded by Solana's 64-account lock limit):

<<< @/../clients/js/examples/sdk/lookup-tables.ts#lookup-tables

### Simulation, errors & events

Simulate unsigned before asking a wallet to sign; see [Errors and events](/guide/errors-and-events).
