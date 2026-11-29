import type { CompiledTemplate } from './compiler.js';
import { hashBoundParams } from './grant.js';
import { SYSTEM_PROGRAM_ADDRESS_BYTES } from './helpers.js';
import type { AccountConstraint, InputDefinition } from './schema.js';
import {
  encodePostConditionTrailer,
  resolvePostConditions,
  type PostCondition,
} from './trailer.js';
import {
  CAP_FLAGS_MASK,
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  EMPTY_BOUND_PARAMS_HASH,
  FEE_UPDATE_FLAGS_MASK,
  FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
  GRANT_CREATE_FLAGS_MASK,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  MAX_BOUND_PARAMS_BYTES,
  MAX_CPI_DATA_LENGTH,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_GRANT_STATE_LENGTH,
  MAX_INLINE_PAYLOAD_LENGTH,
  MAX_INPUT_BYTES,
  MAX_RUNTIME_ACCOUNTS,
  MAX_TEMPLATE_FEE_LAMPORTS,
  MAX_TEMPLATE_PAYLOAD_LENGTH,
  RUN_FLAG_HAS_TRAILER,
  TEMPLATE_ACCOUNT_DISCRIMINATOR,
  TEMPLATE_ACCOUNT_HEADER_LENGTH,
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_FLAG_IMMUTABLE,
  TEMPLATE_FLAGS_MASK,
  VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS,
  capabilityFlag,
  type CapabilityManifest,
} from './wire.js';

export const BALLISTA_PROGRAM_ADDRESS = 'BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR';
export const TEMPLATE_STATE_UPLOADING = 0;
export const TEMPLATE_STATE_FINALIZED = 1;

export const INSTRUCTION_CREATE_TEMPLATE = 0;
export const INSTRUCTION_BEGIN_TEMPLATE = 1;
export const INSTRUCTION_WRITE_TEMPLATE_CHUNK = 2;
export const INSTRUCTION_FINALIZE_TEMPLATE = 3;
export const INSTRUCTION_CANCEL_TEMPLATE = 4;
export const INSTRUCTION_CLOSE_TEMPLATE = 5;
export const INSTRUCTION_RUN = 6;
export const INSTRUCTION_RUN_CHECKED = 7;
export const INSTRUCTION_RUN_INLINE = 8;
export const INSTRUCTION_CREATE_GRANT = 9;
export const INSTRUCTION_REVOKE_GRANT = 10;
export const INSTRUCTION_CLOSE_GRANT = 11;
export const INSTRUCTION_RUN_AS_GRANT = 12;
export const INSTRUCTION_VAULT_OWNER_INVOKE = 13;
export const INSTRUCTION_INIT_FEE_CONFIG = 14;
export const INSTRUCTION_UPDATE_FEE_CONFIG = 15;

export interface UploadInstruction {
  kind: 'create' | 'begin' | 'write' | 'finalize';
  data: Uint8Array;
  offset?: number;
}

export interface TemplateUploadPlan {
  mode: 'oneShot' | 'chunked';
  instructions: readonly UploadInstruction[];
  payloadLength: number;
  payloadHash: Uint8Array;
  immutable: boolean;
}

export interface DecodedTemplateAccount {
  version: 3;
  state: 0 | 1;
  bump: number;
  flags: number;
  immutable: boolean;
  templateId: number;
  creator: Uint8Array;
  payloadLength: number;
  writtenLength: number;
  payloadHash: Uint8Array;
  manifest: CapabilityManifest;
  payload: Uint8Array;
}

export interface AccountBinding {
  address: Uint8Array;
  /**
   * Used for account-group members and `dynamicWritable: true` accounts. Fixed/row accounts with
   * static `writable` / `strictReadonly` flags take their privileges from the template schema.
   */
  writable?: boolean;
}

/** Row values, group sizes, and optional post-condition trailer accompanying a run. */
export interface RunInputOptions {
  /** One record per batch row, each holding every row input. Required when the template declares row inputs. */
  rows?: readonly Readonly<Record<string, RunInputValue>>[];
  /** One length per declared account group, in declaration order. */
  groupLengths?: readonly number[];
  /** Optional caller-attached Lighthouse post-conditions appended after run inputs. */
  postConditions?: readonly PostCondition[];
  /** Total runtime accounts (used for bounds-checking post-condition indices). */
  runtimeAccountCount?: number;
}

export interface InstructionAccountDescriptor {
  address: Uint8Array;
  signer: boolean;
  writable: boolean;
}

export interface InstructionDescriptor {
  programAddress: Uint8Array;
  accounts: readonly InstructionAccountDescriptor[];
  data: Uint8Array;
}

export type RunInputValue = boolean | bigint | number | Uint8Array;

export interface CreateTemplateOptions {
  /** If `true`, sets `TEMPLATE_FLAG_IMMUTABLE` (cannot be closed once finalized). Default `false`. */
  immutable?: boolean;
}

export function encodeCreateTemplate(
  compiled: CompiledTemplate,
  templateId: number,
  options: CreateTemplateOptions = {},
): Uint8Array {
  validateTemplateId(templateId);
  const flags = options.immutable ? TEMPLATE_FLAG_IMMUTABLE : 0;
  const writer = new Writer();
  writer.u8(INSTRUCTION_CREATE_TEMPLATE);
  writer.u16(templateId);
  writer.u8(flags);
  writer.raw(compiled.hash);
  writer.raw(compiled.bytes);
  return writer.finish();
}

export function encodeBeginTemplate(
  compiled: CompiledTemplate,
  templateId: number,
  options: CreateTemplateOptions = {},
): Uint8Array {
  validateTemplateId(templateId);
  const flags = options.immutable ? TEMPLATE_FLAG_IMMUTABLE : 0;
  const writer = new Writer();
  writer.u8(INSTRUCTION_BEGIN_TEMPLATE);
  writer.u16(templateId);
  writer.u8(flags);
  writer.u32(compiled.bytes.length);
  writer.raw(compiled.hash);
  return writer.finish();
}

export function encodeWriteTemplateChunk(offset: number, bytes: Uint8Array): Uint8Array {
  if (bytes.length === 0) throw new RangeError('Template chunks cannot be empty');
  const writer = new Writer();
  writer.u8(INSTRUCTION_WRITE_TEMPLATE_CHUNK);
  writer.u32(offset);
  writer.raw(bytes);
  return writer.finish();
}

export function encodeFinalizeTemplate(): Uint8Array {
  return Uint8Array.of(INSTRUCTION_FINALIZE_TEMPLATE);
}

export function encodeCancelTemplate(): Uint8Array {
  return Uint8Array.of(INSTRUCTION_CANCEL_TEMPLATE);
}

export function encodeCloseTemplate(): Uint8Array {
  return Uint8Array.of(INSTRUCTION_CLOSE_TEMPLATE);
}

export function buildCreateTemplateInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
  feeConfigAddress: Uint8Array;
  feeTreasuryAddress?: Uint8Array;
  templateId: number;
  immutable?: boolean;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  assertAddress(input.feeConfigAddress, 'fee config address');
  if (input.feeTreasuryAddress !== undefined) {
    assertAddress(input.feeTreasuryAddress, 'fee treasury address');
  }
  const accounts: InstructionAccountDescriptor[] = [
    { address: input.creatorAddress.slice(), signer: true, writable: true },
    { address: input.templateAddress.slice(), signer: false, writable: true },
    { address: SYSTEM_PROGRAM_ADDRESS_BYTES.slice(), signer: false, writable: false },
    { address: input.feeConfigAddress.slice(), signer: false, writable: false },
  ];
  if (input.feeTreasuryAddress !== undefined) {
    accounts.push({ address: input.feeTreasuryAddress.slice(), signer: false, writable: true });
  }
  return {
    programAddress: input.programAddress.slice(),
    accounts,
    data: encodeCreateTemplate(input.compiled, input.templateId, { immutable: input.immutable }),
  };
}

export function buildBeginTemplateInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
  templateId: number;
  immutable?: boolean;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.creatorAddress.slice(), signer: true, writable: true },
      { address: input.templateAddress.slice(), signer: false, writable: true },
      { address: SYSTEM_PROGRAM_ADDRESS_BYTES.slice(), signer: false, writable: false },
    ],
    data: encodeBeginTemplate(input.compiled, input.templateId, { immutable: input.immutable }),
  };
}

export function buildWriteTemplateChunkInstruction(input: {
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
  offset: number;
  bytes: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.creatorAddress.slice(), signer: true, writable: true },
      { address: input.templateAddress.slice(), signer: false, writable: true },
    ],
    data: encodeWriteTemplateChunk(input.offset, input.bytes),
  };
}

export function buildFinalizeTemplateInstruction(input: {
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
  feeConfigAddress: Uint8Array;
  feeTreasuryAddress?: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  assertAddress(input.feeConfigAddress, 'fee config address');
  if (input.feeTreasuryAddress !== undefined) {
    assertAddress(input.feeTreasuryAddress, 'fee treasury address');
  }
  const accounts: InstructionAccountDescriptor[] = [
    { address: input.creatorAddress.slice(), signer: true, writable: true },
    { address: input.templateAddress.slice(), signer: false, writable: true },
    { address: SYSTEM_PROGRAM_ADDRESS_BYTES.slice(), signer: false, writable: false },
    { address: input.feeConfigAddress.slice(), signer: false, writable: false },
  ];
  if (input.feeTreasuryAddress !== undefined) {
    accounts.push({ address: input.feeTreasuryAddress.slice(), signer: false, writable: true });
  }
  return {
    programAddress: input.programAddress.slice(),
    accounts,
    data: encodeFinalizeTemplate(),
  };
}

export function buildCancelTemplateInstruction(input: {
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.creatorAddress.slice(), signer: true, writable: true },
      { address: input.templateAddress.slice(), signer: false, writable: true },
    ],
    data: encodeCancelTemplate(),
  };
}

export function buildCloseTemplateInstruction(input: {
  programAddress: Uint8Array;
  creatorAddress: Uint8Array;
  templateAddress: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.creatorAddress, 'creator address');
  assertAddress(input.templateAddress, 'template address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.creatorAddress.slice(), signer: true, writable: true },
      { address: input.templateAddress.slice(), signer: false, writable: true },
    ],
    data: encodeCloseTemplate(),
  };
}

export function planTemplateUpload(
  compiled: CompiledTemplate,
  templateId: number,
  options: { maxInstructionDataBytes?: number; immutable?: boolean; forceChunked?: boolean } = {},
): TemplateUploadPlan {
  validateTemplateId(templateId);
  const immutable = options.immutable ?? false;
  const maxInstructionDataBytes = options.maxInstructionDataBytes ?? 3_500;
  if (maxInstructionDataBytes < 64) throw new RangeError('Instruction data limit is too small');
  const oneShot = encodeCreateTemplate(compiled, templateId, { immutable });
  if (!options.forceChunked && oneShot.length <= maxInstructionDataBytes) {
    return {
      mode: 'oneShot',
      instructions: [{ kind: 'create', data: oneShot }],
      payloadLength: compiled.bytes.length,
      payloadHash: compiled.hash,
      immutable,
    };
  }

  const chunkLength = maxInstructionDataBytes - 5;
  const instructions: UploadInstruction[] = [
    { kind: 'begin', data: encodeBeginTemplate(compiled, templateId, { immutable }) },
  ];
  for (let offset = 0; offset < compiled.bytes.length; offset += chunkLength) {
    const bytes = compiled.bytes.slice(offset, Math.min(offset + chunkLength, compiled.bytes.length));
    instructions.push({ kind: 'write', offset, data: encodeWriteTemplateChunk(offset, bytes) });
  }
  instructions.push({ kind: 'finalize', data: encodeFinalizeTemplate() });
  return {
    mode: 'chunked',
    instructions,
    payloadLength: compiled.bytes.length,
    payloadHash: compiled.hash,
    immutable,
  };
}

export function resumeTemplateUpload(
  compiled: CompiledTemplate,
  account: DecodedTemplateAccount | Uint8Array,
  options: { maxInstructionDataBytes?: number } = {},
): TemplateUploadPlan {
  const decoded = account instanceof Uint8Array ? decodeTemplateAccount(account) : account;
  if (decoded.state !== TEMPLATE_STATE_UPLOADING) throw new TypeError('Template is already finalized');
  if (decoded.payloadLength !== compiled.bytes.length || !equalBytes(decoded.payloadHash, compiled.hash)) {
    throw new TypeError('On-chain upload does not match the compiled template');
  }
  if (!equalBytes(decoded.payload.slice(0, decoded.writtenLength), compiled.bytes.slice(0, decoded.writtenLength))) {
    throw new TypeError('Previously uploaded template bytes do not match');
  }

  const maxInstructionDataBytes = options.maxInstructionDataBytes ?? 3_500;
  const chunkLength = maxInstructionDataBytes - 5;
  if (chunkLength <= 0) throw new RangeError('Instruction data limit is too small');
  const instructions: UploadInstruction[] = [];
  for (let offset = decoded.writtenLength; offset < compiled.bytes.length; offset += chunkLength) {
    const bytes = compiled.bytes.slice(offset, Math.min(offset + chunkLength, compiled.bytes.length));
    instructions.push({ kind: 'write', offset, data: encodeWriteTemplateChunk(offset, bytes) });
  }
  instructions.push({ kind: 'finalize', data: encodeFinalizeTemplate() });
  return {
    mode: 'chunked',
    instructions,
    payloadLength: compiled.bytes.length,
    payloadHash: compiled.hash,
    immutable: decoded.immutable,
  };
}

export function encodeRunInputs(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: Pick<RunInputOptions, 'rows' | 'groupLengths'> = {},
): Uint8Array {
  const writer = new Writer();
  const groupLengths = options.groupLengths ?? [];
  if (groupLengths.length !== compiled.accountGroupOrder.length) {
    throw new TypeError(`Expected ${compiled.accountGroupOrder.length} account group lengths`);
  }
  for (const length of groupLengths) {
    if (!Number.isInteger(length) || length < 0 || length > 0xff) {
      throw new RangeError('Account group length must be 0 to 255');
    }
    writer.u8(length);
  }
  for (const name of compiled.inputOrder) {
    if (!(name in values)) throw new TypeError(`Missing input: ${name}`);
    encodeInput(writer, compiled.template.inputs[name]!, values[name]!);
  }
  const unknown = Object.keys(values).filter((name) => !compiled.inputOrder.includes(name));
  if (unknown.length > 0) throw new TypeError(`Unknown inputs: ${unknown.join(', ')}`);
  const rows = options.rows ?? [];
  if (compiled.rowInputOrder.length === 0 && rows.length > 0) throw new TypeError('Template has no row inputs');
  const rowDefinitions = compiled.template.batch?.rowInputs ?? {};
  for (const [rowIndex, row] of rows.entries()) {
    for (const name of compiled.rowInputOrder) {
      if (!(name in row)) throw new TypeError(`Missing row input ${name} in row ${rowIndex}`);
      encodeInput(writer, rowDefinitions[name]!, row[name]!);
    }
    const unknownRow = Object.keys(row).filter((name) => !compiled.rowInputOrder.includes(name));
    if (unknownRow.length > 0) throw new TypeError(`Unknown row inputs in row ${rowIndex}: ${unknownRow.join(', ')}`);
  }
  const bytes = writer.finish();
  if (bytes.length > MAX_INPUT_BYTES) throw new RangeError(`Encoded run inputs exceed ${MAX_INPUT_BYTES} bytes`);
  return bytes;
}

function encodeRunPayloadAndTrailer(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: RunInputOptions = {},
): { runFlags: number; runData: Uint8Array } {
  const inputs = encodeRunInputs(compiled, values, options);
  const pcs = options.postConditions;
  if (!pcs || pcs.length === 0) {
    return { runFlags: 0, runData: inputs };
  }
  const resolved = resolvePostConditions(pcs, compiled.fixedAccountOrder, options.runtimeAccountCount);
  const trailer = encodePostConditionTrailer(resolved, options.runtimeAccountCount);
  const runData = new Uint8Array(inputs.length + trailer.length);
  runData.set(inputs, 0);
  runData.set(trailer, inputs.length);
  return { runFlags: RUN_FLAG_HAS_TRAILER, runData };
}

export function encodeRun(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: RunInputOptions = {},
): Uint8Array {
  const { runFlags, runData } = encodeRunPayloadAndTrailer(compiled, values, options);
  return Uint8Array.of(INSTRUCTION_RUN, runFlags, ...runData);
}

export function encodeRunChecked(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: RunInputOptions & {
    expectedPayloadHash?: Uint8Array;
    requiredCapFlags?: number;
  } = {},
): Uint8Array {
  const expectedHash = options.expectedPayloadHash ?? compiled.hash;
  if (!(expectedHash instanceof Uint8Array) || expectedHash.length !== 32) {
    throw new TypeError('expectedPayloadHash must be 32 bytes');
  }
  const requiredCapFlags = (options.requiredCapFlags ?? 0) >>> 0;
  const { runFlags, runData } = encodeRunPayloadAndTrailer(compiled, values, options);
  const writer = new Writer();
  writer.u8(INSTRUCTION_RUN_CHECKED);
  writer.u8(runFlags);
  writer.raw(expectedHash);
  writer.u32(requiredCapFlags);
  writer.raw(runData);
  return writer.finish();
}

export function encodeRunInline(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: RunInputOptions = {},
): Uint8Array {
  if (compiled.bytes.length === 0 || compiled.bytes.length > MAX_INLINE_PAYLOAD_LENGTH) {
    throw new RangeError(
      `Inline program is ${compiled.bytes.length} bytes; must be 1 to ${MAX_INLINE_PAYLOAD_LENGTH}`,
    );
  }
  const { runFlags, runData } = encodeRunPayloadAndTrailer(compiled, values, options);
  const writer = new Writer();
  writer.u8(INSTRUCTION_RUN_INLINE);
  writer.u8(runFlags);
  writer.u16(compiled.bytes.length);
  writer.raw(compiled.bytes);
  writer.raw(runData);
  return writer.finish();
}

function collectRuntimeAccounts(input: {
  compiled: CompiledTemplate;
  accounts: Readonly<Record<string, AccountBinding>>;
  batchRows?: readonly Readonly<Record<string, AccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly AccountBinding[]>>;
  maxRuntimeAccounts: number;
}): { runtimeAccounts: InstructionAccountDescriptor[]; groupLengths: number[]; batchInputs: readonly Readonly<Record<string, RunInputValue>>[] } {
  const runtimeAccounts: InstructionAccountDescriptor[] = [];
  for (const name of input.compiled.fixedAccountOrder) {
    const binding = input.accounts[name];
    if (!binding) throw new TypeError(`Missing account binding: ${name}`);
    runtimeAccounts.push(bindingDescriptor(binding, input.compiled.template.accounts[name]!, name));
  }
  const unknownAccounts = Object.keys(input.accounts).filter(
    (name) => !input.compiled.fixedAccountOrder.includes(name),
  );
  if (unknownAccounts.length > 0) throw new TypeError(`Unknown account bindings: ${unknownAccounts.join(', ')}`);

  const rows = input.batchRows ?? [];
  if (!input.compiled.template.batch && rows.length > 0) throw new TypeError('Template has no batch range');
  if (rows.length > (input.compiled.template.batch?.maxIterations ?? 0)) {
    throw new RangeError('Batch row count exceeds the template maximum');
  }
  if (rows.length < (input.compiled.template.batch?.minIterations ?? 0)) {
    throw new RangeError('Batch row count is below the template minimum');
  }
  for (const [rowIndex, row] of rows.entries()) {
    for (const name of input.compiled.batchAccountOrder) {
      const binding = row[name];
      if (!binding) throw new TypeError(`Missing batch account ${name} in row ${rowIndex}`);
      runtimeAccounts.push(bindingDescriptor(binding, input.compiled.template.batch!.row[name]!, name));
    }
    const unknown = Object.keys(row).filter((name) => !input.compiled.batchAccountOrder.includes(name));
    if (unknown.length > 0) throw new TypeError(`Unknown batch accounts in row ${rowIndex}: ${unknown.join(', ')}`);
  }

  const batchInputs = input.batchInputs ?? [];
  if (input.compiled.rowInputOrder.length > 0 && batchInputs.length !== rows.length) {
    throw new TypeError(`Expected one batch input record per row (${rows.length}), got ${batchInputs.length}`);
  }
  if (input.compiled.rowInputOrder.length === 0 && batchInputs.length > 0) throw new TypeError('Template has no row inputs');

  const groups = input.accountGroups ?? {};
  const unknownGroups = Object.keys(groups).filter((name) => !input.compiled.accountGroupOrder.includes(name));
  if (unknownGroups.length > 0) throw new TypeError(`Unknown account groups: ${unknownGroups.join(', ')}`);
  const groupLengths: number[] = [];
  for (const name of input.compiled.accountGroupOrder) {
    const members = groups[name] ?? [];
    if (members.length > 0xff) throw new RangeError(`Account group ${name} has more than 255 members`);
    groupLengths.push(members.length);
    for (const member of members) {
      assertAddress(member.address, `account group ${name} member`);
      runtimeAccounts.push({ address: member.address.slice(), signer: false, writable: member.writable ?? false });
    }
  }
  if (runtimeAccounts.length > input.maxRuntimeAccounts) {
    throw new RangeError(`Run uses more than ${input.maxRuntimeAccounts} runtime account slots`);
  }
  return { runtimeAccounts, groupLengths, batchInputs };
}

export function buildRunInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  templateAddress: Uint8Array;
  inputs?: Readonly<Record<string, RunInputValue>>;
  accounts: Readonly<Record<string, AccountBinding>>;
  batchRows?: readonly Readonly<Record<string, AccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly AccountBinding[]>>;
  postConditions?: readonly PostCondition[];
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.templateAddress, 'template address');
  const { runtimeAccounts, groupLengths, batchInputs } = collectRuntimeAccounts({
    ...input,
    maxRuntimeAccounts: MAX_RUNTIME_ACCOUNTS - 1,
  });
  return {
    programAddress: input.programAddress.slice(),
    accounts: [{ address: input.templateAddress.slice(), signer: false, writable: false }, ...runtimeAccounts],
    data: encodeRun(input.compiled, input.inputs ?? {}, {
      rows: batchInputs,
      groupLengths,
      postConditions: input.postConditions,
      runtimeAccountCount: runtimeAccounts.length,
    }),
  };
}

export function buildRunCheckedInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  templateAddress: Uint8Array;
  expectedPayloadHash?: Uint8Array;
  requiredCapFlags?: number;
  inputs?: Readonly<Record<string, RunInputValue>>;
  accounts: Readonly<Record<string, AccountBinding>>;
  batchRows?: readonly Readonly<Record<string, AccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly AccountBinding[]>>;
  postConditions?: readonly PostCondition[];
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.templateAddress, 'template address');
  const { runtimeAccounts, groupLengths, batchInputs } = collectRuntimeAccounts({
    ...input,
    maxRuntimeAccounts: MAX_RUNTIME_ACCOUNTS - 1,
  });
  return {
    programAddress: input.programAddress.slice(),
    accounts: [{ address: input.templateAddress.slice(), signer: false, writable: false }, ...runtimeAccounts],
    data: encodeRunChecked(input.compiled, input.inputs ?? {}, {
      expectedPayloadHash: input.expectedPayloadHash,
      requiredCapFlags: input.requiredCapFlags,
      rows: batchInputs,
      groupLengths,
      postConditions: input.postConditions,
      runtimeAccountCount: runtimeAccounts.length,
    }),
  };
}

export function buildRunInlineInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  inputs?: Readonly<Record<string, RunInputValue>>;
  accounts: Readonly<Record<string, AccountBinding>>;
  batchRows?: readonly Readonly<Record<string, AccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly AccountBinding[]>>;
  postConditions?: readonly PostCondition[];
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  const { runtimeAccounts, groupLengths, batchInputs } = collectRuntimeAccounts({
    ...input,
    maxRuntimeAccounts: MAX_RUNTIME_ACCOUNTS,
  });
  return {
    programAddress: input.programAddress.slice(),
    accounts: runtimeAccounts,
    data: encodeRunInline(input.compiled, input.inputs ?? {}, {
      rows: batchInputs,
      groupLengths,
      postConditions: input.postConditions,
      runtimeAccountCount: runtimeAccounts.length,
    }),
  };
}

// ------------------------------------------------ Phase 2: PolicyVault & Grant Instructions (9..=13)

export interface CreateGrantDataInput {
  salt: number;
  grantId: number;
  /** Raw grant creation flags (`AUTO_CLOSE_ON_EXHAUST | PUBLIC_DELEGATE`). Merged with convenience booleans below. */
  flags?: number;
  autoCloseOnExhaust?: boolean;
  publicDelegate?: boolean;
  /** Inline `grant.state` byte length (`0..=128`). Defaults to `initialState?.length ?? 0`. */
  stateLength?: number;
  /** Optional initial state bytes (must be empty for zero-init, or exact `stateLength` bytes). */
  initialState?: Uint8Array;
  /** Max runs (`0` = unlimited; MUST be `> 0` if `autoCloseOnExhaust` is set). Default `0`. */
  maxRuns?: number;
  /** Unix timestamp expiry (`0` = no expiry; negative forbidden). Default `0n`. */
  expiryTs?: bigint | number;
  /** Earliest slot the grant can run (`0` = immediately ready). Default `0n`. */
  readySlot?: bigint | number;
  /** Delegate pubkey (`[0; 32]` iff `publicDelegate`). Defaults to 32 zero bytes when `publicDelegate` is true. */
  delegate?: Uint8Array;
  /** Raw bound params bytes (hashed with SHA-256). Mutually exclusive with `boundParamsHash`. */
  boundParams?: Uint8Array;
  /** Pre-computed 32-byte `SHA-256(bound_params)`. Defaults to `EMPTY_BOUND_PARAMS_HASH`. */
  boundParamsHash?: Uint8Array;
}

const I64_MAX_VALUE = (1n << 63n) - 1n;
const U64_MAX_VALUE = (1n << 64n) - 1n;

function isZero32(bytes: Uint8Array): boolean {
  return bytes.length === 32 && bytes.every((b) => b === 0);
}

/** Encodes `CreateGrant` (`disc = 9`): 1B disc + 90B header + optional `initialState`. */
export function encodeCreateGrant(input: CreateGrantDataInput): Uint8Array {
  validateU16(input.salt, 'Vault salt');
  validateU16(input.grantId, 'Grant ID');
  let flags = input.flags ?? 0;
  if (input.autoCloseOnExhaust) flags |= GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST;
  if (input.publicDelegate) flags |= GRANT_FLAG_PUBLIC_DELEGATE;
  if (!Number.isInteger(flags) || (flags & ~GRANT_CREATE_FLAGS_MASK) !== 0) {
    throw new RangeError(`Invalid CreateGrant flags: 0x${flags.toString(16)}`);
  }
  const autoClose = (flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) !== 0;
  const publicDelegate = (flags & GRANT_FLAG_PUBLIC_DELEGATE) !== 0;

  const initialState = input.initialState ?? new Uint8Array(0);
  const stateLength = input.stateLength ?? initialState.length;
  if (!Number.isInteger(stateLength) || stateLength < 0 || stateLength > MAX_GRANT_STATE_LENGTH) {
    throw new RangeError(`Grant state length must be 0 to ${MAX_GRANT_STATE_LENGTH}`);
  }
  if (initialState.length !== 0 && initialState.length !== stateLength) {
    throw new RangeError(
      `Grant initialState length (${initialState.length}) must be 0 or equal stateLength (${stateLength})`,
    );
  }

  const maxRuns = input.maxRuns ?? 0;
  if (!Number.isInteger(maxRuns) || maxRuns < 0 || maxRuns > 0xffff_ffff) {
    throw new RangeError('maxRuns must be a u32');
  }
  if (autoClose && maxRuns === 0) {
    throw new TypeError('AUTO_CLOSE_ON_EXHAUST requires maxRuns > 0');
  }

  const expiryTs = BigInt(input.expiryTs ?? 0n);
  if (expiryTs < 0n || expiryTs > I64_MAX_VALUE) {
    throw new RangeError('expiryTs must be a non-negative i64');
  }
  const readySlot = BigInt(input.readySlot ?? 0n);
  if (readySlot < 0n || readySlot > U64_MAX_VALUE) {
    throw new RangeError('readySlot must be a u64');
  }

  const delegate = input.delegate ?? (publicDelegate ? new Uint8Array(32) : undefined);
  if (!delegate) {
    throw new TypeError('delegate address is required unless publicDelegate is true');
  }
  assertAddress(delegate, 'delegate');
  if (publicDelegate !== isZero32(delegate)) {
    throw new TypeError('delegate must be all zeroes if and only if PUBLIC_DELEGATE is set');
  }

  if (input.boundParams !== undefined && input.boundParamsHash !== undefined) {
    throw new TypeError('Specify either boundParams or boundParamsHash, not both');
  }
  const boundParamsHash =
    input.boundParamsHash !== undefined
      ? input.boundParamsHash
      : input.boundParams !== undefined
        ? hashBoundParams(input.boundParams)
        : EMPTY_BOUND_PARAMS_HASH;
  assertAddress(boundParamsHash, 'boundParamsHash');

  const writer = new Writer();
  writer.u8(INSTRUCTION_CREATE_GRANT);
  writer.u16(input.salt);
  writer.u16(input.grantId);
  writer.u8(flags);
  writer.u8(stateLength);
  writer.u32(maxRuns);
  writer.bigint(expiryTs, 8);
  writer.bigint(readySlot, 8);
  writer.raw(delegate);
  writer.raw(boundParamsHash);
  if (initialState.length > 0) writer.raw(initialState);
  return writer.finish();
}

export function buildCreateGrantInstruction(
  input: CreateGrantDataInput & {
    programAddress: Uint8Array;
    ownerAddress: Uint8Array;
    /** Rent and fee payer (`signer, writable`). Defaults to `ownerAddress` (single-wallet UX). */
    payerAddress?: Uint8Array;
    ownerWritable?: boolean;
    templateAddress: Uint8Array;
    grantAddress: Uint8Array;
    feeConfigAddress: Uint8Array;
    feeTreasuryAddress?: Uint8Array;
  },
): InstructionDescriptor {
  const payerAddress = input.payerAddress ?? input.ownerAddress;
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.ownerAddress, 'owner address');
  assertAddress(payerAddress, 'payer address');
  assertAddress(input.templateAddress, 'template address');
  assertAddress(input.grantAddress, 'grant address');
  assertAddress(input.feeConfigAddress, 'fee config address');
  if (input.feeTreasuryAddress !== undefined) {
    assertAddress(input.feeTreasuryAddress, 'fee treasury address');
  }
  const accounts: InstructionAccountDescriptor[] = [
    { address: input.ownerAddress.slice(), signer: true, writable: input.ownerWritable ?? false },
    { address: payerAddress.slice(), signer: true, writable: true },
    { address: input.templateAddress.slice(), signer: false, writable: false },
    { address: input.grantAddress.slice(), signer: false, writable: true },
    { address: SYSTEM_PROGRAM_ADDRESS_BYTES.slice(), signer: false, writable: false },
    { address: input.feeConfigAddress.slice(), signer: false, writable: false },
  ];
  if (input.feeTreasuryAddress !== undefined) {
    accounts.push({ address: input.feeTreasuryAddress.slice(), signer: false, writable: true });
  }
  return {
    programAddress: input.programAddress.slice(),
    accounts,
    data: encodeCreateGrant(input),
  };
}

/** Encodes `RevokeGrant` (`disc = 10`, empty payload). */
export function encodeRevokeGrant(): Uint8Array {
  return Uint8Array.of(INSTRUCTION_REVOKE_GRANT);
}

export function buildRevokeGrantInstruction(input: {
  programAddress: Uint8Array;
  ownerAddress: Uint8Array;
  grantAddress: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.ownerAddress, 'owner address');
  assertAddress(input.grantAddress, 'grant address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.ownerAddress.slice(), signer: true, writable: false },
      { address: input.grantAddress.slice(), signer: false, writable: true },
    ],
    data: encodeRevokeGrant(),
  };
}

/** Encodes `CloseGrant` (`disc = 11`, empty payload). */
export function encodeCloseGrant(): Uint8Array {
  return Uint8Array.of(INSTRUCTION_CLOSE_GRANT);
}

export function buildCloseGrantInstruction(input: {
  programAddress: Uint8Array;
  authorityAddress: Uint8Array;
  grantAddress: Uint8Array;
  rentRecipientAddress: Uint8Array;
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.authorityAddress, 'authority address');
  assertAddress(input.grantAddress, 'grant address');
  assertAddress(input.rentRecipientAddress, 'rent recipient address');
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.authorityAddress.slice(), signer: true, writable: false },
      { address: input.grantAddress.slice(), signer: false, writable: true },
      { address: input.rentRecipientAddress.slice(), signer: false, writable: true },
    ],
    data: encodeCloseGrant(),
  };
}

/** Encodes `RunAsGrant` (`disc = 12`): `disc | run_flags:u8 | bound_params_len:u16 | bound_params | run_data`. */
export function encodeRunAsGrant(
  compiled: CompiledTemplate,
  values: Readonly<Record<string, RunInputValue>>,
  options: RunInputOptions & { boundParams?: Uint8Array } = {},
): Uint8Array {
  const boundParams = options.boundParams ?? new Uint8Array(0);
  if (boundParams.length > MAX_BOUND_PARAMS_BYTES) {
    throw new RangeError(`boundParams (${boundParams.length} B) exceed maximum ${MAX_BOUND_PARAMS_BYTES} bytes`);
  }
  const { runFlags, runData } = encodeRunPayloadAndTrailer(compiled, values, options);
  const writer = new Writer();
  writer.u8(INSTRUCTION_RUN_AS_GRANT);
  writer.u8(runFlags);
  writer.u16(boundParams.length);
  if (boundParams.length > 0) writer.raw(boundParams);
  writer.raw(runData);
  return writer.finish();
}

export function buildRunAsGrantInstruction(input: {
  compiled: CompiledTemplate;
  programAddress: Uint8Array;
  templateAddress: Uint8Array;
  grantAddress: Uint8Array;
  vaultAddress: Uint8Array;
  callerAddress: Uint8Array;
  /** Set `true` for `GRANT_FLAG_PUBLIC_DELEGATE` grants so `caller` need not sign (unless a runtime account requires it). */
  publicDelegate?: boolean;
  /** Optional explicit `caller` writability on prefix slot 3. Defaults to `false`. */
  callerWritable?: boolean;
  /** Optional explicit `vault_pda` writability on prefix slot 2 (auto-inferred from runtime accounts if omitted). */
  vaultWritable?: boolean;
  /**
   * Required when the grant has `GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST` set (`accounts[4] = rent_recipient(w)`).
   * Static across all runs of the grant.
   */
  rentRecipientAddress?: Uint8Array;
  /** Raw bound params matching `grant.bound_params_hash`. Defaults to empty (`0 B`). */
  boundParams?: Uint8Array;
  inputs?: Readonly<Record<string, RunInputValue>>;
  accounts: Readonly<Record<string, AccountBinding>>;
  batchRows?: readonly Readonly<Record<string, AccountBinding>>[];
  batchInputs?: readonly Readonly<Record<string, RunInputValue>>[];
  accountGroups?: Readonly<Record<string, readonly AccountBinding[]>>;
  postConditions?: readonly PostCondition[];
}): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.templateAddress, 'template address');
  assertAddress(input.grantAddress, 'grant address');
  assertAddress(input.vaultAddress, 'vault address');
  assertAddress(input.callerAddress, 'caller address');
  if (input.rentRecipientAddress !== undefined) {
    assertAddress(input.rentRecipientAddress, 'rent recipient address');
  }
  const prefixCount = input.rentRecipientAddress !== undefined ? 5 : 4;
  const { runtimeAccounts, groupLengths, batchInputs } = collectRuntimeAccounts({
    ...input,
    maxRuntimeAccounts: MAX_RUNTIME_ACCOUNTS - prefixCount,
  });
  const vaultWritable =
    input.vaultWritable ?? runtimeAccounts.some((acc) => equalBytes(acc.address, input.vaultAddress) && acc.writable);
  const prefix: InstructionAccountDescriptor[] = [
    { address: input.templateAddress.slice(), signer: false, writable: false },
    { address: input.grantAddress.slice(), signer: false, writable: true },
    { address: input.vaultAddress.slice(), signer: false, writable: vaultWritable },
    {
      address: input.callerAddress.slice(),
      signer: !(input.publicDelegate ?? false),
      writable: input.callerWritable ?? false,
    },
  ];
  if (input.rentRecipientAddress !== undefined) {
    prefix.push({ address: input.rentRecipientAddress.slice(), signer: false, writable: true });
  }
  return {
    programAddress: input.programAddress.slice(),
    accounts: [...prefix, ...runtimeAccounts],
    data: encodeRunAsGrant(input.compiled, input.inputs ?? {}, {
      boundParams: input.boundParams,
      rows: batchInputs,
      groupLengths,
      postConditions: input.postConditions,
      runtimeAccountCount: runtimeAccounts.length,
    }),
  };
}

export interface VaultOwnerInvokeDataInput {
  policyTemplate: Uint8Array;
  salt: number;
  vaultBump: number;
  /** Optional explicit CPI `writable` bitmask (`u64`); setting either mask enables `VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS`. */
  writableMask?: bigint;
  /** Optional explicit CPI `signer` bitmask (`u64`); setting either mask enables `VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS`. */
  signerMask?: bigint;
  /** Raw instruction data forwarded verbatim to `target_program` (`0..=4096 B`). */
  cpiData: Uint8Array;
}

/** Encodes `VaultOwnerInvoke` (`disc = 13`): 1B disc + 36B header + optional 16B masks + `cpi_data`. */
export function encodeVaultOwnerInvoke(input: VaultOwnerInvokeDataInput): Uint8Array {
  assertAddress(input.policyTemplate, 'policyTemplate');
  validateU16(input.salt, 'Vault salt');
  if (!Number.isInteger(input.vaultBump) || input.vaultBump < 0 || input.vaultBump > 0xff) {
    throw new RangeError('vaultBump must be a u8');
  }
  if (input.cpiData.length > MAX_CPI_DATA_LENGTH) {
    throw new RangeError(`VaultOwnerInvoke cpiData (${input.cpiData.length} B) exceeds ${MAX_CPI_DATA_LENGTH} bytes`);
  }
  const explicitMasks = input.writableMask !== undefined || input.signerMask !== undefined;
  const flags = explicitMasks ? VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS : 0;
  const writer = new Writer();
  writer.u8(INSTRUCTION_VAULT_OWNER_INVOKE);
  writer.raw(input.policyTemplate);
  writer.u16(input.salt);
  writer.u8(input.vaultBump);
  writer.u8(flags);
  if (explicitMasks) {
    const writableMask = input.writableMask ?? 0n;
    const signerMask = input.signerMask ?? 0n;
    if (writableMask < 0n || writableMask > U64_MAX_VALUE) throw new RangeError('writableMask must be a u64');
    if (signerMask < 0n || signerMask > U64_MAX_VALUE) throw new RangeError('signerMask must be a u64');
    writer.bigint(writableMask, 8);
    writer.bigint(signerMask, 8);
  }
  writer.raw(input.cpiData);
  return writer.finish();
}

export function buildVaultOwnerInvokeInstruction(
  input: VaultOwnerInvokeDataInput & {
    programAddress: Uint8Array;
    ownerAddress: Uint8Array;
    ownerWritable?: boolean;
    vaultAddress: Uint8Array;
    vaultWritable?: boolean;
    targetProgramAddress: Uint8Array;
    cpiAccounts: readonly InstructionAccountDescriptor[];
  },
): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.ownerAddress, 'owner address');
  assertAddress(input.vaultAddress, 'vault address');
  assertAddress(input.targetProgramAddress, 'target program address');
  if (input.cpiAccounts.length > MAX_RUNTIME_ACCOUNTS - 3) {
    throw new RangeError(`VaultOwnerInvoke accepts at most ${MAX_RUNTIME_ACCOUNTS - 3} CPI accounts`);
  }
  for (const [index, acc] of input.cpiAccounts.entries()) {
    assertAddress(acc.address, `cpiAccounts[${index}]`);
  }
  const vaultWritable =
    input.vaultWritable ?? input.cpiAccounts.some((acc) => equalBytes(acc.address, input.vaultAddress) && acc.writable);
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.ownerAddress.slice(), signer: true, writable: input.ownerWritable ?? false },
      { address: input.vaultAddress.slice(), signer: false, writable: vaultWritable },
      { address: input.targetProgramAddress.slice(), signer: false, writable: false },
      ...input.cpiAccounts.map((acc) => ({
        address: acc.address.slice(),
        signer: acc.signer,
        writable: acc.writable,
      })),
    ],
    data: encodeVaultOwnerInvoke(input),
  };
}

// ------------------------------------------------ Protocol Creation Fee Instructions (14..=15)

export interface InitFeeConfigDataInput {
  /** Raw flags (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY`). Merged with `freezeAuthority`. */
  flags?: number;
  /** Permanently freezes `FeeConfig` (`authority = [0; 32]`). Default `false`. */
  freezeAuthority?: boolean;
  /** Update authority (`[0; 32]` iff `freezeAuthority` is set). Defaults to 32 zero bytes when frozen. */
  authority?: Uint8Array;
  /** Non-zero 32-byte SOL fee recipient address. */
  treasury: Uint8Array;
  /** Template creation fee in lamports (`0..=100_000_000`). Defaults to `DEFAULT_TEMPLATE_FEE_LAMPORTS`. */
  templateFeeLamports?: bigint | number;
  /** Grant creation fee in lamports (`0..=20_000_000`). Defaults to `DEFAULT_GRANT_FEE_LAMPORTS`. */
  grantFeeLamports?: bigint | number;
}

export interface UpdateFeeConfigDataInput {
  /** Raw flags (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY`). Merged with `freezeAuthority`. */
  flags?: number;
  /** Permanently freezes `FeeConfig` (`newAuthority = [0; 32]`). Default `false`. */
  freezeAuthority?: boolean;
  /** New update authority (`[0; 32]` iff `freezeAuthority` is set). Defaults to 32 zero bytes when frozen. */
  newAuthority?: Uint8Array;
  /** New non-zero 32-byte SOL fee recipient address. */
  newTreasury: Uint8Array;
  /** New template creation fee in lamports (`0..=100_000_000`). */
  templateFeeLamports: bigint | number;
  /** New grant creation fee in lamports (`0..=20_000_000`). */
  grantFeeLamports: bigint | number;
}

function validateFeeLamports(value: bigint | number, max: bigint, label: string): bigint {
  if (typeof value === 'number' && !Number.isInteger(value)) {
    throw new RangeError(`${label} must be an integer`);
  }
  const big = BigInt(value);
  if (big < 0n || big > max) {
    throw new RangeError(`${label} (${big}) must be between 0 and ${max} lamports`);
  }
  return big;
}

function resolveFeeConfigData(input: {
  flags?: number;
  freezeAuthority?: boolean;
  authority?: Uint8Array;
  treasury: Uint8Array;
  templateFeeLamports: bigint | number;
  grantFeeLamports: bigint | number;
  authorityLabel: string;
  treasuryLabel: string;
}): {
  flags: number;
  frozen: boolean;
  authority: Uint8Array;
  treasury: Uint8Array;
  templateFeeLamports: bigint;
  grantFeeLamports: bigint;
} {
  let flags = input.flags ?? 0;
  if (input.freezeAuthority) flags |= FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
  if (!Number.isInteger(flags) || (flags & ~FEE_UPDATE_FLAGS_MASK) !== 0) {
    throw new RangeError(`Invalid FeeConfig flags: 0x${flags.toString(16)}`);
  }
  const frozen = (flags & FEE_UPDATE_FLAG_FREEZE_AUTHORITY) !== 0;

  const authority = input.authority ?? (frozen ? new Uint8Array(32) : undefined);
  if (!authority) {
    throw new TypeError(`${input.authorityLabel} is required unless freezeAuthority is true`);
  }
  assertAddress(authority, input.authorityLabel);
  if (frozen !== isZero32(authority)) {
    throw new TypeError(
      `${input.authorityLabel} must be all zeroes if and only if FEE_UPDATE_FLAG_FREEZE_AUTHORITY is set`,
    );
  }

  assertAddress(input.treasury, input.treasuryLabel);
  if (isZero32(input.treasury)) {
    throw new TypeError(`${input.treasuryLabel} cannot be the zero address`);
  }

  const templateFeeLamports = validateFeeLamports(
    input.templateFeeLamports,
    MAX_TEMPLATE_FEE_LAMPORTS,
    'templateFeeLamports',
  );
  const grantFeeLamports = validateFeeLamports(
    input.grantFeeLamports,
    MAX_GRANT_FEE_LAMPORTS,
    'grantFeeLamports',
  );

  return { flags, frozen, authority, treasury: input.treasury, templateFeeLamports, grantFeeLamports };
}

function encodeFeeConfigWire(
  discriminator: typeof INSTRUCTION_INIT_FEE_CONFIG | typeof INSTRUCTION_UPDATE_FEE_CONFIG,
  resolved: ReturnType<typeof resolveFeeConfigData>,
): Uint8Array {
  const writer = new Writer();
  writer.u8(discriminator);
  writer.u8(resolved.flags);
  writer.raw(resolved.authority);
  writer.raw(resolved.treasury);
  writer.bigint(resolved.templateFeeLamports, 8);
  writer.bigint(resolved.grantFeeLamports, 8);
  return writer.finish();
}

function assertFeeConfigAccountConstraints(
  resolved: ReturnType<typeof resolveFeeConfigData>,
  feeConfigAddress: Uint8Array,
  programAddress: Uint8Array,
): void {
  if (equalBytes(resolved.treasury, feeConfigAddress) || equalBytes(resolved.treasury, programAddress)) {
    throw new TypeError('FeeConfig treasury cannot equal feeConfigAddress or programAddress');
  }
  if (!resolved.frozen && (equalBytes(resolved.authority, feeConfigAddress) || equalBytes(resolved.authority, programAddress))) {
    throw new TypeError('FeeConfig authority cannot equal feeConfigAddress or programAddress');
  }
}

/** Encodes `InitFeeConfig` (`disc = 14`, exact 82 bytes). */
export function encodeInitFeeConfig(input: InitFeeConfigDataInput): Uint8Array {
  const resolved = resolveFeeConfigData({
    flags: input.flags,
    freezeAuthority: input.freezeAuthority,
    authority: input.authority,
    treasury: input.treasury,
    templateFeeLamports: input.templateFeeLamports ?? DEFAULT_TEMPLATE_FEE_LAMPORTS,
    grantFeeLamports: input.grantFeeLamports ?? DEFAULT_GRANT_FEE_LAMPORTS,
    authorityLabel: 'authority',
    treasuryLabel: 'treasury',
  });
  return encodeFeeConfigWire(INSTRUCTION_INIT_FEE_CONFIG, resolved);
}

/** Encodes `UpdateFeeConfig` (`disc = 15`, exact 82 bytes). */
export function encodeUpdateFeeConfig(input: UpdateFeeConfigDataInput): Uint8Array {
  const resolved = resolveFeeConfigData({
    flags: input.flags,
    freezeAuthority: input.freezeAuthority,
    authority: input.newAuthority,
    treasury: input.newTreasury,
    templateFeeLamports: input.templateFeeLamports,
    grantFeeLamports: input.grantFeeLamports,
    authorityLabel: 'newAuthority',
    treasuryLabel: 'newTreasury',
  });
  return encodeFeeConfigWire(INSTRUCTION_UPDATE_FEE_CONFIG, resolved);
}

export function buildInitFeeConfigInstruction(
  input: InitFeeConfigDataInput & {
    programAddress: Uint8Array;
    upgradeAuthorityAddress: Uint8Array;
    /** Defaults to `true` when `upgradeAuthorityAddress` equals `payerAddress`, else `false`. */
    upgradeAuthorityWritable?: boolean;
    /** Rent payer (`signer, writable`). Defaults to `upgradeAuthorityAddress`. */
    payerAddress?: Uint8Array;
    programDataAddress: Uint8Array;
    feeConfigAddress: Uint8Array;
  },
): InstructionDescriptor {
  const payerAddress = input.payerAddress ?? input.upgradeAuthorityAddress;
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.upgradeAuthorityAddress, 'upgrade authority address');
  assertAddress(payerAddress, 'payer address');
  assertAddress(input.programDataAddress, 'program data address');
  assertAddress(input.feeConfigAddress, 'fee config address');
  if (equalBytes(input.feeConfigAddress, payerAddress)) {
    throw new TypeError('feeConfigAddress cannot equal payerAddress');
  }
  const resolved = resolveFeeConfigData({
    flags: input.flags,
    freezeAuthority: input.freezeAuthority,
    authority: input.authority,
    treasury: input.treasury,
    templateFeeLamports: input.templateFeeLamports ?? DEFAULT_TEMPLATE_FEE_LAMPORTS,
    grantFeeLamports: input.grantFeeLamports ?? DEFAULT_GRANT_FEE_LAMPORTS,
    authorityLabel: 'authority',
    treasuryLabel: 'treasury',
  });
  assertFeeConfigAccountConstraints(resolved, input.feeConfigAddress, input.programAddress);
  const upgradeAuthorityWritable =
    input.upgradeAuthorityWritable ?? equalBytes(input.upgradeAuthorityAddress, payerAddress);
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.upgradeAuthorityAddress.slice(), signer: true, writable: upgradeAuthorityWritable },
      { address: payerAddress.slice(), signer: true, writable: true },
      { address: input.programDataAddress.slice(), signer: false, writable: false },
      { address: input.feeConfigAddress.slice(), signer: false, writable: true },
      { address: SYSTEM_PROGRAM_ADDRESS_BYTES.slice(), signer: false, writable: false },
    ],
    data: encodeFeeConfigWire(INSTRUCTION_INIT_FEE_CONFIG, resolved),
  };
}

export function buildUpdateFeeConfigInstruction(
  input: UpdateFeeConfigDataInput & {
    programAddress: Uint8Array;
    authorityAddress: Uint8Array;
    authorityWritable?: boolean;
    feeConfigAddress: Uint8Array;
  },
): InstructionDescriptor {
  assertAddress(input.programAddress, 'program address');
  assertAddress(input.authorityAddress, 'authority address');
  assertAddress(input.feeConfigAddress, 'fee config address');
  const resolved = resolveFeeConfigData({
    flags: input.flags,
    freezeAuthority: input.freezeAuthority,
    authority: input.newAuthority,
    treasury: input.newTreasury,
    templateFeeLamports: input.templateFeeLamports,
    grantFeeLamports: input.grantFeeLamports,
    authorityLabel: 'newAuthority',
    treasuryLabel: 'newTreasury',
  });
  assertFeeConfigAccountConstraints(resolved, input.feeConfigAddress, input.programAddress);
  return {
    programAddress: input.programAddress.slice(),
    accounts: [
      { address: input.authorityAddress.slice(), signer: true, writable: input.authorityWritable ?? false },
      { address: input.feeConfigAddress.slice(), signer: false, writable: true },
    ],
    data: encodeFeeConfigWire(INSTRUCTION_UPDATE_FEE_CONFIG, resolved),
  };
}

/** Decodes a 128-byte `TemplateAccountHeader` v3 (80B base header + 48B `CapabilityManifest`) and payload. */
export function decodeTemplateAccount(data: Uint8Array): DecodedTemplateAccount {
  if (data.length < TEMPLATE_ACCOUNT_HEADER_LENGTH) throw new RangeError('Template account is truncated');
  const reader = new Reader(data);
  if (reader.u8() !== TEMPLATE_ACCOUNT_DISCRIMINATOR) throw new TypeError('Invalid template account discriminator');
  if (reader.u8() !== TEMPLATE_ACCOUNT_VERSION) throw new TypeError('Unsupported template account version');
  const state = reader.u8();
  if (state !== TEMPLATE_STATE_UPLOADING && state !== TEMPLATE_STATE_FINALIZED) {
    throw new TypeError('Invalid template account state');
  }
  const bump = reader.u8();
  const flags = reader.u8();
  if ((flags & ~TEMPLATE_FLAGS_MASK) !== 0) throw new TypeError('Invalid template account flags');
  if (reader.u8() !== 0) throw new TypeError('Invalid template account reserved bytes');
  const templateId = reader.u16();
  const creator = reader.bytes(32);
  const payloadLength = reader.u32();
  const writtenLength = reader.u32();
  const payloadHash = reader.bytes(32);

  // 48-byte CapabilityManifest at bytes 80..128.
  const capFlags = reader.u32();
  if ((capFlags & ~CAP_FLAGS_MASK) !== 0) throw new TypeError('Invalid capability manifest flags');
  const immutable = (flags & TEMPLATE_FLAG_IMMUTABLE) !== 0;
  if (state === TEMPLATE_STATE_FINALIZED && ((capFlags & capabilityFlag.immutable) !== 0) !== immutable) {
    throw new TypeError('Template immutable flag does not match CapabilityManifest');
  }
  const worstCaseVmCu = reader.u32();
  const maxExpandedCpis = reader.u8();
  const maxCpiAccounts = reader.u8();
  const maxSignerSlots = reader.u8();
  const maxWritableSlots = reader.u8();
  const pinnedCalleeCount = reader.u8();
  if (reader.u8() !== 0) throw new TypeError('Invalid capability manifest reserved byte');
  const maxCpiDataLen = reader.u16();
  const calleeSetHash = reader.bytes(32);

  const payload = reader.bytes(reader.remaining);
  if (payloadLength === 0 || payloadLength > MAX_TEMPLATE_PAYLOAD_LENGTH || payload.length !== payloadLength) {
    throw new RangeError('Invalid template payload length');
  }
  if (writtenLength > payloadLength || (state === TEMPLATE_STATE_FINALIZED && writtenLength !== payloadLength)) {
    throw new RangeError('Invalid template written length');
  }
  return {
    version: 3,
    state,
    bump,
    flags,
    immutable: (flags & TEMPLATE_FLAG_IMMUTABLE) !== 0,
    templateId,
    creator,
    payloadLength,
    writtenLength,
    payloadHash,
    manifest: {
      capFlags,
      worstCaseVmCu,
      maxExpandedCpis,
      maxCpiAccounts,
      maxSignerSlots,
      maxWritableSlots,
      pinnedCalleeCount,
      maxCpiDataLen,
      calleeSetHash,
    },
    payload,
  };
}

function bindingDescriptor(
  binding: AccountBinding,
  constraint: AccountConstraint,
  name: string,
): InstructionAccountDescriptor {
  assertAddress(binding.address, `account ${name}`);
  if (constraint.address && !equalBytes(binding.address, constraint.address)) {
    throw new TypeError(`Account ${name} does not match its fixed address`);
  }
  return {
    address: binding.address.slice(),
    signer: constraint.signer,
    writable: constraint.dynamicWritable ? (binding.writable ?? false) : constraint.writable,
  };
}

function encodeInput(writer: Writer, definition: InputDefinition, value: RunInputValue): void {
  if (definition.type === 'bool') {
    if (typeof value !== 'boolean') throw new TypeError('Expected bool input');
    writer.u8(value ? 1 : 0);
    return;
  }
  if (definition.type === 'pubkey') {
    if (!(value instanceof Uint8Array) || value.length !== 32) throw new TypeError('Expected pubkey input');
    writer.raw(value);
    return;
  }
  if (definition.type === 'bytes') {
    if (!(value instanceof Uint8Array) || value.length > definition.maxLength) {
      throw new TypeError(`Expected at most ${definition.maxLength} input bytes`);
    }
    writer.u16(value.length);
    writer.raw(value);
    return;
  }
  if (typeof value !== 'bigint' && typeof value !== 'number') throw new TypeError(`Expected ${definition.type} input`);
  const bigint = BigInt(value);
  const specs = {
    u8: [0n, 0xffn, 1],
    u16: [0n, 0xffffn, 2],
    u32: [0n, 0xffff_ffffn, 4],
    i32: [-0x8000_0000n, 0x7fff_ffffn, 4],
    u64: [0n, (1n << 64n) - 1n, 8],
    i64: [-(1n << 63n), (1n << 63n) - 1n, 8],
    u128: [0n, (1n << 128n) - 1n, 16],
  } as const;
  const [minimum, maximum, width] = specs[definition.type];
  if (bigint < minimum || bigint > maximum) throw new RangeError(`Input is outside ${definition.type} range`);
  writer.bigint(bigint, width);
}

function validateTemplateId(templateId: number): void {
  validateU16(templateId, 'Template ID');
}

function validateU16(value: number, label: string): void {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff) {
    throw new RangeError(`${label} must be an unsigned 16-bit integer`);
  }
}

function assertAddress(value: Uint8Array, label: string): void {
  if (!(value instanceof Uint8Array) || value.length !== 32) throw new TypeError(`${label} must contain 32 bytes`);
}

function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  return left.length === right.length && left.every((byte, index) => byte === right[index]);
}

class Writer {
  readonly output: number[] = [];
  u8(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xff) throw new RangeError('Expected u8');
    this.output.push(value);
  }
  u16(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xffff) throw new RangeError('Expected u16');
    this.output.push(value & 0xff, (value >>> 8) & 0xff);
  }
  u32(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) throw new RangeError('Expected u32');
    this.output.push(value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, (value >>> 24) & 0xff);
  }
  bigint(value: bigint, byteLength: number): void {
    const encoded = BigInt.asUintN(byteLength * 8, value);
    for (let index = 0; index < byteLength; index += 1) {
      this.u8(Number((encoded >> BigInt(index * 8)) & 0xffn));
    }
  }
  raw(bytes: Uint8Array): void {
    this.output.push(...bytes);
  }
  finish(): Uint8Array {
    return Uint8Array.from(this.output);
  }
}

class Reader {
  offset = 0;
  constructor(readonly input: Uint8Array) {}
  get remaining(): number {
    return this.input.length - this.offset;
  }
  u8(): number {
    return this.bytes(1)[0]!;
  }
  u16(): number {
    const bytes = this.bytes(2);
    return bytes[0]! | (bytes[1]! << 8);
  }
  u32(): number {
    const bytes = this.bytes(4);
    return (bytes[0]! | (bytes[1]! << 8) | (bytes[2]! << 16) | (bytes[3]! << 24)) >>> 0;
  }
  bytes(length: number): Uint8Array {
    const end = this.offset + length;
    if (end > this.input.length) throw new RangeError('Input is truncated');
    const value = this.input.slice(this.offset, end);
    this.offset = end;
    return value;
  }
}
