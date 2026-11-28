/**
 * Byte-exact `BVM2` wire format (§4): the 48-byte `ProgramHeader` with precomputed `u16` section
 * offsets, the 10 contiguous sections, `B4`/`R3` word packing, plus the 128-byte
 * `TemplateAccountHeader` v3 (80-byte base header + 48-byte `CapabilityManifest`).
 */

import {
  ACCOUNT_CONSTRAINT_LEN,
  CAPABILITY_MANIFEST_LEN,
  CODE_WORD_LEN,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  CONST_U64_LEN,
  CPI_ACCOUNT_RECORD_LEN,
  CPI_DESCRIPTOR_LEN,
  DATA_SEGMENT_LEN,
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
  FEE_CONFIG_ACCOUNT_LENGTH,
  FEE_CONFIG_ACCOUNT_VERSION,
  FEE_CONFIG_FLAGS_MASK,
  GRANT_ACCOUNT_DISCRIMINATOR,
  GRANT_ACCOUNT_HEADER_LEN,
  GRANT_ACCOUNT_VERSION,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  GRANT_FLAGS_MASK,
  INPUT_DESCRIPTOR_LEN,
  ITERATION_ACCOUNT_BIT,
  ALU_FLAG_IMM_RHS,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_GRANT_STATE_LEN,
  MAX_TEMPLATE_FEE_LAMPORTS,
  MAX_TEMPLATE_PAYLOAD_LEN,
  NO_INDEX,
  OP_ACCOUNT_META,
  OP_ALU_128,
  OP_ALU_64,
  OP_BREAK_IF,
  OP_BYTES_LEN,
  OP_CAPTURE_RETURN_DATA,
  OP_CLOCK,
  OP_CMP_128,
  OP_CMP_64,
  OP_CONST,
  OP_CREATE_PDA,
  OP_DERIVE_PDA,
  OP_DUTCH_BOUNTY,
  OP_ELSE,
  OP_EMIT,
  OP_ENDIF,
  OP_EQ_FIXED,
  OP_FOREACH,
  OP_GUARD_SIGNER_GROUP,
  OP_IF,
  OP_INVOKE,
  OP_INVOKE_VAULT_SIGNED,
  OP_IX_META,
  OP_IX_READ,
  OP_LOAD_INPUT,
  OP_MOVE,
  OP_MUL_DIV,
  OP_POW10,
  OP_READ_ACCOUNT,
  OP_READ_BOUND_PARAM,
  OP_READ_BYTES,
  OP_READ_GRANT_STATE,
  OP_REPEAT,
  OP_REQUIRE,
  OP_REVALIDATE_ACCOUNT,
  OP_SELECT,
  OP_SET_RETURN_DATA,
  OP_SHA256,
  OP_SIGNED_DELTA,
  OP_SLICE_BYTES,
  OP_VERIFY_MERKLE,
  OP_WRITE_GRANT_STATE,
  PROGRAM_FLAGS_MASK,
  PROGRAM_HEADER_LEN,
  PUBKEY_RECORD_LEN,
  TEMPLATE_ACCOUNT_DISCRIMINATOR,
  TEMPLATE_ACCOUNT_HEADER_LEN,
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_FLAGS_MASK,
  TEMPLATE_PROGRAM_MAGIC,
  TEMPLATE_PROGRAM_VERSION,
  TEMPLATE_STATE_FINALIZED,
  TEMPLATE_STATE_UPLOADING,
  TEMPLATE_BASE_HEADER_LEN,
  type VerifierErrorName,
  VERIFIER_ERROR_BASE,
  VERIFIER_ERROR_NAMES,
} from './constants.js';
import { sha256 } from './crypto.js';

/** A typed `TemplateError` mirror carrying the verifier error name and optional context. */
export class Bvm2Error extends Error {
  readonly code: number;
  constructor(
    readonly errorName: VerifierErrorName,
    readonly context?: number,
    detail?: string,
  ) {
    super(`${errorName}${context !== undefined ? `(${context})` : ''}${detail ? `: ${detail}` : ''}`);
    this.name = 'Bvm2Error';
    this.code = VERIFIER_ERROR_BASE + VERIFIER_ERROR_NAMES.indexOf(errorName);
  }
}

// --- Word packing ---------------------------------------------------------------------------------

export function packB4(b0: number, b1: number, b2: number, b3: number): number {
  return ((b0 & 0xff) | ((b1 & 0xff) << 8) | ((b2 & 0xff) << 16) | ((b3 & 0xff) << 24)) >>> 0;
}

export function unpackB4(word: number): [number, number, number, number] {
  return [word & 0xff, (word >>> 8) & 0xff, (word >>> 16) & 0xff, (word >>> 24) & 0xff];
}

export function packR3(op: number, dst: number, a: number, b: number, sub: number): number {
  if ((dst & ~0x3f) !== 0 || (a & ~0x3f) !== 0 || (b & ~0x3f) !== 0 || (sub & ~0x3f) !== 0) {
    throw new RangeError(`R3 operand out of 6-bit range: dst=${dst} a=${a} b=${b} sub=${sub}`);
  }
  return ((op & 0xff) | (dst << 8) | (a << 14) | (b << 20) | (sub << 26)) >>> 0;
}

export interface R3Fields {
  op: number;
  dst: number;
  a: number;
  b: number;
  sub: number;
}

export function unpackR3(word: number): R3Fields {
  return {
    op: word & 0xff,
    dst: (word >>> 8) & 0x3f,
    a: (word >>> 14) & 0x3f,
    b: (word >>> 20) & 0x3f,
    sub: (word >>> 26) & 0x3f,
  };
}

/** Packs two little-endian `u16` halves into one word (`[lo:u16, hi:u16]`). */
export function packU16Pair(lo: number, hi: number): number {
  return ((lo & 0xffff) | ((hi & 0xffff) << 16)) >>> 0;
}

/** Pure `match` instruction word length (`1`, `2`, `3`) mirroring `kernel::instruction_word_len`. */
export function instructionWordLen(w0: number): number | undefined {
  const op = w0 & 0xff;
  switch (op) {
    case OP_LOAD_INPUT:
    case OP_MOVE:
    case OP_POW10:
    case OP_SIGNED_DELTA:
    case OP_EQ_FIXED:
    case OP_REQUIRE:
    case OP_IF:
    case OP_ELSE:
    case OP_ENDIF:
    case OP_FOREACH:
    case OP_BREAK_IF:
    case OP_ACCOUNT_META:
    case OP_REVALIDATE_ACCOUNT:
    case OP_BYTES_LEN:
    case OP_CAPTURE_RETURN_DATA:
    case OP_CLOCK:
    case OP_INVOKE:
    case OP_INVOKE_VAULT_SIGNED:
      return 1;
    case OP_CONST: {
      const kind = (w0 >>> 8) & 0xff;
      if (kind === CONST_BOOL || kind === CONST_U64 || kind === CONST_I64 || kind === CONST_PUBKEY) return 1;
      if (kind === CONST_U128 || kind === CONST_I128 || kind === CONST_BYTES) return 2;
      return undefined;
    }
    case OP_ALU_64:
    case OP_ALU_128:
    case OP_CMP_64:
    case OP_CMP_128:
      return (((w0 >>> 26) & 0x3f) & ALU_FLAG_IMM_RHS) !== 0 ? 2 : 1;
    case OP_MUL_DIV:
    case OP_SELECT:
    case OP_REPEAT:
    case OP_READ_ACCOUNT:
    case OP_READ_BYTES:
    case OP_SLICE_BYTES:
    case OP_SHA256:
    case OP_VERIFY_MERKLE:
    case OP_DERIVE_PDA:
    case OP_CREATE_PDA:
    case OP_IX_META:
    case OP_IX_READ:
    case OP_EMIT:
    case OP_SET_RETURN_DATA:
    case OP_READ_BOUND_PARAM:
    case OP_READ_GRANT_STATE:
    case OP_WRITE_GRANT_STATE:
    case OP_DUTCH_BOUNTY:
      return 2;
    case OP_GUARD_SIGNER_GROUP:
      return 3;
    default:
      return undefined;
  }
}

// --- Section records ------------------------------------------------------------------------------

export interface AccountConstraint {
  flags: number;
  addressIndex: number;
  ownerAIndex: number;
  ownerBIndex: number;
  minDataLen: number;
  discOffset: number;
  discBlobOffset: number;
  discLen: number;
}

export interface InputDescriptor {
  inputType: number;
  maxLen: number;
}

export interface CpiDescriptor {
  programAccount: number;
  accountGroup: number;
  accountStart: number;
  accountLen: number;
  segmentLen: number;
  segmentStart: number;
  maxDataLen: number;
}

export interface CpiAccountRecord {
  account: number;
  flags: number;
}

export interface DataSegment {
  kind: number;
  register: number;
  offset: number;
  len: number;
}

/** A logical `BVM2` program definition (input to `encodeProgram`). */
export interface ProgramDef {
  flags: number;
  fixedAccountCount: number;
  batchStride: number;
  batchMinIterations: number;
  batchMaxIterations: number;
  fixedInputCount: number;
  rowInputCount: number;
  accountGroupCount: number;
  regsW64: number;
  regsW128: number;
  regsPk: number;
  regsBytes: number;
  carryLimitW64: number;
  carryLimitW128: number;
  carryLimitPk: number;
  carryLimitBytes: number;
  /** `fixedAccountCount + batchStride` constraints (fixed first, then row). */
  accounts: AccountConstraint[];
  /** `fixedInputCount + rowInputCount` descriptors (fixed first, then row). */
  inputs: InputDescriptor[];
  constsU64: bigint[];
  /** Little-endian `u32` code words. */
  code: number[];
  cpis: CpiDescriptor[];
  cpiAccounts: CpiAccountRecord[];
  segments: DataSegment[];
  pubkeys: Uint8Array[];
  blob: Uint8Array;
}

export interface ProgramHeader {
  magic: Uint8Array;
  version: number;
  flags: number;
  fixedAccountCount: number;
  batchStride: number;
  batchMinIterations: number;
  batchMaxIterations: number;
  fixedInputCount: number;
  rowInputCount: number;
  accountGroupCount: number;
  regsW64: number;
  regsW128: number;
  regsPk: number;
  regsBytes: number;
  carryLimitW64: number;
  carryLimitW128: number;
  carryLimitPk: number;
  carryLimitBytes: number;
  constU64Count: number;
  cpiCount: number;
  pubkeyCount: number;
  codeWordCount: number;
  cpiAccountCount: number;
  dataSegmentCount: number;
  blobLen: number;
  offInputs: number;
  offConsts: number;
  offCode: number;
  offCpis: number;
  offCpiAccounts: number;
  offSegments: number;
  offPubkeys: number;
  offBlob: number;
}

export interface ParsedInstruction {
  pc: number;
  op: number;
  words: number[];
}

export interface ParsedProgram {
  bytes: Uint8Array;
  header: ProgramHeader;
  accounts: AccountConstraint[];
  inputs: InputDescriptor[];
  constsU64: bigint[];
  code: Uint32Array;
  /** Linear decode of `code` (best effort; invalid trailing words stop decoding). */
  instructions: ParsedInstruction[];
  cpis: CpiDescriptor[];
  cpiAccounts: CpiAccountRecord[];
  segments: DataSegment[];
  pubkeys: Uint8Array[];
  blob: Uint8Array;
  /** Reserved-byte violations recorded during parsing (enforced by `verify`). */
  reservedViolations: { section: 'account' | 'input' | 'cpi'; index: number }[];
}

export interface SectionLayout {
  header: number;
  accounts: number;
  inputs: number;
  consts: number;
  code: number;
  cpis: number;
  cpiAccounts: number;
  segments: number;
  pubkeys: number;
  blob: number;
  total: number;
}

export function computeSectionOffsets(counts: {
  accountCount: number;
  inputCount: number;
  constCount: number;
  codeWords: number;
  cpiCount: number;
  cpiAccountCount: number;
  segmentCount: number;
  pubkeyCount: number;
  blobLen: number;
}): {
  offInputs: number;
  offConsts: number;
  offCode: number;
  offCpis: number;
  offCpiAccounts: number;
  offSegments: number;
  offPubkeys: number;
  offBlob: number;
  total: number;
} {
  const offInputs = PROGRAM_HEADER_LEN + ACCOUNT_CONSTRAINT_LEN * counts.accountCount;
  const offConsts = offInputs + INPUT_DESCRIPTOR_LEN * counts.inputCount;
  const offCode = offConsts + CONST_U64_LEN * counts.constCount;
  const offCpis = offCode + CODE_WORD_LEN * counts.codeWords;
  const offCpiAccounts = offCpis + CPI_DESCRIPTOR_LEN * counts.cpiCount;
  const offSegments = offCpiAccounts + CPI_ACCOUNT_RECORD_LEN * counts.cpiAccountCount;
  const offPubkeys = offSegments + DATA_SEGMENT_LEN * counts.segmentCount;
  const offBlob = offPubkeys + PUBKEY_RECORD_LEN * counts.pubkeyCount;
  return { offInputs, offConsts, offCode, offCpis, offCpiAccounts, offSegments, offPubkeys, offBlob, total: offBlob + counts.blobLen };
}

/** Byte-size breakdown of each of the 10 sections. */
export function sectionLayout(header: ProgramHeader): SectionLayout {
  return {
    header: PROGRAM_HEADER_LEN,
    accounts: header.offInputs - PROGRAM_HEADER_LEN,
    inputs: header.offConsts - header.offInputs,
    consts: header.offCode - header.offConsts,
    code: header.offCpis - header.offCode,
    cpis: header.offCpiAccounts - header.offCpis,
    cpiAccounts: header.offSegments - header.offCpiAccounts,
    segments: header.offPubkeys - header.offSegments,
    pubkeys: header.offBlob - header.offPubkeys,
    blob: header.blobLen,
    total: header.offBlob + header.blobLen,
  };
}

function u8(v: number, what: string): number {
  if (!Number.isInteger(v) || v < 0 || v > 0xff) throw new RangeError(`${what} must be a u8 (got ${v})`);
  return v;
}

function u16(v: number, what: string): number {
  if (!Number.isInteger(v) || v < 0 || v > 0xffff) throw new RangeError(`${what} must be a u16 (got ${v})`);
  return v;
}

/** Encodes a `ProgramDef` into byte-exact `BVM2` with precomputed section offsets. */
export function encodeProgram(def: ProgramDef): Uint8Array {
  const accountCount = def.fixedAccountCount + def.batchStride;
  if (def.accounts.length !== accountCount) {
    throw new RangeError(`Expected ${accountCount} account constraints, got ${def.accounts.length}`);
  }
  const inputCount = def.fixedInputCount + def.rowInputCount;
  if (def.inputs.length !== inputCount) {
    throw new RangeError(`Expected ${inputCount} input descriptors, got ${def.inputs.length}`);
  }
  const offs = computeSectionOffsets({
    accountCount,
    inputCount,
    constCount: def.constsU64.length,
    codeWords: def.code.length,
    cpiCount: def.cpis.length,
    cpiAccountCount: def.cpiAccounts.length,
    segmentCount: def.segments.length,
    pubkeyCount: def.pubkeys.length,
    blobLen: def.blob.length,
  });
  const out = new Uint8Array(offs.total);
  const view = new DataView(out.buffer);
  out.set(TEMPLATE_PROGRAM_MAGIC, 0);
  out[4] = TEMPLATE_PROGRAM_VERSION;
  out[5] = u8(def.flags, 'flags');
  out[6] = u8(def.fixedAccountCount, 'fixed_account_count');
  out[7] = u8(def.batchStride, 'batch_stride');
  out[8] = u8(def.batchMinIterations, 'batch_min_iterations');
  out[9] = u8(def.batchMaxIterations, 'batch_max_iterations');
  out[10] = u8(def.fixedInputCount, 'fixed_input_count');
  out[11] = u8(def.rowInputCount, 'row_input_count');
  out[12] = u8(def.accountGroupCount, 'account_group_count');
  out[13] = u8(def.regsW64, 'regs_w64');
  out[14] = u8(def.regsW128, 'regs_w128');
  out[15] = u8(def.regsPk, 'regs_pk');
  out[16] = u8(def.regsBytes, 'regs_bytes');
  out[17] = u8(def.carryLimitW64, 'carry_limit_w64');
  out[18] = u8(def.carryLimitW128, 'carry_limit_w128');
  out[19] = u8(def.carryLimitPk, 'carry_limit_pk');
  out[20] = u8(def.carryLimitBytes, 'carry_limit_bytes');
  out[21] = u8(def.constsU64.length, 'const_u64_count');
  out[22] = u8(def.cpis.length, 'cpi_count');
  out[23] = u8(def.pubkeys.length, 'pubkey_count');
  view.setUint16(24, u16(def.code.length, 'code_word_count'), true);
  view.setUint16(26, u16(def.cpiAccounts.length, 'cpi_account_count'), true);
  view.setUint16(28, u16(def.segments.length, 'data_segment_count'), true);
  view.setUint16(30, u16(def.blob.length, 'blob_len'), true);
  view.setUint16(32, u16(offs.offInputs, 'off_inputs'), true);
  view.setUint16(34, u16(offs.offConsts, 'off_consts'), true);
  view.setUint16(36, u16(offs.offCode, 'off_code'), true);
  view.setUint16(38, u16(offs.offCpis, 'off_cpis'), true);
  view.setUint16(40, u16(offs.offCpiAccounts, 'off_cpi_accounts'), true);
  view.setUint16(42, u16(offs.offSegments, 'off_segments'), true);
  view.setUint16(44, u16(offs.offPubkeys, 'off_pubkeys'), true);
  view.setUint16(46, u16(offs.offBlob, 'off_blob'), true);

  def.accounts.forEach((c, i) => {
    const o = PROGRAM_HEADER_LEN + i * ACCOUNT_CONSTRAINT_LEN;
    out[o] = u8(c.flags, 'account.flags');
    out[o + 1] = u8(c.addressIndex, 'account.address_index');
    out[o + 2] = u8(c.ownerAIndex, 'account.owner_a_index');
    out[o + 3] = u8(c.ownerBIndex, 'account.owner_b_index');
    view.setUint32(o + 4, c.minDataLen >>> 0, true);
    view.setUint16(o + 8, u16(c.discOffset, 'account.disc_offset'), true);
    view.setUint16(o + 10, u16(c.discBlobOffset, 'account.disc_blob_offset'), true);
    out[o + 12] = u8(c.discLen, 'account.disc_len');
  });
  def.inputs.forEach((inp, i) => {
    const o = offs.offInputs + i * INPUT_DESCRIPTOR_LEN;
    out[o] = u8(inp.inputType, 'input.input_type');
    view.setUint16(o + 2, u16(inp.maxLen, 'input.max_len'), true);
  });
  def.constsU64.forEach((v, i) => {
    view.setBigUint64(offs.offConsts + i * CONST_U64_LEN, BigInt.asUintN(64, v), true);
  });
  def.code.forEach((w, i) => view.setUint32(offs.offCode + i * CODE_WORD_LEN, w >>> 0, true));
  def.cpis.forEach((c, i) => {
    const o = offs.offCpis + i * CPI_DESCRIPTOR_LEN;
    out[o] = u8(c.programAccount, 'cpi.program_account');
    out[o + 1] = u8(c.accountGroup, 'cpi.account_group');
    view.setUint16(o + 2, u16(c.accountStart, 'cpi.account_start'), true);
    out[o + 4] = u8(c.accountLen, 'cpi.account_len');
    out[o + 5] = u8(c.segmentLen, 'cpi.segment_len');
    view.setUint16(o + 6, u16(c.segmentStart, 'cpi.segment_start'), true);
    view.setUint16(o + 8, u16(c.maxDataLen, 'cpi.max_data_len'), true);
  });
  def.cpiAccounts.forEach((r, i) => {
    const o = offs.offCpiAccounts + i * CPI_ACCOUNT_RECORD_LEN;
    out[o] = u8(r.account, 'cpi_account.account');
    out[o + 1] = u8(r.flags, 'cpi_account.flags');
  });
  def.segments.forEach((s, i) => {
    const o = offs.offSegments + i * DATA_SEGMENT_LEN;
    out[o] = u8(s.kind, 'segment.kind');
    out[o + 1] = u8(s.register, 'segment.register');
    view.setUint16(o + 2, u16(s.offset, 'segment.offset'), true);
    view.setUint16(o + 4, u16(s.len, 'segment.len'), true);
  });
  def.pubkeys.forEach((pk, i) => {
    if (pk.length !== 32) throw new RangeError(`Pubkey ${i} must be 32 bytes`);
    out.set(pk, offs.offPubkeys + i * PUBKEY_RECORD_LEN);
  });
  out.set(def.blob, offs.offBlob);
  return out;
}

/** Strictly parses `BVM2` bytes (mirrors `ProgramView::parse`), throwing `Bvm2Error`. */
export function parseProgram(bytes: Uint8Array): ParsedProgram {
  if (bytes.length > MAX_TEMPLATE_PAYLOAD_LEN) throw new Bvm2Error('PayloadTooLarge', bytes.length);
  if (bytes.length < PROGRAM_HEADER_LEN) throw new Bvm2Error('Truncated', undefined, `${bytes.length} bytes < 48-byte header`);
  for (let i = 0; i < 4; i += 1) {
    if (bytes[i] !== TEMPLATE_PROGRAM_MAGIC[i]) throw new Bvm2Error('InvalidMagic', undefined, 'expected "BVM2"');
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = bytes[4]!;
  if (version !== TEMPLATE_PROGRAM_VERSION) throw new Bvm2Error('UnsupportedVersion', version);
  const flags = bytes[5]!;
  if ((flags & ~PROGRAM_FLAGS_MASK) !== 0) throw new Bvm2Error('InvalidReservedBytes', undefined, 'program flags');

  const header: ProgramHeader = {
    magic: bytes.slice(0, 4),
    version,
    flags,
    fixedAccountCount: bytes[6]!,
    batchStride: bytes[7]!,
    batchMinIterations: bytes[8]!,
    batchMaxIterations: bytes[9]!,
    fixedInputCount: bytes[10]!,
    rowInputCount: bytes[11]!,
    accountGroupCount: bytes[12]!,
    regsW64: bytes[13]!,
    regsW128: bytes[14]!,
    regsPk: bytes[15]!,
    regsBytes: bytes[16]!,
    carryLimitW64: bytes[17]!,
    carryLimitW128: bytes[18]!,
    carryLimitPk: bytes[19]!,
    carryLimitBytes: bytes[20]!,
    constU64Count: bytes[21]!,
    cpiCount: bytes[22]!,
    pubkeyCount: bytes[23]!,
    codeWordCount: view.getUint16(24, true),
    cpiAccountCount: view.getUint16(26, true),
    dataSegmentCount: view.getUint16(28, true),
    blobLen: view.getUint16(30, true),
    offInputs: view.getUint16(32, true),
    offConsts: view.getUint16(34, true),
    offCode: view.getUint16(36, true),
    offCpis: view.getUint16(38, true),
    offCpiAccounts: view.getUint16(40, true),
    offSegments: view.getUint16(42, true),
    offPubkeys: view.getUint16(44, true),
    offBlob: view.getUint16(46, true),
  };

  const exp = computeSectionOffsets({
    accountCount: header.fixedAccountCount + header.batchStride,
    inputCount: header.fixedInputCount + header.rowInputCount,
    constCount: header.constU64Count,
    codeWords: header.codeWordCount,
    cpiCount: header.cpiCount,
    cpiAccountCount: header.cpiAccountCount,
    segmentCount: header.dataSegmentCount,
    pubkeyCount: header.pubkeyCount,
    blobLen: header.blobLen,
  });
  if (
    header.offInputs !== exp.offInputs ||
    header.offConsts !== exp.offConsts ||
    header.offCode !== exp.offCode ||
    header.offCpis !== exp.offCpis ||
    header.offCpiAccounts !== exp.offCpiAccounts ||
    header.offSegments !== exp.offSegments ||
    header.offPubkeys !== exp.offPubkeys ||
    header.offBlob !== exp.offBlob
  ) {
    throw new Bvm2Error('SectionLengthMismatch', undefined, 'section offsets do not match header counts');
  }
  if (bytes.length < exp.total) throw new Bvm2Error('Truncated', undefined, `${bytes.length} bytes < declared ${exp.total}`);
  if (bytes.length > exp.total) throw new Bvm2Error('SectionLengthMismatch', undefined, `${bytes.length - exp.total} trailing bytes`);

  const reservedViolations: ParsedProgram['reservedViolations'] = [];
  const accounts: AccountConstraint[] = [];
  for (let i = 0; i < header.fixedAccountCount + header.batchStride; i += 1) {
    const o = PROGRAM_HEADER_LEN + i * ACCOUNT_CONSTRAINT_LEN;
    if (bytes[o + 13] !== 0 || bytes[o + 14] !== 0 || bytes[o + 15] !== 0) reservedViolations.push({ section: 'account', index: i });
    accounts.push({
      flags: bytes[o]!,
      addressIndex: bytes[o + 1]!,
      ownerAIndex: bytes[o + 2]!,
      ownerBIndex: bytes[o + 3]!,
      minDataLen: view.getUint32(o + 4, true),
      discOffset: view.getUint16(o + 8, true),
      discBlobOffset: view.getUint16(o + 10, true),
      discLen: bytes[o + 12]!,
    });
  }
  const inputs: InputDescriptor[] = [];
  for (let i = 0; i < header.fixedInputCount + header.rowInputCount; i += 1) {
    const o = header.offInputs + i * INPUT_DESCRIPTOR_LEN;
    if (bytes[o + 1] !== 0) reservedViolations.push({ section: 'input', index: i });
    inputs.push({ inputType: bytes[o]!, maxLen: view.getUint16(o + 2, true) });
  }
  const constsU64: bigint[] = [];
  for (let i = 0; i < header.constU64Count; i += 1) constsU64.push(view.getBigUint64(header.offConsts + i * 8, true));
  const code = new Uint32Array(header.codeWordCount);
  for (let i = 0; i < header.codeWordCount; i += 1) code[i] = view.getUint32(header.offCode + i * 4, true);
  const instructions: ParsedInstruction[] = [];
  for (let pc = 0; pc < code.length; ) {
    const w0 = code[pc]!;
    const len = instructionWordLen(w0);
    if (len === undefined || pc + len > code.length) break;
    const words: number[] = [];
    for (let k = 0; k < len; k += 1) words.push(code[pc + k]!);
    instructions.push({ pc, op: w0 & 0xff, words });
    pc += len;
  }
  const cpis: CpiDescriptor[] = [];
  for (let i = 0; i < header.cpiCount; i += 1) {
    const o = header.offCpis + i * CPI_DESCRIPTOR_LEN;
    if (bytes[o + 10] !== 0 || bytes[o + 11] !== 0) reservedViolations.push({ section: 'cpi', index: i });
    cpis.push({
      programAccount: bytes[o]!,
      accountGroup: bytes[o + 1]!,
      accountStart: view.getUint16(o + 2, true),
      accountLen: bytes[o + 4]!,
      segmentLen: bytes[o + 5]!,
      segmentStart: view.getUint16(o + 6, true),
      maxDataLen: view.getUint16(o + 8, true),
    });
  }
  const cpiAccounts: CpiAccountRecord[] = [];
  for (let i = 0; i < header.cpiAccountCount; i += 1) {
    const o = header.offCpiAccounts + i * 2;
    cpiAccounts.push({ account: bytes[o]!, flags: bytes[o + 1]! });
  }
  const segments: DataSegment[] = [];
  for (let i = 0; i < header.dataSegmentCount; i += 1) {
    const o = header.offSegments + i * 6;
    segments.push({ kind: bytes[o]!, register: bytes[o + 1]!, offset: view.getUint16(o + 2, true), len: view.getUint16(o + 4, true) });
  }
  const pubkeys: Uint8Array[] = [];
  for (let i = 0; i < header.pubkeyCount; i += 1) {
    const o = header.offPubkeys + i * 32;
    pubkeys.push(bytes.slice(o, o + 32));
  }
  const blob = bytes.slice(header.offBlob, header.offBlob + header.blobLen);
  return { bytes, header, accounts, inputs, constsU64, code, instructions, cpis, cpiAccounts, segments, pubkeys, blob, reservedViolations };
}

/** Converts a parsed program back into an editable `ProgramDef`. */
export function programDefFromParsed(p: ParsedProgram): ProgramDef {
  const h = p.header;
  return {
    flags: h.flags,
    fixedAccountCount: h.fixedAccountCount,
    batchStride: h.batchStride,
    batchMinIterations: h.batchMinIterations,
    batchMaxIterations: h.batchMaxIterations,
    fixedInputCount: h.fixedInputCount,
    rowInputCount: h.rowInputCount,
    accountGroupCount: h.accountGroupCount,
    regsW64: h.regsW64,
    regsW128: h.regsW128,
    regsPk: h.regsPk,
    regsBytes: h.regsBytes,
    carryLimitW64: h.carryLimitW64,
    carryLimitW128: h.carryLimitW128,
    carryLimitPk: h.carryLimitPk,
    carryLimitBytes: h.carryLimitBytes,
    accounts: p.accounts.map((a) => ({ ...a })),
    inputs: p.inputs.map((i) => ({ ...i })),
    constsU64: [...p.constsU64],
    code: [...p.code],
    cpis: p.cpis.map((c) => ({ ...c })),
    cpiAccounts: p.cpiAccounts.map((c) => ({ ...c })),
    segments: p.segments.map((s) => ({ ...s })),
    pubkeys: p.pubkeys.map((k) => k.slice()),
    blob: p.blob.slice(),
  };
}

/** Resolves an account reference (`aN` / `0x80|rN`) to its constraint index, or `undefined`. */
export function accountIndexForRef(header: Pick<ProgramHeader, 'fixedAccountCount' | 'batchStride'>, ref: number): number | undefined {
  if ((ref & ITERATION_ACCOUNT_BIT) === 0) return ref < header.fixedAccountCount ? ref : undefined;
  const off = ref & ~ITERATION_ACCOUNT_BIT;
  return off < header.batchStride ? header.fixedAccountCount + off : undefined;
}

export function accountRefName(ref: number): string {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? `r${ref & ~ITERATION_ACCOUNT_BIT}` : `a${ref}`;
}

export function payloadHash(bytes: Uint8Array): Uint8Array {
  return sha256(bytes);
}

// --- CapabilityManifest (48 B) & TemplateAccountHeader v3 (128 B) ---------------------------------

export interface CapabilityManifest {
  capFlags: number;
  worstCaseVmCu: number;
  maxExpandedCpis: number;
  maxCpiAccounts: number;
  maxSignerSlots: number;
  maxWritableSlots: number;
  pinnedCalleeCount: number;
  reserved: number;
  maxCpiDataLen: number;
  calleeSetHash: Uint8Array;
}

export function zeroManifest(): CapabilityManifest {
  return {
    capFlags: 0,
    worstCaseVmCu: 0,
    maxExpandedCpis: 0,
    maxCpiAccounts: 0,
    maxSignerSlots: 0,
    maxWritableSlots: 0,
    pinnedCalleeCount: 0,
    reserved: 0,
    maxCpiDataLen: 0,
    calleeSetHash: new Uint8Array(32),
  };
}

export function encodeCapabilityManifest(m: CapabilityManifest): Uint8Array {
  const out = new Uint8Array(CAPABILITY_MANIFEST_LEN);
  const v = new DataView(out.buffer);
  v.setUint32(0, m.capFlags >>> 0, true);
  v.setUint32(4, m.worstCaseVmCu >>> 0, true);
  out[8] = m.maxExpandedCpis & 0xff;
  out[9] = m.maxCpiAccounts & 0xff;
  out[10] = m.maxSignerSlots & 0xff;
  out[11] = m.maxWritableSlots & 0xff;
  out[12] = m.pinnedCalleeCount & 0xff;
  out[13] = m.reserved & 0xff;
  v.setUint16(14, m.maxCpiDataLen & 0xffff, true);
  out.set(m.calleeSetHash.subarray(0, 32), 16);
  return out;
}

export function decodeCapabilityManifest(bytes: Uint8Array): CapabilityManifest {
  if (bytes.length < CAPABILITY_MANIFEST_LEN) throw new RangeError('CapabilityManifest requires 48 bytes');
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return {
    capFlags: v.getUint32(0, true),
    worstCaseVmCu: v.getUint32(4, true),
    maxExpandedCpis: bytes[8]!,
    maxCpiAccounts: bytes[9]!,
    maxSignerSlots: bytes[10]!,
    maxWritableSlots: bytes[11]!,
    pinnedCalleeCount: bytes[12]!,
    reserved: bytes[13]!,
    maxCpiDataLen: v.getUint16(14, true),
    calleeSetHash: bytes.slice(16, 48),
  };
}

export interface TemplateAccountHeader {
  discriminator: number;
  version: number;
  state: number;
  bump: number;
  flags: number;
  reserved0: number;
  templateId: number;
  creator: Uint8Array;
  payloadLen: number;
  writtenLen: number;
  payloadHash: Uint8Array;
  manifest: CapabilityManifest;
}

export function encodeTemplateAccountHeader(h: Partial<TemplateAccountHeader> & { payloadLen: number; payloadHash: Uint8Array }): Uint8Array {
  const out = new Uint8Array(TEMPLATE_ACCOUNT_HEADER_LEN);
  const v = new DataView(out.buffer);
  out[0] = h.discriminator ?? TEMPLATE_ACCOUNT_DISCRIMINATOR;
  out[1] = h.version ?? TEMPLATE_ACCOUNT_VERSION;
  out[2] = h.state ?? TEMPLATE_STATE_FINALIZED;
  out[3] = h.bump ?? 0;
  out[4] = h.flags ?? 0;
  out[5] = h.reserved0 ?? 0;
  v.setUint16(6, h.templateId ?? 0, true);
  out.set((h.creator ?? new Uint8Array(32)).subarray(0, 32), 8);
  v.setUint32(40, h.payloadLen >>> 0, true);
  v.setUint32(44, (h.writtenLen ?? h.payloadLen) >>> 0, true);
  out.set(h.payloadHash.subarray(0, 32), 48);
  out.set(encodeCapabilityManifest(h.manifest ?? zeroManifest()), TEMPLATE_BASE_HEADER_LEN);
  return out;
}

export function parseTemplateAccountHeader(bytes: Uint8Array): TemplateAccountHeader {
  if (bytes.length < TEMPLATE_ACCOUNT_HEADER_LEN) {
    throw new RangeError(`TemplateAccountHeader requires ${TEMPLATE_ACCOUNT_HEADER_LEN} bytes (got ${bytes.length})`);
  }
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return {
    discriminator: bytes[0]!,
    version: bytes[1]!,
    state: bytes[2]!,
    bump: bytes[3]!,
    flags: bytes[4]!,
    reserved0: bytes[5]!,
    templateId: v.getUint16(6, true),
    creator: bytes.slice(8, 40),
    payloadLen: v.getUint32(40, true),
    writtenLen: v.getUint32(44, true),
    payloadHash: bytes.slice(48, 80),
    manifest: decodeCapabilityManifest(bytes.subarray(TEMPLATE_BASE_HEADER_LEN, TEMPLATE_ACCOUNT_HEADER_LEN)),
  };
}

/** Header-level validation issues (mirrors `TemplateAccount::parse`), returned as messages. */
export function validateTemplateAccountHeader(h: TemplateAccountHeader, payload?: Uint8Array): string[] {
  const issues: string[] = [];
  if (h.discriminator !== TEMPLATE_ACCOUNT_DISCRIMINATOR) issues.push(`InvalidDiscriminator(${h.discriminator})`);
  if (h.version !== TEMPLATE_ACCOUNT_VERSION) issues.push(`UnsupportedVersion(${h.version})`);
  if ((h.flags & ~TEMPLATE_FLAGS_MASK) !== 0) issues.push(`InvalidFlags(${h.flags})`);
  if (h.reserved0 !== 0) issues.push('InvalidReservedBytes');
  if (h.state !== TEMPLATE_STATE_UPLOADING && h.state !== TEMPLATE_STATE_FINALIZED) issues.push(`InvalidState(${h.state})`);
  if (h.payloadLen === 0 || h.payloadLen > MAX_TEMPLATE_PAYLOAD_LEN) issues.push(`InvalidPayloadLength(${h.payloadLen})`);
  if (payload && payload.length !== h.payloadLen) issues.push(`PayloadLengthMismatch(declared=${h.payloadLen}, actual=${payload.length})`);
  if (h.writtenLen > h.payloadLen) issues.push('InvalidWrittenLength');
  if (h.state === TEMPLATE_STATE_FINALIZED && h.writtenLen !== h.payloadLen) issues.push('InvalidWrittenLength');
  if (payload && h.state === TEMPLATE_STATE_FINALIZED) {
    const hash = sha256(payload);
    let same = true;
    for (let i = 0; i < 32; i += 1) if (hash[i] !== h.payloadHash[i]) same = false;
    if (!same) issues.push('HashMismatch');
  }
  return issues;
}

export interface DetectedPayload {
  kind: 'program' | 'templateAccount';
  program: Uint8Array;
  header?: TemplateAccountHeader;
  headerBytes?: Uint8Array;
  headerIssues: string[];
}

/**
 * Auto-detects raw `BVM2` bytecode vs a full `TemplateAccount` (128-byte v3 header + payload).
 */
export function detectTemplatePayload(bytes: Uint8Array): DetectedPayload {
  const isMagic = (b: Uint8Array, off: number) =>
    b.length >= off + 4 && b[off] === 0x42 && b[off + 1] === 0x56 && b[off + 2] === 0x4d && b[off + 3] === 0x32;
  if (isMagic(bytes, 0)) return { kind: 'program', program: bytes, headerIssues: [] };
  if (bytes.length >= TEMPLATE_ACCOUNT_HEADER_LEN && bytes[0] === TEMPLATE_ACCOUNT_DISCRIMINATOR && isMagic(bytes, TEMPLATE_ACCOUNT_HEADER_LEN)) {
    const headerBytes = bytes.slice(0, TEMPLATE_ACCOUNT_HEADER_LEN);
    const header = parseTemplateAccountHeader(headerBytes);
    const declared = header.payloadLen;
    const rest = bytes.subarray(TEMPLATE_ACCOUNT_HEADER_LEN);
    const program = declared > 0 && declared <= rest.length ? rest.slice(0, declared) : rest.slice();
    return { kind: 'templateAccount', program, header, headerBytes, headerIssues: validateTemplateAccountHeader(header, program) };
  }
  return { kind: 'program', program: bytes, headerIssues: [] };
}

// --- Phase 2: GrantAccountHeader v1 (200 B) + inline state (0..=128 B) ----------------------------

export interface GrantAccountHeader {
  discriminator: number;
  version: number;
  bump: number;
  vaultBump: number;
  flags: number;
  stateLen: number;
  salt: number;
  grantId: number;
  reserved0: Uint8Array;
  owner: Uint8Array;
  policyTemplate: Uint8Array;
  templatePayloadHash: Uint8Array;
  delegate: Uint8Array;
  boundParamsHash: Uint8Array;
  maxRuns: number;
  runsUsed: number;
  expiryTs: bigint;
  readySlot: bigint;
}

export interface DecodedGrantAccount {
  header: GrantAccountHeader;
  state: Uint8Array;
  issues: string[];
}

export function encodeGrantAccount(
  h: Partial<GrantAccountHeader> & {
    owner?: Uint8Array;
    policyTemplate?: Uint8Array;
    templatePayloadHash?: Uint8Array;
    delegate?: Uint8Array;
    boundParamsHash?: Uint8Array;
  },
  state: Uint8Array = new Uint8Array(0),
): Uint8Array {
  const stateLen = h.stateLen ?? state.length;
  const out = new Uint8Array(GRANT_ACCOUNT_HEADER_LEN + stateLen);
  const v = new DataView(out.buffer);
  out[0] = h.discriminator ?? GRANT_ACCOUNT_DISCRIMINATOR;
  out[1] = h.version ?? GRANT_ACCOUNT_VERSION;
  out[2] = h.bump ?? 255;
  out[3] = h.vaultBump ?? 255;
  out[4] = h.flags ?? 0;
  out[5] = stateLen & 0xff;
  v.setUint16(6, h.salt ?? 0, true);
  v.setUint16(8, h.grantId ?? 0, true);
  if (h.reserved0) out.set(h.reserved0.subarray(0, 6), 10);
  if (h.owner) out.set(h.owner.subarray(0, 32), 16);
  if (h.policyTemplate) out.set(h.policyTemplate.subarray(0, 32), 48);
  if (h.templatePayloadHash) out.set(h.templatePayloadHash.subarray(0, 32), 80);
  if (h.delegate) out.set(h.delegate.subarray(0, 32), 112);
  if (h.boundParamsHash) out.set(h.boundParamsHash.subarray(0, 32), 144);
  v.setUint32(176, (h.maxRuns ?? 0) >>> 0, true);
  v.setUint32(180, (h.runsUsed ?? 0) >>> 0, true);
  v.setBigInt64(184, h.expiryTs ?? 0n, true);
  v.setBigUint64(192, h.readySlot ?? 0n, true);
  if (state.length > 0) out.set(state.subarray(0, stateLen), GRANT_ACCOUNT_HEADER_LEN);
  return out;
}

export function parseGrantAccountHeader(bytes: Uint8Array): GrantAccountHeader {
  if (bytes.length < GRANT_ACCOUNT_HEADER_LEN) {
    throw new RangeError(`GrantAccountHeader requires ${GRANT_ACCOUNT_HEADER_LEN} bytes (got ${bytes.length})`);
  }
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return {
    discriminator: bytes[0]!,
    version: bytes[1]!,
    bump: bytes[2]!,
    vaultBump: bytes[3]!,
    flags: bytes[4]!,
    stateLen: bytes[5]!,
    salt: v.getUint16(6, true),
    grantId: v.getUint16(8, true),
    reserved0: bytes.slice(10, 16),
    owner: bytes.slice(16, 48),
    policyTemplate: bytes.slice(48, 80),
    templatePayloadHash: bytes.slice(80, 112),
    delegate: bytes.slice(112, 144),
    boundParamsHash: bytes.slice(144, 176),
    maxRuns: v.getUint32(176, true),
    runsUsed: v.getUint32(180, true),
    expiryTs: v.getBigInt64(184, true),
    readySlot: v.getBigUint64(192, true),
  };
}

/** Validates all 7 strict `GrantAccount::parse` invariants (Phase 2 spec §2.2). */
export function validateGrantAccount(h: GrantAccountHeader, totalBytes: number): string[] {
  const issues: string[] = [];
  if (h.discriminator !== GRANT_ACCOUNT_DISCRIMINATOR) issues.push(`InvalidDiscriminator(${h.discriminator})`);
  if (h.version !== GRANT_ACCOUNT_VERSION) issues.push(`UnsupportedVersion(${h.version})`);
  if ((h.flags & ~GRANT_FLAGS_MASK) !== 0) issues.push(`InvalidFlags(0x${h.flags.toString(16)})`);
  if (h.reserved0.some((b) => b !== 0)) issues.push('InvalidReservedBytes');
  if (h.stateLen > MAX_GRANT_STATE_LEN) issues.push(`StateTooLarge(${h.stateLen} > ${MAX_GRANT_STATE_LEN})`);
  if (totalBytes !== GRANT_ACCOUNT_HEADER_LEN + h.stateLen) {
    issues.push(`AccountLengthMismatch(expected=${GRANT_ACCOUNT_HEADER_LEN + h.stateLen}, actual=${totalBytes})`);
  }
  if (h.expiryTs < 0n) issues.push(`NegativeExpiryTs(${h.expiryTs})`);
  const autoClose = (h.flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) !== 0;
  if (autoClose && h.maxRuns === 0) issues.push('AutoCloseRequiresMaxRuns');
  const isPublic = (h.flags & GRANT_FLAG_PUBLIC_DELEGATE) !== 0;
  const delegateZero = h.delegate.every((b) => b === 0);
  if (isPublic !== delegateZero) {
    issues.push(isPublic ? 'PublicDelegateMustBeZero' : 'PrivateGrantRequiresNonZeroDelegate');
  }
  if (h.maxRuns > 0 && h.runsUsed > h.maxRuns) issues.push(`RunsUsedExceedsMaxRuns(${h.runsUsed} > ${h.maxRuns})`);
  return issues;
}

export function decodeGrantAccount(bytes: Uint8Array): DecodedGrantAccount {
  const header = parseGrantAccountHeader(bytes);
  const issues = validateGrantAccount(header, bytes.length);
  const state = bytes.slice(GRANT_ACCOUNT_HEADER_LEN, Math.min(bytes.length, GRANT_ACCOUNT_HEADER_LEN + header.stateLen));
  return { header, state, issues };
}

/** Returns true if raw bytes look like a `GrantAccount` (200..=328 B, disc=2, ver=1). */
export function looksLikeGrantAccount(bytes: Uint8Array): boolean {
  return (
    bytes.length >= GRANT_ACCOUNT_HEADER_LEN &&
    bytes.length <= GRANT_ACCOUNT_HEADER_LEN + MAX_GRANT_STATE_LEN &&
    bytes[0] === GRANT_ACCOUNT_DISCRIMINATOR &&
    bytes[1] === GRANT_ACCOUNT_VERSION
  );
}

// --- FeeConfigHeader v1 (88 B) -------------------------------------------------------------------

export interface FeeConfigHeader {
  discriminator: number;
  version: number;
  bump: number;
  flags: number;
  reserved0: Uint8Array;
  authority: Uint8Array;
  treasury: Uint8Array;
  templateFeeLamports: bigint;
  grantFeeLamports: bigint;
}

export interface DecodedFeeConfigAccount {
  header: FeeConfigHeader;
  frozen: boolean;
  issues: string[];
}

export function encodeFeeConfigAccount(
  h: Partial<FeeConfigHeader> & {
    authority?: Uint8Array;
    treasury?: Uint8Array;
  } = {},
): Uint8Array {
  const out = new Uint8Array(FEE_CONFIG_ACCOUNT_LENGTH);
  const v = new DataView(out.buffer);
  out[0] = h.discriminator ?? FEE_CONFIG_ACCOUNT_DISCRIMINATOR;
  out[1] = h.version ?? FEE_CONFIG_ACCOUNT_VERSION;
  out[2] = h.bump ?? 255;
  out[3] = h.flags ?? 0;
  if (h.reserved0) out.set(h.reserved0.subarray(0, 4), 4);
  if (h.authority) out.set(h.authority.subarray(0, 32), 8);
  if (h.treasury) out.set(h.treasury.subarray(0, 32), 40);
  v.setBigUint64(72, BigInt.asUintN(64, h.templateFeeLamports ?? DEFAULT_TEMPLATE_FEE_LAMPORTS), true);
  v.setBigUint64(80, BigInt.asUintN(64, h.grantFeeLamports ?? DEFAULT_GRANT_FEE_LAMPORTS), true);
  return out;
}

export function parseFeeConfigHeader(bytes: Uint8Array): FeeConfigHeader {
  if (bytes.length < FEE_CONFIG_ACCOUNT_LENGTH) {
    throw new RangeError(`FeeConfigHeader requires ${FEE_CONFIG_ACCOUNT_LENGTH} bytes (got ${bytes.length})`);
  }
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return {
    discriminator: bytes[0]!,
    version: bytes[1]!,
    bump: bytes[2]!,
    flags: bytes[3]!,
    reserved0: bytes.slice(4, 8),
    authority: bytes.slice(8, 40),
    treasury: bytes.slice(40, 72),
    templateFeeLamports: v.getBigUint64(72, true),
    grantFeeLamports: v.getBigUint64(80, true),
  };
}

/** Validates all 7 strict `FeeConfigAccount::parse` invariants. */
export function validateFeeConfigAccount(h: FeeConfigHeader, totalBytes: number): string[] {
  const issues: string[] = [];
  if (totalBytes !== FEE_CONFIG_ACCOUNT_LENGTH) {
    issues.push(`AccountLengthMismatch(expected=${FEE_CONFIG_ACCOUNT_LENGTH}, actual=${totalBytes})`);
  }
  if (h.discriminator !== FEE_CONFIG_ACCOUNT_DISCRIMINATOR) issues.push(`InvalidDiscriminator(${h.discriminator})`);
  if (h.version !== FEE_CONFIG_ACCOUNT_VERSION) issues.push(`UnsupportedVersion(${h.version})`);
  if ((h.flags & ~FEE_CONFIG_FLAGS_MASK) !== 0) issues.push(`InvalidFlags(0x${h.flags.toString(16)})`);
  if (h.reserved0.some((b) => b !== 0)) issues.push('InvalidReservedBytes');
  if (h.treasury.every((b) => b === 0)) issues.push('InvalidTreasury');
  if (h.templateFeeLamports > MAX_TEMPLATE_FEE_LAMPORTS) {
    issues.push(`TemplateFeeExceedsCap(${h.templateFeeLamports} > ${MAX_TEMPLATE_FEE_LAMPORTS})`);
  }
  if (h.grantFeeLamports > MAX_GRANT_FEE_LAMPORTS) {
    issues.push(`GrantFeeExceedsCap(${h.grantFeeLamports} > ${MAX_GRANT_FEE_LAMPORTS})`);
  }
  return issues;
}

export function decodeFeeConfigAccount(bytes: Uint8Array): DecodedFeeConfigAccount {
  const header = parseFeeConfigHeader(bytes);
  const issues = validateFeeConfigAccount(header, bytes.length);
  const frozen = header.authority.every((b) => b === 0);
  return { header, frozen, issues };
}

/** Returns true if raw bytes look like a `FeeConfig` account (88 B, disc=3, ver=1). */
export function looksLikeFeeConfigAccount(bytes: Uint8Array): boolean {
  return (
    bytes.length === FEE_CONFIG_ACCOUNT_LENGTH &&
    bytes[0] === FEE_CONFIG_ACCOUNT_DISCRIMINATOR &&
    bytes[1] === FEE_CONFIG_ACCOUNT_VERSION
  );
}

export { NO_INDEX };
