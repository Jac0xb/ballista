import { sha256 } from '@noble/hashes/sha2.js';

/** Bytecode magic bytes: ASCII `"BVM2"`. */
export const TEMPLATE_PROGRAM_MAGIC = Uint8Array.of(0x42, 0x56, 0x4d, 0x32);
export const TEMPLATE_PROGRAM_VERSION = 2;
export const PROGRAM_HEADER_LENGTH = 48;

export const TEMPLATE_ACCOUNT_DISCRIMINATOR = 1;
export const TEMPLATE_ACCOUNT_VERSION = 3;
export const TEMPLATE_ACCOUNT_HEADER_LENGTH = 128;
export const CAPABILITY_MANIFEST_LENGTH = 48;

export const VAULT_SEED = new TextEncoder().encode('vault');
export const GRANT_SEED = new TextEncoder().encode('grant');
export const FEE_CONFIG_SEED = new TextEncoder().encode('fee_config');
export const FEE_CONFIG_ACCOUNT_DISCRIMINATOR = 3;
export const FEE_CONFIG_ACCOUNT_VERSION = 1;
export const FEE_CONFIG_ACCOUNT_LENGTH = 88;
export const FEE_CONFIG_FLAGS_MASK = 0;
export const FEE_UPDATE_FLAG_FREEZE_AUTHORITY = 1 << 0;
export const FEE_UPDATE_FLAGS_MASK = FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
export const DEFAULT_TEMPLATE_FEE_LAMPORTS = 10_000_000n;
export const DEFAULT_GRANT_FEE_LAMPORTS = 2_000_000n;
export const MAX_TEMPLATE_FEE_LAMPORTS = 100_000_000n;
export const MAX_GRANT_FEE_LAMPORTS = 20_000_000n;
export const GRANT_ACCOUNT_DISCRIMINATOR = 2;
export const GRANT_ACCOUNT_VERSION = 1;
export const GRANT_ACCOUNT_HEADER_LENGTH = 200;
export const MAX_GRANT_STATE_LENGTH = 128;
export const MAX_BOUND_PARAMS_BYTES = 1_024;
/** `SHA-256("")`, canonical `bound_params_hash` for empty (0 B) bound params. */
export const EMPTY_BOUND_PARAMS_HASH = Uint8Array.of(
  0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
  0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
);
export const GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST = 1 << 0;
export const GRANT_FLAG_PUBLIC_DELEGATE = 1 << 1;
export const GRANT_FLAG_REVOKED = 1 << 2;
export const GRANT_CREATE_FLAGS_MASK = GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST | GRANT_FLAG_PUBLIC_DELEGATE;
export const GRANT_FLAGS_MASK = GRANT_CREATE_FLAGS_MASK | GRANT_FLAG_REVOKED;
export const VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS = 1 << 0;
export const VAULT_OWNER_INVOKE_FLAGS_MASK = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS;
export const GRANT_EMIT_ORIGIN_LENGTH = 64;
export const DUTCH_FLAG_EXPLICIT_READY_SLOT = 1 << 0;

export const MAX_TEMPLATE_PAYLOAD_LENGTH = 10_240;
export const MAX_INLINE_PAYLOAD_LENGTH = 4_096;
export const MAX_RUNTIME_ACCOUNTS = 64;
export const MAX_BATCH_STRIDE = 16;
export const MAX_INPUTS = 32;
export const MAX_ROW_INPUTS = 8;
export const MAX_INPUT_VALUES = 256;
export const MAX_INPUT_BYTES = 1_024;
export const MAX_ACCOUNT_GROUPS = 8;
export const MAX_REGS_W64 = 64;
export const MAX_REGS_W128 = 32;
export const MAX_REGS_PK = 32;
export const MAX_REGS_BYTES = 32;
export const MAX_CONSTS_U64 = 128;
export const MAX_PUBKEYS = 128;
export const MAX_CODE_WORDS = 1_024;
export const MAX_VM_INSTRUCTIONS = 512;
export const MAX_CPI_DESCRIPTORS = 64;
export const MAX_EXPANDED_CPIS = 64;
export const MAX_CPI_ACCOUNTS = 64;
export const MAX_CPI_DATA_LENGTH = 4_096;
export const MAX_LOOPS = 8;
export const MAX_IF_DEPTH = 4;
export const MAX_WORST_CASE_VM_CU = 400_000;
export const MAX_PDA_SEEDS = 15;
export const MAX_PDA_SEED_LENGTH = 32;
export const MAX_RETURN_DATA_LENGTH = 1_024;
export const MAX_MERKLE_DEPTH = 32;
export const MAX_DISC_LEN = 8;
export const MAX_POST_CONDITIONS = 16;
export const MAX_TRAILER_BYTES = 512;
export const MAX_SHA256_SEGMENTS = 32;
export const MAX_OUTPUT_SEGMENTS = 64;

export const NO_INDEX = 0xff;
export const ITERATION_ACCOUNT_BIT = 0x80;
export const MIN_EMIT_TAG_LENGTH = 4;
export const RUN_EVENT_TAG_FAMILY = Uint8Array.of(0x42, 0x45, 0x56);
export const INLINE_EMIT_ORIGIN = Uint8Array.of(0x49, 0x4e, 0x4c, 0x49, 0x4e, 0x45);

export const PROGRAM_FLAG_EMIT_EVENT = 1 << 0;
export const TEMPLATE_FLAG_IMMUTABLE = 1 << 0;
export const TEMPLATE_FLAGS_MASK = TEMPLATE_FLAG_IMMUTABLE;
export const RUN_FLAG_HAS_TRAILER = 1 << 0;
export const RUN_FLAGS_MASK = RUN_FLAG_HAS_TRAILER;

export const ACCOUNT_SIGNER = 1 << 0;
export const ACCOUNT_WRITABLE = 1 << 1;
export const ACCOUNT_EXECUTABLE = 1 << 2;
export const ACCOUNT_DYNAMIC_WRITABLE = 1 << 3;
export const ACCOUNT_STRICT_READONLY = 1 << 4;
export const ACCOUNT_VAULT_SIGNER = 1 << 5;
export const ACCOUNT_FLAGS_MASK = 0x3f;
export const CPI_ACCOUNT_FLAGS_MASK =
  ACCOUNT_SIGNER | ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_VAULT_SIGNER;

export const BANK_W64 = 0;
export const BANK_W128 = 1;
export const BANK_PK = 2;
export const BANK_BYTES = 3;
export type RegisterBank = typeof BANK_W64 | typeof BANK_W128 | typeof BANK_PK | typeof BANK_BYTES;

/** Positive safety guarantee bits (`0..=12`) and informational effect bits (`16..=26`). */
export const capabilityFlag = {
  allProgramsPinned: 1 << 0,
  allReadsPinned: 1 << 1,
  allReadsDiscriminated: 1 << 2,
  noSelfReentry: 1 << 3,
  noClockBranch: 1 << 4,
  noClock: 1 << 5,
  noUnscannedGroups: 1 << 6,
  noSignerDelegation: 1 << 7,
  noDynamicWritable: 1 << 8,
  strictReadonlyComplete: 1 << 9,
  zeroCpi: 1 << 10,
  immutable: 1 << 11,
  vaultEligible: 1 << 12,
  forwardsUnscannedGroup: 1 << 16,
  delegatesSignerToCpi: 1 << 17,
  usesIntrospection: 1 << 18,
  usesClock: 1 << 19,
  usesEmit: 1 << 20,
  usesReturnData: 1 << 21,
  hasBatch: 1 << 22,
  hasGroups: 1 << 23,
  usesVaultSigning: 1 << 24,
  usesGrantState: 1 << 25,
  usesDutchBounty: 1 << 26,
} as const;

export const CAP_SAFETY_MASK = 0x0000_1fff;
export const CAP_EFFECT_MASK = 0x07ff_0000;
export const CAP_FLAGS_MASK = CAP_SAFETY_MASK | CAP_EFFECT_MASK;
export const CAP_VAULT_ELIGIBLE_REQUIREMENTS =
  capabilityFlag.immutable |
  capabilityFlag.allProgramsPinned |
  capabilityFlag.allReadsPinned |
  capabilityFlag.noSelfReentry |
  capabilityFlag.noClockBranch |
  capabilityFlag.noUnscannedGroups;
export const CAP_VAULT_FEATURE_MASK =
  capabilityFlag.usesVaultSigning | capabilityFlag.usesGrantState | capabilityFlag.usesDutchBounty;

/** True iff `capFlags` has `CAP_VAULT_ELIGIBLE` and all 6 required safety/immutability bits set. */
export function isVaultEligible(capFlags: number): boolean {
  return (
    (capFlags & capabilityFlag.vaultEligible) !== 0 &&
    (capFlags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) === CAP_VAULT_ELIGIBLE_REQUIREMENTS
  );
}

/** Bitmask of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` bits missing from `capFlags` (`0` if all present). */
export function missingVaultEligibilityCaps(capFlags: number): number {
  return (CAP_VAULT_ELIGIBLE_REQUIREMENTS & ~capFlags) & 0xffff;
}

/**
 * Mirrors `kernel::check_strict_vault_gate`: templates using vault signing, grant state, or
 * Dutch bounty must satisfy all 6 `CAP_VAULT_ELIGIBLE_REQUIREMENTS` bits.
 */
export function checkStrictVaultGate(capFlags: number): { ok: true } | { ok: false; missingMask: number } {
  if ((capFlags & CAP_VAULT_FEATURE_MASK) !== 0) {
    const missingMask = missingVaultEligibilityCaps(capFlags);
    if (missingMask !== 0) {
      return { ok: false, missingMask };
    }
  }
  return { ok: true };
}

export const inputTypeCode = {
  bool: 1,
  u8: 2,
  u16: 3,
  u32: 4,
  i32: 5,
  u64: 6,
  i64: 7,
  u128: 8,
  pubkey: 9,
  bytes: 10,
} as const;

export const dataSegmentKind = {
  literal: 0,
  u8: 1,
  u16: 2,
  u32: 3,
  i32: 4,
  u64: 5,
  i64: 6,
  u128: 7,
  i128: 8,
  pubkey: 9,
  bool: 10,
  bytes: 11,
} as const;

/** All 42 orthogonal `BVM2` opcodes (`1..=42`). */
export const opcode = {
  loadInput: 1,
  const: 2,
  move: 3,
  alu64: 4,
  alu128: 5,
  mulDiv: 6,
  pow10: 7,
  signedDelta: 8,
  cmp64: 9,
  cmp128: 10,
  eqFixed: 11,
  select: 12,
  require: 13,
  if: 14,
  else: 15,
  endif: 16,
  forEach: 17,
  repeat: 18,
  breakIf: 19,
  accountMeta: 20,
  readAccount: 21,
  revalidateAccount: 22,
  readBytes: 23,
  sliceBytes: 24,
  bytesLen: 25,
  captureReturnData: 26,
  sha256: 27,
  verifyMerkle: 28,
  derivePda: 29,
  createPda: 30,
  clock: 31,
  ixMeta: 32,
  ixRead: 33,
  invoke: 34,
  guardSignerGroup: 35,
  emit: 36,
  setReturnData: 37,
  invokeVaultSigned: 38,
  readBoundParam: 39,
  readGrantState: 40,
  writeGrantState: 41,
  dutchBounty: 42,
} as const;

export const constKind = {
  bool: 0,
  u64: 1,
  i64: 2,
  pubkey: 3,
  u128: 4,
  i128: 5,
  bytes: 6,
} as const;

export const ALU_FLAG_IMM_RHS = 0x20;

export const alu64Sub = {
  addU64: 0,
  subU64: 1,
  mulU64: 2,
  divU64: 3,
  remU64: 4,
  minU64: 5,
  maxU64: 6,
  shlU64: 7,
  shrU64: 8,
  bitAndU64: 9,
  bitOrU64: 10,
  bitXorU64: 11,
  addI64: 12,
  subI64: 13,
  mulI64: 14,
  divI64: 15,
  remI64: 16,
  minI64: 17,
  maxI64: 18,
  boolAnd: 19,
  boolOr: 20,
  boolNot: 21,
  castU64ToI64: 22,
  castI64ToU64: 23,
  negI64: 24,
  absI64: 25,
} as const;

export const alu128Sub = {
  addU128: 0,
  subU128: 1,
  mulU128: 2,
  divU128: 3,
  remU128: 4,
  minU128: 5,
  maxU128: 6,
  shlU128: 7,
  shrU128: 8,
  bitAndU128: 9,
  bitOrU128: 10,
  bitXorU128: 11,
  addI128: 12,
  subI128: 13,
  mulI128: 14,
  divI128: 15,
  remI128: 16,
  minI128: 17,
  maxI128: 18,
  castU64ToU128: 19,
  castI64ToU128: 20,
  castU64ToI128: 21,
  castI64ToI128: 22,
  castU128ToU64: 23,
  castU128ToI64: 24,
  castI128ToI64: 25,
  castI128ToU64: 26,
  castU128ToI128: 27,
  castI128ToU128: 28,
  negI128: 29,
  absI128: 30,
} as const;

export const MUL_DIV_FLAG_ROUND_UP = 1 << 0;
export const MUL_DIV_FLAG_IS_U128 = 1 << 1;

export const POW10_FLAG_U128 = 0;
export const POW10_FLAG_U64 = 1;

export const signedDeltaMode = {
  u64ToI64: 0,
  u64ToI128: 1,
  i64ToI128: 2,
  u128ToI128: 3,
} as const;

export const cmpCondition = {
  eq: 0,
  ne: 1,
  lt: 2,
  lte: 3,
  gt: 4,
  gte: 5,
} as const;
export const CMP_FLAG_SIGNED = 1 << 3;
export const CMP_FLAG_BOOL = 1 << 4;
export const CMP_FLAG_IMM_RHS = 1 << 5;

export const EQ_FIXED_FLAG_BYTES = 1 << 0;
export const EQ_FIXED_FLAG_NE = 1 << 1;

export const accountMetaSub = {
  key: 0,
  owner: 1,
  lamports: 2,
  dataLen: 3,
  isEmpty: 4,
  isWritable: 5,
  loopIndex: 6,
  groupLen: 7,
  grantOwner: 8,
  grantDelegate: 9,
  grantCaller: 10,
  grantReadySlot: 11,
  grantExpiryTs: 12,
  grantRunsUsed: 13,
  grantMaxRuns: 14,
} as const;

export const readKindCode = {
  bool: 0,
  u8: 1,
  u16: 2,
  u32: 3,
  i32: 4,
  u64: 5,
  i64: 6,
  u128: 7,
  i128: 8,
  pubkey: 9,
  bytes: 10,
} as const;

export const READ_FLAG_DYN_OFFSET = 1 << 7;
export const READ_FLAG_DYN_LEN = 1 << 6;

export const SLICE_FLAG_DYN_OFFSET = 1 << 0;
export const SLICE_FLAG_DYN_LEN = 1 << 1;

export const MERKLE_FLAG_POSITIONAL = 1 << 0;

export const clockSub = {
  slot: 0,
  unixTimestamp: 1,
  epoch: 2,
} as const;

export const ixMetaSub = {
  count: 0,
  currentIdx: 1,
  program: 2,
  acctCount: 3,
  acctKey: 4,
  acctFlags: 5,
  dataLen: 6,
} as const;

export const GUARD_FLAG_REQUIRE_SORTED_UNIQUE = 1 << 0;
export const GUARD_FLAG_ALLOW_SIGNER_WRITABLE = 1 << 1;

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

export function unpackR3(word: number): { op: number; dst: number; a: number; b: number; sub: number } {
  return {
    op: word & 0xff,
    dst: (word >>> 8) & 0x3f,
    a: (word >>> 14) & 0x3f,
    b: (word >>> 20) & 0x3f,
    sub: (word >>> 26) & 0x3f,
  };
}

/** Pure-match instruction word length (`1`, `2`, or `3`), matching `common/src/kernel.rs`. */
export function instructionWordLen(w0: number): number | undefined {
  const op = w0 & 0xff;
  const f1 = (w0 >>> 8) & 0xff;
  const sub = (w0 >>> 26) & 0x3f;
  switch (op) {
    case opcode.loadInput:
    case opcode.move:
    case opcode.pow10:
    case opcode.signedDelta:
    case opcode.eqFixed:
    case opcode.require:
    case opcode.if:
    case opcode.else:
    case opcode.endif:
    case opcode.forEach:
    case opcode.breakIf:
    case opcode.accountMeta:
    case opcode.revalidateAccount:
    case opcode.bytesLen:
    case opcode.captureReturnData:
    case opcode.clock:
    case opcode.invoke:
    case opcode.invokeVaultSigned:
      return 1;
    case opcode.const:
      if (f1 <= constKind.pubkey) return 1;
      if (f1 <= constKind.bytes) return 2;
      return undefined;
    case opcode.alu64:
    case opcode.alu128:
    case opcode.cmp64:
    case opcode.cmp128:
      return (sub & ALU_FLAG_IMM_RHS) !== 0 ? 2 : 1;
    case opcode.mulDiv:
    case opcode.select:
    case opcode.repeat:
    case opcode.readAccount:
    case opcode.readBytes:
    case opcode.sliceBytes:
    case opcode.sha256:
    case opcode.verifyMerkle:
    case opcode.derivePda:
    case opcode.createPda:
    case opcode.ixMeta:
    case opcode.ixRead:
    case opcode.emit:
    case opcode.setReturnData:
    case opcode.readBoundParam:
    case opcode.readGrantState:
    case opcode.writeGrantState:
    case opcode.dutchBounty:
      return 2;
    case opcode.guardSignerGroup:
      return 3;
    default:
      return undefined;
  }
}

export interface ParsedProgramHeader {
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

export interface ParsedAccountConstraint {
  flags: number;
  addressIndex: number;
  ownerAIndex: number;
  ownerBIndex: number;
  minDataLen: number;
  discOffset: number;
  discBlobOffset: number;
  discLen: number;
}

export interface ParsedInputDescriptor {
  inputType: number;
  maxLen: number;
}

export interface ParsedCpiDescriptor {
  programAccount: number;
  accountGroup: number;
  accountStart: number;
  accountLen: number;
  segmentLen: number;
  segmentStart: number;
  maxDataLen: number;
}

export interface ParsedCpiAccountRecord {
  account: number;
  flags: number;
}

export interface ParsedDataSegment {
  kind: number;
  register: number;
  offset: number;
  len: number;
}

export interface ParsedInstruction {
  pc: number;
  words: number[];
}

export interface ParsedProgram {
  bytes: Uint8Array;
  header: ParsedProgramHeader;
  accounts: ParsedAccountConstraint[];
  inputs: ParsedInputDescriptor[];
  constsU64: bigint[];
  codeWords: Uint32Array;
  instructions: ParsedInstruction[];
  cpis: ParsedCpiDescriptor[];
  cpiAccounts: ParsedCpiAccountRecord[];
  segments: ParsedDataSegment[];
  pubkeys: Uint8Array[];
  blob: Uint8Array;
}

export interface CapabilityManifest {
  capFlags: number;
  worstCaseVmCu: number;
  maxExpandedCpis: number;
  maxCpiAccounts: number;
  maxSignerSlots: number;
  maxWritableSlots: number;
  pinnedCalleeCount: number;
  maxCpiDataLen: number;
  calleeSetHash: Uint8Array;
}

export function parseProgram(bytes: Uint8Array): ParsedProgram {
  if (bytes.length < PROGRAM_HEADER_LENGTH) throw new RangeError('Template program is truncated');
  if (
    bytes[0] !== TEMPLATE_PROGRAM_MAGIC[0] ||
    bytes[1] !== TEMPLATE_PROGRAM_MAGIC[1] ||
    bytes[2] !== TEMPLATE_PROGRAM_MAGIC[2] ||
    bytes[3] !== TEMPLATE_PROGRAM_MAGIC[3]
  ) {
    throw new TypeError('Invalid template program magic');
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = bytes[4]!;
  if (version !== TEMPLATE_PROGRAM_VERSION) throw new TypeError('Unsupported template program version');
  const flags = bytes[5]!;
  if ((flags & ~PROGRAM_FLAG_EMIT_EVENT) !== 0) throw new TypeError('Invalid template flags');

  const header: ParsedProgramHeader = {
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

  const expectedOffInputs = PROGRAM_HEADER_LENGTH + 16 * (header.fixedAccountCount + header.batchStride);
  const expectedOffConsts = expectedOffInputs + 4 * (header.fixedInputCount + header.rowInputCount);
  const expectedOffCode = expectedOffConsts + 8 * header.constU64Count;
  const expectedOffCpis = expectedOffCode + 4 * header.codeWordCount;
  const expectedOffCpiAccounts = expectedOffCpis + 12 * header.cpiCount;
  const expectedOffSegments = expectedOffCpiAccounts + 2 * header.cpiAccountCount;
  const expectedOffPubkeys = expectedOffSegments + 6 * header.dataSegmentCount;
  const expectedOffBlob = expectedOffPubkeys + 32 * header.pubkeyCount;
  const expectedLength = expectedOffBlob + header.blobLen;

  if (
    header.offInputs !== expectedOffInputs ||
    header.offConsts !== expectedOffConsts ||
    header.offCode !== expectedOffCode ||
    header.offCpis !== expectedOffCpis ||
    header.offCpiAccounts !== expectedOffCpiAccounts ||
    header.offSegments !== expectedOffSegments ||
    header.offPubkeys !== expectedOffPubkeys ||
    header.offBlob !== expectedOffBlob ||
    bytes.length !== expectedLength
  ) {
    throw new RangeError('Template section lengths do not match');
  }

  const accounts: ParsedAccountConstraint[] = [];
  for (let i = 0; i < header.fixedAccountCount + header.batchStride; i += 1) {
    const off = PROGRAM_HEADER_LENGTH + i * 16;
    if (bytes[off + 13] !== 0 || bytes[off + 14] !== 0 || bytes[off + 15] !== 0) {
      throw new TypeError('Invalid account constraint reserved bytes');
    }
    accounts.push({
      flags: bytes[off]!,
      addressIndex: bytes[off + 1]!,
      ownerAIndex: bytes[off + 2]!,
      ownerBIndex: bytes[off + 3]!,
      minDataLen: view.getUint32(off + 4, true),
      discOffset: view.getUint16(off + 8, true),
      discBlobOffset: view.getUint16(off + 10, true),
      discLen: bytes[off + 12]!,
    });
  }

  const inputs: ParsedInputDescriptor[] = [];
  for (let i = 0; i < header.fixedInputCount + header.rowInputCount; i += 1) {
    const off = header.offInputs + i * 4;
    if (bytes[off + 1] !== 0) throw new TypeError('Invalid input descriptor reserved bytes');
    inputs.push({ inputType: bytes[off]!, maxLen: view.getUint16(off + 2, true) });
  }

  const constsU64: bigint[] = [];
  for (let i = 0; i < header.constU64Count; i += 1) {
    constsU64.push(view.getBigUint64(header.offConsts + i * 8, true));
  }

  const codeWords = new Uint32Array(header.codeWordCount);
  for (let i = 0; i < header.codeWordCount; i += 1) {
    codeWords[i] = view.getUint32(header.offCode + i * 4, true);
  }

  const instructions: ParsedInstruction[] = [];
  for (let pc = 0; pc < header.codeWordCount; ) {
    const w0 = codeWords[pc]!;
    const len = instructionWordLen(w0);
    if (len === undefined || pc + len > header.codeWordCount) {
      throw new RangeError(`Invalid instruction at pc ${pc}`);
    }
    const words: number[] = [];
    for (let k = 0; k < len; k += 1) words.push(codeWords[pc + k]!);
    instructions.push({ pc, words });
    pc += len;
  }

  const cpis: ParsedCpiDescriptor[] = [];
  for (let i = 0; i < header.cpiCount; i += 1) {
    const off = header.offCpis + i * 12;
    if (bytes[off + 10] !== 0 || bytes[off + 11] !== 0) throw new TypeError('Invalid CPI reserved bytes');
    cpis.push({
      programAccount: bytes[off]!,
      accountGroup: bytes[off + 1]!,
      accountStart: view.getUint16(off + 2, true),
      accountLen: bytes[off + 4]!,
      segmentLen: bytes[off + 5]!,
      segmentStart: view.getUint16(off + 6, true),
      maxDataLen: view.getUint16(off + 8, true),
    });
  }

  const cpiAccounts: ParsedCpiAccountRecord[] = [];
  for (let i = 0; i < header.cpiAccountCount; i += 1) {
    const off = header.offCpiAccounts + i * 2;
    cpiAccounts.push({ account: bytes[off]!, flags: bytes[off + 1]! });
  }

  const segments: ParsedDataSegment[] = [];
  for (let i = 0; i < header.dataSegmentCount; i += 1) {
    const off = header.offSegments + i * 6;
    segments.push({
      kind: bytes[off]!,
      register: bytes[off + 1]!,
      offset: view.getUint16(off + 2, true),
      len: view.getUint16(off + 4, true),
    });
  }

  const pubkeys: Uint8Array[] = [];
  for (let i = 0; i < header.pubkeyCount; i += 1) {
    const off = header.offPubkeys + i * 32;
    pubkeys.push(bytes.slice(off, off + 32));
  }

  const blob = bytes.slice(header.offBlob, header.offBlob + header.blobLen);

  return {
    bytes,
    header,
    accounts,
    inputs,
    constsU64,
    codeWords,
    instructions,
    cpis,
    cpiAccounts,
    segments,
    pubkeys,
    blob,
  };
}

function accountConstraintAt(parsed: ParsedProgram, ref: number): ParsedAccountConstraint {
  const index = (ref & ITERATION_ACCOUNT_BIT) !== 0
    ? parsed.header.fixedAccountCount + (ref & ~ITERATION_ACCOUNT_BIT)
    : ref;
  const constraint = parsed.accounts[index];
  if (!constraint) throw new RangeError(`Account reference ${ref} out of bounds`);
  return constraint;
}

function equalBytes32(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) if (a[i] !== b[i]) return false;
  return true;
}

function compareBytes(a: Uint8Array, b: Uint8Array): number {
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i += 1) {
    if (a[i] !== b[i]) return a[i]! - b[i]!;
  }
  return a.length - b.length;
}

function dataSegmentMaxLen(segment: ParsedDataSegment, bytesMaxLens: readonly number[]): number {
  switch (segment.kind) {
    case dataSegmentKind.literal:
      return segment.len;
    case dataSegmentKind.u8:
    case dataSegmentKind.bool:
      return 1;
    case dataSegmentKind.u16:
      return 2;
    case dataSegmentKind.u32:
    case dataSegmentKind.i32:
      return 4;
    case dataSegmentKind.u64:
    case dataSegmentKind.i64:
      return 8;
    case dataSegmentKind.u128:
    case dataSegmentKind.i128:
      return 16;
    case dataSegmentKind.pubkey:
      return 32;
    case dataSegmentKind.bytes:
      return bytesMaxLens[segment.register] ?? MAX_RETURN_DATA_LENGTH;
    default:
      return 0;
  }
}

export interface ComputeManifestOptions {
  /** Ballista's own program ID bytes (for `CAP_NO_SELF_REENTRY`). */
  selfProgramId?: Uint8Array;
  /** Template creation flags (`TEMPLATE_FLAG_IMMUTABLE` mirrors into `CAP_IMMUTABLE`). */
  templateFlags?: number;
}

/** Default Ballista program ID (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`). */
const DEFAULT_BALLISTA_PROGRAM_ID = Uint8Array.of(
  0x99, 0x8f, 0xae, 0xb0, 0x31, 0x14, 0x66, 0x3e, 0x24, 0x08, 0x58, 0x32, 0x69, 0x84, 0x5f, 0x2c,
  0xfa, 0xb6, 0x0d, 0xd9, 0x1f, 0xd8, 0xc1, 0x3b, 0x17, 0x8f, 0x86, 0x0f, 0xf5, 0x23, 0x79, 0x92,
);

/**
 * Computes the `CapabilityManifest` and static worst-case VM CU for a parsed `BVM2` program,
 * mirroring `common/src/template/verify.rs` (§3.3, §3.4, §6.6).
 */
export function computeCapabilityManifest(
  parsed: ParsedProgram,
  options: ComputeManifestOptions = {},
): CapabilityManifest {
  const { header, accounts, inputs, instructions, cpis, cpiAccounts, segments, pubkeys } = parsed;
  const selfProgramId = options.selfProgramId ?? DEFAULT_BALLISTA_PROGRAM_ID;
  const templateFlags = options.templateFlags ?? 0;

  let allProgramsPinned = true;
  let allReadsPinned = true;
  let allReadsDiscriminated = true;
  let noSelfReentry = true;
  let noClockBranch = true;
  let usesClock = false;
  let noUnscannedGroups = true;
  let usesIntrospection = false;
  let usesEmit = (header.flags & PROGRAM_FLAG_EMIT_EVENT) !== 0;
  let usesReturnData = false;
  let usesVaultSigning = accounts.some((acc) => (acc.flags & ACCOUNT_VAULT_SIGNER) !== 0);
  let usesGrantState = false;
  let usesDutchBounty = false;

  // Check CPI programs & callee_set_hash.
  const calleeKeys: Uint8Array[] = [];
  for (const cpi of cpis) {
    const prog = accountConstraintAt(parsed, cpi.programAccount);
    if (prog.addressIndex === NO_INDEX) {
      allProgramsPinned = false;
      noSelfReentry = false;
    } else {
      const addr = pubkeys[prog.addressIndex]!;
      if (selfProgramId && equalBytes32(addr, selfProgramId)) noSelfReentry = false;
      if (!calleeKeys.some((k) => equalBytes32(k, addr))) calleeKeys.push(addr);
    }
  }

  let calleeSetHash: Uint8Array;
  let pinnedCalleeCount = 0;
  if (cpis.length === 0) {
    calleeSetHash = new Uint8Array(32);
  } else if (!allProgramsPinned) {
    calleeSetHash = new Uint8Array(32).fill(0xff);
  } else {
    calleeKeys.sort(compareBytes);
    pinnedCalleeCount = calleeKeys.length;
    const prefix = new TextEncoder().encode('BVM2_CALLEES');
    const buf = new Uint8Array(prefix.length + calleeKeys.length * 32);
    buf.set(prefix, 0);
    calleeKeys.forEach((key, idx) => buf.set(key, prefix.length + idx * 32));
    calleeSetHash = sha256(buf);
  }

  const noSignerDelegation = !cpiAccounts.some((acc) => (acc.flags & ACCOUNT_SIGNER) !== 0);
  const noDynamicWritable =
    !accounts.some((acc) => (acc.flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) &&
    !cpis.some((cpi) => cpi.accountGroup !== NO_INDEX);
  const strictReadonlyComplete = accounts.every(
    (acc) =>
      (acc.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0 ||
      (acc.flags & ACCOUNT_STRICT_READONLY) !== 0,
  );
  const zeroCpi = cpis.length === 0;

  let maxCpiAccounts = 0;
  let maxCpiDataLen = 0;
  for (const cpi of cpis) {
    maxCpiAccounts = Math.max(maxCpiAccounts, cpi.accountGroup !== NO_INDEX ? MAX_CPI_ACCOUNTS : cpi.accountLen);
    maxCpiDataLen = Math.max(maxCpiDataLen, cpi.maxDataLen);
  }

  const fixedSigners = accounts.slice(0, header.fixedAccountCount).filter((a) => (a.flags & ACCOUNT_SIGNER) !== 0).length;
  const rowSigners = accounts.slice(header.fixedAccountCount).filter((a) => (a.flags & ACCOUNT_SIGNER) !== 0).length;
  const maxSignerSlots = Math.min(MAX_RUNTIME_ACCOUNTS, fixedSigners + header.batchMaxIterations * rowSigners);

  const fixedWritables = accounts
    .slice(0, header.fixedAccountCount)
    .filter((a) => (a.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0).length;
  const rowWritables = accounts
    .slice(header.fixedAccountCount)
    .filter((a) => (a.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0).length;
  const maxWritableSlots = Math.min(MAX_RUNTIME_ACCOUNTS, fixedWritables + header.batchMaxIterations * rowWritables);

  // Map word PC -> instruction index for structured traversal.
  const pcToIdx = new Map<number, number>();
  instructions.forEach((inst, idx) => pcToIdx.set(inst.pc, idx));

  interface FlowState {
    bytesMaxLens: number[];
    taintW64: boolean[];
    taintW128: boolean[];
    taintPk: boolean[];
    taintBytes: boolean[];
    guardedPairs: Set<string>;
    grantStateClockTainted: boolean;
  }

  const cloneState = (s: FlowState): FlowState => ({
    bytesMaxLens: [...s.bytesMaxLens],
    taintW64: [...s.taintW64],
    taintW128: [...s.taintW128],
    taintPk: [...s.taintPk],
    taintBytes: [...s.taintBytes],
    guardedPairs: new Set(s.guardedPairs),
    grantStateClockTainted: s.grantStateClockTainted,
  });

  const joinState = (a: FlowState, b: FlowState): FlowState => ({
    bytesMaxLens: a.bytesMaxLens.map((v, i) => Math.max(v, b.bytesMaxLens[i] ?? 0)),
    taintW64: a.taintW64.map((v, i) => v || (b.taintW64[i] ?? false)),
    taintW128: a.taintW128.map((v, i) => v || (b.taintW128[i] ?? false)),
    taintPk: a.taintPk.map((v, i) => v || (b.taintPk[i] ?? false)),
    taintBytes: a.taintBytes.map((v, i) => v || (b.taintBytes[i] ?? false)),
    guardedPairs: new Set([...a.guardedPairs].filter((pair) => b.guardedPairs.has(pair))),
    grantStateClockTainted: a.grantStateClockTainted || b.grantStateClockTainted,
  });

  const getTaint = (state: FlowState, bank: number, reg: number): boolean => {
    if (bank === BANK_W64) return state.taintW64[reg] ?? false;
    if (bank === BANK_W128) return state.taintW128[reg] ?? false;
    if (bank === BANK_PK) return state.taintPk[reg] ?? false;
    return state.taintBytes[reg] ?? false;
  };
  const setTaint = (state: FlowState, bank: number, reg: number, value: boolean): void => {
    if (bank === BANK_W64) state.taintW64[reg] = value;
    else if (bank === BANK_W128) state.taintW128[reg] = value;
    else if (bank === BANK_PK) state.taintPk[reg] = value;
    else state.taintBytes[reg] = value;
  };

  const segmentsTainted = (state: FlowState, start: number, len: number): boolean => {
    for (let i = start; i < start + len; i += 1) {
      const seg = segments[i]!;
      if (seg.kind === dataSegmentKind.literal) continue;
      const bank =
        seg.kind === dataSegmentKind.u128 || seg.kind === dataSegmentKind.i128
          ? BANK_W128
          : seg.kind === dataSegmentKind.pubkey
            ? BANK_PK
            : seg.kind === dataSegmentKind.bytes
              ? BANK_BYTES
              : BANK_W64;
      if (getTaint(state, bank, seg.register)) return true;
    }
    return false;
  };

  const segmentsMaxBytes = (state: FlowState, start: number, len: number): number => {
    let total = 0;
    for (let i = start; i < start + len; i += 1) {
      total += dataSegmentMaxLen(segments[i]!, state.bytesMaxLens);
    }
    return total;
  };

  const analyzeRange = (
    startIdx: number,
    endIdx: number,
    state: FlowState,
  ): { cu: number; cpis: number; state: FlowState } => {
    let cu = 0;
    let expandedCpis = 0;
    let cur = state;

    for (let idx = startIdx; idx < endIdx; ) {
      const inst = instructions[idx]!;
      const w0 = inst.words[0]!;
      const w1 = inst.words[1] ?? 0;
      const op = w0 & 0xff;
      const [, f1, f2, f3] = unpackB4(w0);

      if (op === opcode.if) {
        if (cur.taintW64[f1]) noClockBranch = false;
        const skip = f2 | (f3 << 8);
        const branchEndPc = inst.pc + skip - 1;
        const branchEndIdx = pcToIdx.get(branchEndPc);
        if (branchEndIdx === undefined) throw new RangeError(`Invalid IF target at pc ${inst.pc}`);
        const branchEndOp = instructions[branchEndIdx]!.words[0]! & 0xff;

        const thenRes = analyzeRange(idx + 1, branchEndIdx, cloneState(cur));
        if (branchEndOp === opcode.else) {
          const [, , eLo, eHi] = unpackB4(instructions[branchEndIdx]!.words[0]!);
          const elseSkip = eLo | (eHi << 8);
          const endifPc = branchEndPc + elseSkip - 1;
          const endifIdx = pcToIdx.get(endifPc);
          if (endifIdx === undefined) throw new RangeError(`Invalid ELSE target at pc ${branchEndPc}`);
          const elseRes = analyzeRange(branchEndIdx + 1, endifIdx, cloneState(cur));
          cu += 30 + Math.max(thenRes.cu, elseRes.cu);
          expandedCpis += Math.max(thenRes.cpis, elseRes.cpis);
          cur = joinState(thenRes.state, elseRes.state);
          idx = endifIdx + 1;
        } else {
          cu += 30 + thenRes.cu;
          expandedCpis += thenRes.cpis;
          cur = joinState(thenRes.state, cur);
          idx = branchEndIdx + 1;
        }
        continue;
      }

      if (op === opcode.forEach || op === opcode.repeat) {
        let maxPasses: number;
        let bodyWords: number;
        if (op === opcode.forEach) {
          maxPasses = header.batchMaxIterations;
          bodyWords = f2 | (f3 << 8);
        } else {
          if (cur.taintW64[f1]) noClockBranch = false;
          maxPasses = f2;
          bodyWords = w1 & 0xffff;
        }
        const bodyEndPc = inst.pc + inst.words.length + bodyWords;
        const bodyEndIdx = bodyEndPc === header.codeWordCount ? instructions.length : pcToIdx.get(bodyEndPc);
        if (bodyEndIdx === undefined) throw new RangeError(`Invalid loop body end at pc ${inst.pc}`);

        const bodyInit = cloneState(cur);
        // Reset loop-local banks >= carryLimit.
        for (let r = header.carryLimitW64; r < header.regsW64; r += 1) bodyInit.taintW64[r] = false;
        for (let r = header.carryLimitW128; r < header.regsW128; r += 1) bodyInit.taintW128[r] = false;
        for (let r = header.carryLimitPk; r < header.regsPk; r += 1) bodyInit.taintPk[r] = false;
        for (let r = header.carryLimitBytes; r < header.regsBytes; r += 1) {
          bodyInit.taintBytes[r] = false;
          bodyInit.bytesMaxLens[r] = 0;
        }
        // Two-pass fixed point for taint propagation inside carried registers and grant state.
        const pass1 = analyzeRange(idx + 1, bodyEndIdx, cloneState(bodyInit));
        const pass2State = cloneState(bodyInit);
        for (let r = 0; r < header.carryLimitW64; r += 1) pass2State.taintW64[r] = pass2State.taintW64[r]! || pass1.state.taintW64[r]!;
        for (let r = 0; r < header.carryLimitW128; r += 1) pass2State.taintW128[r] = pass2State.taintW128[r]! || pass1.state.taintW128[r]!;
        for (let r = 0; r < header.carryLimitPk; r += 1) pass2State.taintPk[r] = pass2State.taintPk[r]! || pass1.state.taintPk[r]!;
        for (let r = 0; r < header.carryLimitBytes; r += 1) {
          pass2State.taintBytes[r] = pass2State.taintBytes[r]! || pass1.state.taintBytes[r]!;
        }
        pass2State.grantStateClockTainted = pass2State.grantStateClockTainted || pass1.state.grantStateClockTainted;
        const pass2 = analyzeRange(idx + 1, bodyEndIdx, pass2State);

        cu += 60 + maxPasses * (30 + Math.max(pass1.cu, pass2.cu));
        expandedCpis += maxPasses * pass1.cpis;
        // Loop might execute 0 times, so taint joins with pre-loop state and guardedPairs stays pre-loop.
        for (let r = 0; r < header.carryLimitW64; r += 1) cur.taintW64[r] = cur.taintW64[r]! || pass2.state.taintW64[r]!;
        for (let r = 0; r < header.carryLimitW128; r += 1) cur.taintW128[r] = cur.taintW128[r]! || pass2.state.taintW128[r]!;
        for (let r = 0; r < header.carryLimitPk; r += 1) cur.taintPk[r] = cur.taintPk[r]! || pass2.state.taintPk[r]!;
        for (let r = 0; r < header.carryLimitBytes; r += 1) cur.taintBytes[r] = cur.taintBytes[r]! || pass2.state.taintBytes[r]!;
        cur.grantStateClockTainted = cur.grantStateClockTainted || pass2.state.grantStateClockTainted;
        idx = bodyEndIdx;
        continue;
      }

      switch (op) {
        case opcode.loadInput: {
          const isRow = (f2 & ITERATION_ACCOUNT_BIT) !== 0;
          const desc = inputs[isRow ? header.fixedInputCount + (f2 & ~ITERATION_ACCOUNT_BIT) : f2]!;
          if (desc.inputType === inputTypeCode.bytes) {
            cur.bytesMaxLens[f1] = desc.maxLen;
            cur.taintBytes[f1] = false;
          } else if (desc.inputType === inputTypeCode.u128) {
            cur.taintW128[f1] = false;
          } else if (desc.inputType === inputTypeCode.pubkey) {
            cur.taintPk[f1] = false;
          } else {
            cur.taintW64[f1] = false;
          }
          cu += 30;
          break;
        }
        case opcode.const: {
          if (f1 === constKind.bytes) {
            cur.bytesMaxLens[f2] = (w1 >>> 16) & 0xffff;
            cur.taintBytes[f2] = false;
          } else if (f1 === constKind.u128 || f1 === constKind.i128) {
            cur.taintW128[f2] = false;
          } else if (f1 === constKind.pubkey) {
            cur.taintPk[f2] = false;
          } else {
            cur.taintW64[f2] = false;
          }
          cu += 30;
          break;
        }
        case opcode.move: {
          setTaint(cur, f1, f2, getTaint(cur, f1, f3));
          if (f1 === BANK_BYTES) cur.bytesMaxLens[f2] = cur.bytesMaxLens[f3] ?? 0;
          cu += 30;
          break;
        }
        case opcode.alu64: {
          const { dst, a, b, sub } = unpackR3(w0);
          const subOp = sub & 0x1f;
          const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
          const unary = subOp >= alu64Sub.boolNot;
          cur.taintW64[dst] = Boolean(cur.taintW64[a] || (!unary && !hasImm && cur.taintW64[b]));
          cu += 40;
          break;
        }
        case opcode.alu128: {
          const { dst, a, b, sub } = unpackR3(w0);
          const subOp = sub & 0x1f;
          const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
          if (subOp >= alu128Sub.castU64ToU128 && subOp <= alu128Sub.castI64ToI128) {
            cur.taintW128[dst] = Boolean(cur.taintW64[a]);
          } else if (subOp >= alu128Sub.castU128ToU64 && subOp <= alu128Sub.castI128ToU64) {
            cur.taintW64[dst] = Boolean(cur.taintW128[a]);
          } else if (subOp >= alu128Sub.castU128ToI128) {
            cur.taintW128[dst] = Boolean(cur.taintW128[a]);
          } else if (subOp === alu128Sub.shlU128 || subOp === alu128Sub.shrU128) {
            cur.taintW128[dst] = Boolean(cur.taintW128[a] || (!hasImm && cur.taintW64[b]));
          } else {
            cur.taintW128[dst] = Boolean(cur.taintW128[a] || (!hasImm && cur.taintW128[b]));
          }
          cu += 120;
          break;
        }
        case opcode.mulDiv: {
          const is128 = (f1 & MUL_DIV_FLAG_IS_U128) !== 0;
          const [bReg, cReg] = unpackB4(w1);
          const bank = is128 ? BANK_W128 : BANK_W64;
          setTaint(cur, bank, f2, getTaint(cur, bank, f3) || getTaint(cur, bank, bReg) || getTaint(cur, bank, cReg));
          cu += is128 ? 800 : 180;
          break;
        }
        case opcode.pow10: {
          const is64 = (f1 & POW10_FLAG_U64) !== 0;
          setTaint(cur, is64 ? BANK_W64 : BANK_W128, f2, Boolean(cur.taintW64[f3]));
          cu += is64 ? 40 : 120;
          break;
        }
        case opcode.signedDelta: {
          const { dst, a, b, sub } = unpackR3(w0);
          if (sub === signedDeltaMode.u64ToI64) {
            cur.taintW64[dst] = Boolean(cur.taintW64[a] || cur.taintW64[b]);
          } else if (sub === signedDeltaMode.u128ToI128) {
            cur.taintW128[dst] = Boolean(cur.taintW128[a] || cur.taintW128[b]);
          } else {
            cur.taintW128[dst] = Boolean(cur.taintW64[a] || cur.taintW64[b]);
          }
          cu += 40;
          break;
        }
        case opcode.cmp64: {
          const { dst, a, b, sub } = unpackR3(w0);
          const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
          cur.taintW64[dst] = Boolean(cur.taintW64[a] || (!hasImm && cur.taintW64[b]));
          cu += 40;
          break;
        }
        case opcode.cmp128: {
          const { dst, a, b, sub } = unpackR3(w0);
          const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
          cur.taintW64[dst] = Boolean(cur.taintW128[a] || (!hasImm && cur.taintW128[b]));
          cu += 120;
          break;
        }
        case opcode.eqFixed: {
          const { dst, a, b, sub } = unpackR3(w0);
          const isBytes = (sub & EQ_FIXED_FLAG_BYTES) !== 0;
          if (isBytes) {
            cur.taintW64[dst] = Boolean(cur.taintBytes[a] || cur.taintBytes[b]);
            cu += 40 + Math.floor(Math.max(cur.bytesMaxLens[a] ?? 0, cur.bytesMaxLens[b] ?? 0) / 4);
          } else {
            cur.taintW64[dst] = Boolean(cur.taintPk[a] || cur.taintPk[b]);
            cu += 40;
          }
          break;
        }
        case opcode.select: {
          const [tReg, fReg] = unpackB4(w1);
          setTaint(cur, f1, f2, Boolean(cur.taintW64[f3]) || getTaint(cur, f1, tReg) || getTaint(cur, f1, fReg));
          if (f1 === BANK_BYTES) cur.bytesMaxLens[f2] = Math.max(cur.bytesMaxLens[tReg] ?? 0, cur.bytesMaxLens[fReg] ?? 0);
          cu += 30;
          break;
        }
        case opcode.require:
        case opcode.endif:
          cu += 30;
          break;
        case opcode.breakIf:
          if (cur.taintW64[f1]) noClockBranch = false;
          cu += 30;
          break;
        case opcode.accountMeta: {
          if (f1 >= accountMetaSub.grantOwner && f1 <= accountMetaSub.grantMaxRuns) {
            usesGrantState = true;
          }
          if (
            f1 === accountMetaSub.key ||
            f1 === accountMetaSub.owner ||
            f1 === accountMetaSub.grantOwner ||
            f1 === accountMetaSub.grantDelegate ||
            f1 === accountMetaSub.grantCaller
          ) {
            cur.taintPk[f2] = false;
          } else {
            cur.taintW64[f2] = false;
          }
          cu += 80;
          break;
        }
        case opcode.readAccount: {
          const kind = f1 & 0x0f;
          const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
          const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
          const acct = accountConstraintAt(parsed, f3);
          if (acct.addressIndex === NO_INDEX && acct.ownerAIndex === NO_INDEX) allReadsPinned = false;
          if (acct.addressIndex === NO_INDEX && acct.discLen === 0) allReadsDiscriminated = false;
          const [offLo, , lenLo, lenHi] = unpackB4(w1);
          const t = Boolean((dynOff && cur.taintW64[offLo]) || (dynLen && cur.taintW64[lenLo]));
          if (kind === readKindCode.bytes) {
            cur.bytesMaxLens[f2] = dynLen ? MAX_RETURN_DATA_LENGTH : lenLo | (lenHi << 8);
            cur.taintBytes[f2] = t;
            cu += 120;
          } else if (kind === readKindCode.u128 || kind === readKindCode.i128) {
            cur.taintW128[f2] = t;
            cu += 90;
          } else if (kind === readKindCode.pubkey) {
            cur.taintPk[f2] = t;
            cu += 90;
          } else {
            cur.taintW64[f2] = t;
            cu += 90;
          }
          break;
        }
        case opcode.revalidateAccount:
          cu += 80;
          break;
        case opcode.readBytes: {
          const kind = f1 & 0x0f;
          const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
          const [offLo] = unpackB4(w1);
          const t = Boolean(cur.taintBytes[f3] || (dynOff && cur.taintW64[offLo]));
          if (kind === readKindCode.u128 || kind === readKindCode.i128) cur.taintW128[f2] = t;
          else if (kind === readKindCode.pubkey) cur.taintPk[f2] = t;
          else cur.taintW64[f2] = t;
          cu += 60;
          break;
        }
        case opcode.sliceBytes: {
          const dynOff = (f1 & SLICE_FLAG_DYN_OFFSET) !== 0;
          const dynLen = (f1 & SLICE_FLAG_DYN_LEN) !== 0;
          const [offLo, , lenLo, lenHi] = unpackB4(w1);
          const srcMax = cur.bytesMaxLens[f3] ?? MAX_RETURN_DATA_LENGTH;
          cur.bytesMaxLens[f2] = dynLen ? srcMax : Math.min(srcMax, lenLo | (lenHi << 8));
          cur.taintBytes[f2] = Boolean(
            cur.taintBytes[f3] || (dynOff && cur.taintW64[offLo]) || (dynLen && cur.taintW64[lenLo]),
          );
          cu += 60;
          break;
        }
        case opcode.bytesLen:
          cur.taintW64[f1] = Boolean(cur.taintBytes[f2]);
          cu += 30;
          break;
        case opcode.captureReturnData:
          usesReturnData = true;
          cur.bytesMaxLens[f1] = MAX_RETURN_DATA_LENGTH;
          cur.taintBytes[f1] = false;
          cu += 250;
          break;
        case opcode.sha256: {
          const segStart = w1 & 0xffff;
          const maxBytes = segmentsMaxBytes(cur, segStart, f2);
          cur.taintPk[f1] = segmentsTainted(cur, segStart, f2);
          cu += 200 + maxBytes;
          break;
        }
        case opcode.verifyMerkle: {
          const positional = (f1 & MERKLE_FLAG_POSITIONAL) !== 0;
          const [rootPk, proofBytes] = unpackB4(w1);
          const proofMax = cur.bytesMaxLens[proofBytes] ?? MAX_RETURN_DATA_LENGTH;
          const maxLevels = positional
            ? Math.min(31, Math.floor(proofMax / 33))
            : Math.min(32, Math.floor(proofMax / 32));
          cur.taintW64[f2] = Boolean(cur.taintPk[f3] || cur.taintPk[rootPk] || cur.taintBytes[proofBytes]);
          cu += 150 + 280 * maxLevels;
          break;
        }
        case opcode.derivePda:
        case opcode.createPda: {
          const prog = accountConstraintAt(parsed, f3);
          if (prog.addressIndex === NO_INDEX) allProgramsPinned = false;
          const segStart = w1 & 0xffff;
          const segLen = (w1 >>> 16) & 0xff;
          const bumpReg = (w1 >>> 24) & 0xff;
          cur.taintPk[f2] =
            segmentsTainted(cur, segStart, segLen) ||
            (op === opcode.createPda && Boolean(cur.taintW64[bumpReg]));
          cu += op === opcode.createPda ? 600 : 5_000;
          break;
        }
        case opcode.clock:
          usesClock = true;
          cur.taintW64[f2] = true;
          cu += 80;
          break;
        case opcode.ixMeta: {
          usesIntrospection = true;
          const [ixReg, posReg] = unpackB4(w1);
          const usesIx = f1 >= ixMetaSub.program;
          const usesPos = f1 === ixMetaSub.acctKey || f1 === ixMetaSub.acctFlags;
          const t = Boolean((usesIx && cur.taintW64[ixReg]) || (usesPos && cur.taintW64[posReg]));
          if (f1 === ixMetaSub.program || f1 === ixMetaSub.acctKey) cur.taintPk[f2] = t;
          else cur.taintW64[f2] = t;
          cu += 150;
          break;
        }
        case opcode.ixRead: {
          usesIntrospection = true;
          const kind = f1 & 0x0f;
          const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
          const [ixReg, offReg, lenLo, lenHi] = unpackB4(w1);
          const t = Boolean(cur.taintW64[ixReg] || cur.taintW64[offReg] || (dynLen && cur.taintW64[lenLo]));
          if (kind === readKindCode.bytes) {
            cur.bytesMaxLens[f2] = dynLen ? MAX_RETURN_DATA_LENGTH : lenLo | (lenHi << 8);
            cur.taintBytes[f2] = t;
          } else if (kind === readKindCode.u128 || kind === readKindCode.i128) {
            cur.taintW128[f2] = t;
          } else if (kind === readKindCode.pubkey) {
            cur.taintPk[f2] = t;
          } else {
            cur.taintW64[f2] = t;
          }
          cu += 150;
          break;
        }
        case opcode.invoke:
        case opcode.invokeVaultSigned: {
          const isVaultSigned = op === opcode.invokeVaultSigned;
          if (isVaultSigned) usesVaultSigning = true;
          if (f2 !== NO_INDEX && cur.taintW64[f2]) noClockBranch = false;
          const cpi = cpis[f1]!;
          if (cpi.accountGroup !== NO_INDEX) {
            for (let a = cpi.accountStart; a < cpi.accountStart + cpi.accountLen; a += 1) {
              const rec = cpiAccounts[a]!;
              if ((rec.flags & (ACCOUNT_SIGNER | ACCOUNT_VAULT_SIGNER)) !== 0) {
                if (!cur.guardedPairs.has(`${cpi.accountGroup}:${rec.account}`)) {
                  noUnscannedGroups = false;
                }
              }
            }
          }
          expandedCpis += 1;
          cu += isVaultSigned ? 1_800 : 1_500;
          break;
        }
        case opcode.readBoundParam: {
          usesGrantState = true;
          const kind = f1 & 0x0f;
          const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
          const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
          const [offLo, , lenLo, lenHi] = unpackB4(w1);
          const t = Boolean((dynOff && cur.taintW64[offLo]) || (dynLen && cur.taintW64[lenLo]));
          if (kind === readKindCode.bytes) {
            cur.bytesMaxLens[f2] = dynLen ? MAX_BOUND_PARAMS_BYTES : lenLo | (lenHi << 8);
            cur.taintBytes[f2] = t;
          } else if (kind === readKindCode.u128 || kind === readKindCode.i128) {
            cur.taintW128[f2] = t;
          } else if (kind === readKindCode.pubkey) {
            cur.taintPk[f2] = t;
          } else {
            cur.taintW64[f2] = t;
          }
          cu += 60;
          break;
        }
        case opcode.readGrantState: {
          usesGrantState = true;
          const kind = f1 & 0x0f;
          const t = cur.grantStateClockTainted;
          if (kind === readKindCode.u128 || kind === readKindCode.i128) cur.taintW128[f2] = t;
          else if (kind === readKindCode.pubkey) cur.taintPk[f2] = t;
          else cur.taintW64[f2] = t;
          cu += 60;
          break;
        }
        case opcode.writeGrantState: {
          usesGrantState = true;
          const kind = f1 & 0x0f;
          const srcBank =
            kind === readKindCode.u128 || kind === readKindCode.i128
              ? BANK_W128
              : kind === readKindCode.pubkey
                ? BANK_PK
                : BANK_W64;
          if (getTaint(cur, srcBank, f2)) cur.grantStateClockTainted = true;
          cu += 70;
          break;
        }
        case opcode.dutchBounty: {
          usesClock = true;
          usesDutchBounty = true;
          if ((f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) === 0) usesGrantState = true;
          cur.taintW64[f2] = true;
          cu += 260;
          break;
        }
        case opcode.guardSignerGroup: {
          if ((f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) === 0) {
            cur.guardedPairs.add(`${f2}:${f3}`);
          }
          cu += 5_270;
          break;
        }
        case opcode.emit: {
          usesEmit = true;
          const segStart = w1 & 0xffff;
          cu += 300 + segmentsMaxBytes(cur, segStart, f2);
          break;
        }
        case opcode.setReturnData: {
          usesReturnData = true;
          const segStart = w1 & 0xffff;
          cu += 300 + segmentsMaxBytes(cur, segStart, f2);
          break;
        }
        default:
          break;
      }

      idx += 1;
    }

    return { cu, cpis: expandedCpis, state: cur };
  };

  const initialState: FlowState = {
    bytesMaxLens: new Array<number>(header.regsBytes).fill(0),
    taintW64: new Array<boolean>(header.regsW64).fill(false),
    taintW128: new Array<boolean>(header.regsW128).fill(false),
    taintPk: new Array<boolean>(header.regsPk).fill(false),
    taintBytes: new Array<boolean>(header.regsBytes).fill(false),
    guardedPairs: new Set<string>(),
    grantStateClockTainted: false,
  };

  const baseCu = 600 + 40 * (header.fixedAccountCount + header.batchStride * header.batchMaxIterations);
  const body = analyzeRange(0, instructions.length, initialState);
  const worstCaseVmCu = baseCu + body.cu;

  let capFlags = 0;
  if (allProgramsPinned) capFlags |= capabilityFlag.allProgramsPinned;
  if (allReadsPinned) capFlags |= capabilityFlag.allReadsPinned;
  if (allReadsDiscriminated) capFlags |= capabilityFlag.allReadsDiscriminated;
  if (zeroCpi || (allProgramsPinned && noSelfReentry)) capFlags |= capabilityFlag.noSelfReentry;
  if (noClockBranch) capFlags |= capabilityFlag.noClockBranch;
  if (!usesClock) capFlags |= capabilityFlag.noClock;
  if (noUnscannedGroups) capFlags |= capabilityFlag.noUnscannedGroups;
  if (noSignerDelegation) capFlags |= capabilityFlag.noSignerDelegation;
  if (noDynamicWritable) capFlags |= capabilityFlag.noDynamicWritable;
  if (strictReadonlyComplete) capFlags |= capabilityFlag.strictReadonlyComplete;
  if (zeroCpi) capFlags |= capabilityFlag.zeroCpi;
  if ((templateFlags & TEMPLATE_FLAG_IMMUTABLE) !== 0) capFlags |= capabilityFlag.immutable;
  if ((capFlags & CAP_VAULT_ELIGIBLE_REQUIREMENTS) === CAP_VAULT_ELIGIBLE_REQUIREMENTS) {
    capFlags |= capabilityFlag.vaultEligible;
  }

  if (!noUnscannedGroups) capFlags |= capabilityFlag.forwardsUnscannedGroup;
  if (!noSignerDelegation) capFlags |= capabilityFlag.delegatesSignerToCpi;
  if (usesIntrospection) capFlags |= capabilityFlag.usesIntrospection;
  if (usesClock) capFlags |= capabilityFlag.usesClock;
  if (usesEmit) capFlags |= capabilityFlag.usesEmit;
  if (usesReturnData) capFlags |= capabilityFlag.usesReturnData;
  if (header.batchStride > 0) capFlags |= capabilityFlag.hasBatch;
  if (header.accountGroupCount > 0) capFlags |= capabilityFlag.hasGroups;
  if (usesVaultSigning) capFlags |= capabilityFlag.usesVaultSigning;
  if (usesGrantState) capFlags |= capabilityFlag.usesGrantState;
  if (usesDutchBounty) capFlags |= capabilityFlag.usesDutchBounty;

  return {
    capFlags: capFlags >>> 0,
    worstCaseVmCu,
    maxExpandedCpis: body.cpis,
    maxCpiAccounts,
    maxSignerSlots,
    maxWritableSlots,
    pinnedCalleeCount,
    maxCpiDataLen,
    calleeSetHash,
  };
}
