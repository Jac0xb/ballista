import type { CompiledTemplate } from './compiler.js';
import { SYSTEM_PROGRAM_ADDRESS_BYTES } from './helpers.js';
import type { AccountConstraint, InputDefinition } from './schema.js';
import {
  encodePostConditionTrailer,
  resolvePostConditions,
  type PostCondition,
} from './trailer.js';
import {
  MAX_INLINE_PAYLOAD_LENGTH,
  MAX_INPUT_BYTES,
  MAX_RUNTIME_ACCOUNTS,
  MAX_TEMPLATE_PAYLOAD_LENGTH,
  RUN_FLAG_HAS_TRAILER,
  TEMPLATE_ACCOUNT_DISCRIMINATOR,
  TEMPLATE_ACCOUNT_HEADER_LENGTH,
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_FLAG_IMMUTABLE,
  TEMPLATE_FLAGS_MASK,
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
  options: { maxInstructionDataBytes?: number; immutable?: boolean } = {},
): TemplateUploadPlan {
  validateTemplateId(templateId);
  const immutable = options.immutable ?? false;
  const maxInstructionDataBytes = options.maxInstructionDataBytes ?? 3_500;
  if (maxInstructionDataBytes < 64) throw new RangeError('Instruction data limit is too small');
  const oneShot = encodeCreateTemplate(compiled, templateId, { immutable });
  if (oneShot.length <= maxInstructionDataBytes) {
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
  if (!Number.isInteger(templateId) || templateId < 0 || templateId > 0xffff) {
    throw new RangeError('Template ID must be an unsigned 16-bit integer');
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
