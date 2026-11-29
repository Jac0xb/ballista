import { encodeBase58 } from './base58.js';
import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  ALU_FLAG_IMM_RHS,
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  CMP_FLAG_BOOL,
  CMP_FLAG_IMM_RHS,
  CMP_FLAG_SIGNED,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  EQ_FIXED_FLAG_BYTES,
  EQ_FIXED_FLAG_NE,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
  ITERATION_ACCOUNT_BIT,
  MERKLE_FLAG_POSITIONAL,
  MUL_DIV_FLAG_IS_U128,
  MUL_DIV_FLAG_ROUND_UP,
  NO_INDEX,
  POW10_FLAG_U64,
  PROGRAM_FLAG_EMIT_EVENT,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
  accountMetaSub,
  alu128Sub,
  alu64Sub,
  capabilityFlag,
  clockSub,
  cmpCondition,
  computeCapabilityManifest,
  constKind,
  dataSegmentKind,
  inputTypeCode,
  ixMetaSub,
  opcode,
  parseProgram,
  readKindCode,
  signedDeltaMode,
  unpackB4,
  unpackR3,
  type CapabilityManifest,
  type ComputeManifestOptions,
  type ParsedProgram,
} from './wire.js';

export interface BankStats {
  w64: number;
  w128: number;
  pk: number;
  bytes: number;
}

export interface TemplateInspection {
  payloadBytes: number;
  fixedAccounts: number;
  batchStride: number;
  batchMaxIterations: number;
  batchMinIterations: number;
  inputs: number;
  rowInputs: number;
  accountGroups: number;
  /** Total declared registers across all four typed banks. */
  registers: number;
  banks: BankStats;
  carryLimits: BankStats;
  constsU64: number;
  codeWords: number;
  instructions: number;
  cpis: number;
  pubkeys: number;
  blobBytes: number;
  maxExpandedCpis: number;
  maxCpiAccounts: number;
  maxCpiDataLength: number;
  maxSignerSlots: number;
  maxWritableSlots: number;
  pinnedCalleeCount: number;
  pinnedCallees: string[];
  calleeSetHash: string;
  capFlags: number;
  worstCaseVmCu: number;
  emitEvent: boolean;
}

const hex = (bytes: Uint8Array) => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');
const hex2 = (n: number) => `0x${n.toString(16).padStart(2, '0')}`;
const hex8 = (n: number) => `0x${(n >>> 0).toString(16).padStart(8, '0')}`;

/** Inspects a compiled `BVM2` payload, decoding its header, `CapabilityManifest`, pinned callees, and static WC-CU. */
export function inspectTemplate(bytes: Uint8Array, options: ComputeManifestOptions = {}): TemplateInspection {
  const parsed = parseProgram(bytes);
  const manifest = computeCapabilityManifest(parsed, options);
  const { header } = parsed;

  const pinnedCallees: string[] = [];
  if (manifest.pinnedCalleeCount > 0) {
    const seen = new Set<string>();
    const raw: Uint8Array[] = [];
    for (const cpi of parsed.cpis) {
      const idx = (cpi.programAccount & ITERATION_ACCOUNT_BIT) !== 0
        ? header.fixedAccountCount + (cpi.programAccount & ~ITERATION_ACCOUNT_BIT)
        : cpi.programAccount;
      const acct = parsed.accounts[idx]!;
      if (acct.addressIndex !== NO_INDEX) {
        const pk = parsed.pubkeys[acct.addressIndex]!;
        const keyHex = hex(pk);
        if (!seen.has(keyHex)) {
          seen.add(keyHex);
          raw.push(pk);
        }
      }
    }
    raw.sort((a, b) => {
      for (let i = 0; i < 32; i += 1) if (a[i] !== b[i]) return a[i]! - b[i]!;
      return 0;
    });
    for (const pk of raw) pinnedCallees.push(encodeBase58(pk));
  }

  return {
    payloadBytes: bytes.length,
    fixedAccounts: header.fixedAccountCount,
    batchStride: header.batchStride,
    batchMaxIterations: header.batchMaxIterations,
    batchMinIterations: header.batchMinIterations,
    inputs: header.fixedInputCount,
    rowInputs: header.rowInputCount,
    accountGroups: header.accountGroupCount,
    registers: header.regsW64 + header.regsW128 + header.regsPk + header.regsBytes,
    banks: {
      w64: header.regsW64,
      w128: header.regsW128,
      pk: header.regsPk,
      bytes: header.regsBytes,
    },
    carryLimits: {
      w64: header.carryLimitW64,
      w128: header.carryLimitW128,
      pk: header.carryLimitPk,
      bytes: header.carryLimitBytes,
    },
    constsU64: header.constU64Count,
    codeWords: header.codeWordCount,
    instructions: parsed.instructions.length,
    cpis: header.cpiCount,
    pubkeys: header.pubkeyCount,
    blobBytes: header.blobLen,
    maxExpandedCpis: manifest.maxExpandedCpis,
    maxCpiAccounts: manifest.maxCpiAccounts,
    maxCpiDataLength: manifest.maxCpiDataLen,
    maxSignerSlots: manifest.maxSignerSlots,
    maxWritableSlots: manifest.maxWritableSlots,
    pinnedCalleeCount: manifest.pinnedCalleeCount,
    pinnedCallees,
    calleeSetHash: hex(manifest.calleeSetHash),
    capFlags: manifest.capFlags,
    worstCaseVmCu: manifest.worstCaseVmCu,
    emitEvent: (header.flags & PROGRAM_FLAG_EMIT_EVENT) !== 0,
  };
}

function regName(bank: number, r: number): string {
  if (bank === BANK_W64) return `w${r}`;
  if (bank === BANK_W128) return `q${r}`;
  if (bank === BANK_PK) return `k${r}`;
  return `b${r}`;
}

function acctRefName(ref: number): string {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? `r${ref & ~ITERATION_ACCOUNT_BIT}` : `a${ref}`;
}

function inputRefName(ref: number): string {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? `ri${ref & ~ITERATION_ACCOUNT_BIT}` : `i${ref}`;
}

const INPUT_TYPE_NAMES: Readonly<Record<number, string>> = {
  [inputTypeCode.bool]: 'bool',
  [inputTypeCode.u8]: 'u8',
  [inputTypeCode.u16]: 'u16',
  [inputTypeCode.u32]: 'u32',
  [inputTypeCode.i32]: 'i32',
  [inputTypeCode.u64]: 'u64',
  [inputTypeCode.i64]: 'i64',
  [inputTypeCode.u128]: 'u128',
  [inputTypeCode.pubkey]: 'pubkey',
  [inputTypeCode.bytes]: 'bytes',
};

const READ_KIND_NAMES: Readonly<Record<number, string>> = {
  [readKindCode.bool]: 'bool',
  [readKindCode.u8]: 'u8',
  [readKindCode.u16]: 'u16',
  [readKindCode.u32]: 'u32',
  [readKindCode.i32]: 'i32',
  [readKindCode.u64]: 'u64',
  [readKindCode.i64]: 'i64',
  [readKindCode.u128]: 'u128',
  [readKindCode.i128]: 'i128',
  [readKindCode.pubkey]: 'pubkey',
  [readKindCode.bytes]: 'bytes',
};

const ALU64_NAMES: Readonly<Record<number, string>> = {
  [alu64Sub.addU64]: 'ADD_U64',
  [alu64Sub.subU64]: 'SUB_U64',
  [alu64Sub.mulU64]: 'MUL_U64',
  [alu64Sub.divU64]: 'DIV_U64',
  [alu64Sub.remU64]: 'REM_U64',
  [alu64Sub.minU64]: 'MIN_U64',
  [alu64Sub.maxU64]: 'MAX_U64',
  [alu64Sub.shlU64]: 'SHL_U64',
  [alu64Sub.shrU64]: 'SHR_U64',
  [alu64Sub.bitAndU64]: 'BIT_AND_U64',
  [alu64Sub.bitOrU64]: 'BIT_OR_U64',
  [alu64Sub.bitXorU64]: 'BIT_XOR_U64',
  [alu64Sub.addI64]: 'ADD_I64',
  [alu64Sub.subI64]: 'SUB_I64',
  [alu64Sub.mulI64]: 'MUL_I64',
  [alu64Sub.divI64]: 'DIV_I64',
  [alu64Sub.remI64]: 'REM_I64',
  [alu64Sub.minI64]: 'MIN_I64',
  [alu64Sub.maxI64]: 'MAX_I64',
  [alu64Sub.boolAnd]: 'BOOL_AND',
  [alu64Sub.boolOr]: 'BOOL_OR',
  [alu64Sub.boolNot]: 'BOOL_NOT',
  [alu64Sub.castU64ToI64]: 'CAST_U64_TO_I64',
  [alu64Sub.castI64ToU64]: 'CAST_I64_TO_U64',
  [alu64Sub.negI64]: 'NEG_I64',
  [alu64Sub.absI64]: 'ABS_I64',
};

const ALU128_NAMES: Readonly<Record<number, string>> = {
  [alu128Sub.addU128]: 'ADD_U128',
  [alu128Sub.subU128]: 'SUB_U128',
  [alu128Sub.mulU128]: 'MUL_U128',
  [alu128Sub.divU128]: 'DIV_U128',
  [alu128Sub.remU128]: 'REM_U128',
  [alu128Sub.minU128]: 'MIN_U128',
  [alu128Sub.maxU128]: 'MAX_U128',
  [alu128Sub.shlU128]: 'SHL_U128',
  [alu128Sub.shrU128]: 'SHR_U128',
  [alu128Sub.bitAndU128]: 'BIT_AND_U128',
  [alu128Sub.bitOrU128]: 'BIT_OR_U128',
  [alu128Sub.bitXorU128]: 'BIT_XOR_U128',
  [alu128Sub.addI128]: 'ADD_I128',
  [alu128Sub.subI128]: 'SUB_I128',
  [alu128Sub.mulI128]: 'MUL_I128',
  [alu128Sub.divI128]: 'DIV_I128',
  [alu128Sub.remI128]: 'REM_I128',
  [alu128Sub.minI128]: 'MIN_I128',
  [alu128Sub.maxI128]: 'MAX_I128',
  [alu128Sub.castU64ToU128]: 'CAST_U64_TO_U128',
  [alu128Sub.castI64ToU128]: 'CAST_I64_TO_U128',
  [alu128Sub.castU64ToI128]: 'CAST_U64_TO_I128',
  [alu128Sub.castI64ToI128]: 'CAST_I64_TO_I128',
  [alu128Sub.castU128ToU64]: 'CAST_U128_TO_U64',
  [alu128Sub.castU128ToI64]: 'CAST_U128_TO_I64',
  [alu128Sub.castI128ToI64]: 'CAST_I128_TO_I64',
  [alu128Sub.castI128ToU64]: 'CAST_I128_TO_U64',
  [alu128Sub.castU128ToI128]: 'CAST_U128_TO_I128',
  [alu128Sub.castI128ToU128]: 'CAST_I128_TO_U128',
  [alu128Sub.negI128]: 'NEG_I128',
  [alu128Sub.absI128]: 'ABS_I128',
};

const CMP_NAMES = ['EQ', 'NE', 'LT', 'LTE', 'GT', 'GTE'] as const;

const ACCT_META_NAMES: Readonly<Record<number, string>> = {
  [accountMetaSub.key]: 'KEY',
  [accountMetaSub.owner]: 'OWNER',
  [accountMetaSub.lamports]: 'LAMPORTS',
  [accountMetaSub.dataLen]: 'DATA_LEN',
  [accountMetaSub.isEmpty]: 'IS_EMPTY',
  [accountMetaSub.isWritable]: 'IS_WRITABLE',
  [accountMetaSub.loopIndex]: 'LOOP_INDEX',
  [accountMetaSub.groupLen]: 'GROUP_LEN',
  [accountMetaSub.grantOwner]: 'GRANT_OWNER',
  [accountMetaSub.grantDelegate]: 'GRANT_DELEGATE',
  [accountMetaSub.grantCaller]: 'GRANT_CALLER',
  [accountMetaSub.grantReadySlot]: 'GRANT_READY_SLOT',
  [accountMetaSub.grantExpiryTs]: 'GRANT_EXPIRY_TS',
  [accountMetaSub.grantRunsUsed]: 'GRANT_RUNS_USED',
  [accountMetaSub.grantMaxRuns]: 'GRANT_MAX_RUNS',
};

const CAPABILITY_FLAG_NAMES: readonly (readonly [number, string])[] = [
  [capabilityFlag.allProgramsPinned, 'CAP_ALL_PROGRAMS_PINNED'],
  [capabilityFlag.allReadsPinned, 'CAP_ALL_READS_PINNED'],
  [capabilityFlag.allReadsDiscriminated, 'CAP_ALL_READS_DISCRIMINATED'],
  [capabilityFlag.noSelfReentry, 'CAP_NO_SELF_REENTRY'],
  [capabilityFlag.noClockBranch, 'CAP_NO_CLOCK_BRANCH'],
  [capabilityFlag.noClock, 'CAP_NO_CLOCK'],
  [capabilityFlag.noUnscannedGroups, 'CAP_NO_UNSCANNED_GROUPS'],
  [capabilityFlag.noSignerDelegation, 'CAP_NO_SIGNER_DELEGATION'],
  [capabilityFlag.noDynamicWritable, 'CAP_NO_DYNAMIC_WRITABLE'],
  [capabilityFlag.strictReadonlyComplete, 'CAP_STRICT_READONLY_COMPLETE'],
  [capabilityFlag.zeroCpi, 'CAP_ZERO_CPI'],
  [capabilityFlag.immutable, 'CAP_IMMUTABLE'],
  [capabilityFlag.vaultEligible, 'CAP_VAULT_ELIGIBLE'],
  [capabilityFlag.forwardsUnscannedGroup, 'CAP_FORWARDS_UNSCANNED_GROUP'],
  [capabilityFlag.delegatesSignerToCpi, 'CAP_DELEGATES_SIGNER_TO_CPI'],
  [capabilityFlag.usesIntrospection, 'CAP_USES_INTROSPECTION'],
  [capabilityFlag.usesClock, 'CAP_USES_CLOCK'],
  [capabilityFlag.usesEmit, 'CAP_USES_EMIT'],
  [capabilityFlag.usesReturnData, 'CAP_USES_RETURN_DATA'],
  [capabilityFlag.hasBatch, 'CAP_HAS_BATCH'],
  [capabilityFlag.hasGroups, 'CAP_HAS_GROUPS'],
  [capabilityFlag.usesVaultSigning, 'CAP_USES_VAULT_SIGNING'],
  [capabilityFlag.usesGrantState, 'CAP_USES_GRANT_STATE'],
  [capabilityFlag.usesDutchBounty, 'CAP_USES_DUTCH_BOUNTY'],
];

/** Returns human-readable `CAP_*` names for every active bit in a `CapabilityManifest.capFlags` word. */
export function formatCapabilityFlags(capFlags: number): string[] {
  const names: string[] = [];
  for (const [bit, name] of CAPABILITY_FLAG_NAMES) {
    if ((capFlags & bit) !== 0) names.push(name);
  }
  return names;
}

const CLOCK_NAMES: Readonly<Record<number, string>> = {
  [clockSub.slot]: 'SLOT',
  [clockSub.unixTimestamp]: 'UNIX_TIMESTAMP',
  [clockSub.epoch]: 'EPOCH',
};

const IX_META_NAMES: Readonly<Record<number, string>> = {
  [ixMetaSub.count]: 'COUNT',
  [ixMetaSub.currentIdx]: 'CURRENT_IDX',
  [ixMetaSub.program]: 'PROGRAM',
  [ixMetaSub.acctCount]: 'ACCT_COUNT',
  [ixMetaSub.acctKey]: 'ACCT_KEY',
  [ixMetaSub.acctFlags]: 'ACCT_FLAGS',
  [ixMetaSub.dataLen]: 'DATA_LEN',
};

function formatAccountFlags(flags: number): string {
  const parts: string[] = [];
  if ((flags & ACCOUNT_SIGNER) !== 0) parts.push('S');
  if ((flags & ACCOUNT_VAULT_SIGNER) !== 0) parts.push('VS');
  if ((flags & ACCOUNT_WRITABLE) !== 0) parts.push('W');
  if ((flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) parts.push('DW');
  if ((flags & ACCOUNT_STRICT_READONLY) !== 0) parts.push('SRO');
  if ((flags & ACCOUNT_EXECUTABLE) !== 0) parts.push('X');
  return parts.length > 0 ? parts.join('|') : '-';
}

function formatSegment(seg: ParsedProgram['segments'][number]): string {
  switch (seg.kind) {
    case dataSegmentKind.literal:
      return `lit(${seg.offset}+${seg.len})`;
    case dataSegmentKind.u8:
      return `u8(w${seg.register})`;
    case dataSegmentKind.u16:
      return `u16(w${seg.register})`;
    case dataSegmentKind.u32:
      return `u32(w${seg.register})`;
    case dataSegmentKind.i32:
      return `i32(w${seg.register})`;
    case dataSegmentKind.u64:
      return `u64(w${seg.register})`;
    case dataSegmentKind.i64:
      return `i64(w${seg.register})`;
    case dataSegmentKind.u128:
      return `u128(q${seg.register})`;
    case dataSegmentKind.i128:
      return `i128(q${seg.register})`;
    case dataSegmentKind.pubkey:
      return `pk(k${seg.register})`;
    case dataSegmentKind.bool:
      return `bool(w${seg.register})`;
    case dataSegmentKind.bytes:
      return `bytes(b${seg.register})`;
    default:
      return `seg?${seg.kind}`;
  }
}

function readDstReg(kind: number, reg: number): string {
  if (kind === readKindCode.u128 || kind === readKindCode.i128) return `q${reg}`;
  if (kind === readKindCode.pubkey) return `k${reg}`;
  if (kind === readKindCode.bytes) return `b${reg}`;
  return `w${reg}`;
}

function formatInstruction(parsed: ParsedProgram, inst: ParsedProgram['instructions'][number]): string {
  const w0 = inst.words[0]!;
  const w1 = inst.words[1] ?? 0;
  const w2 = inst.words[2] ?? 0;
  const op = w0 & 0xff;
  const [, f1, f2, f3] = unpackB4(w0);

  switch (op) {
    case opcode.loadInput: {
      const isRow = (f2 & ITERATION_ACCOUNT_BIT) !== 0;
      const desc = parsed.inputs[isRow ? parsed.header.fixedInputCount + (f2 & ~ITERATION_ACCOUNT_BIT) : f2];
      const dst =
        desc?.inputType === inputTypeCode.u128
          ? `q${f1}`
          : desc?.inputType === inputTypeCode.pubkey
            ? `k${f1}`
            : desc?.inputType === inputTypeCode.bytes
              ? `b${f1}`
              : `w${f1}`;
      return `LOAD_INPUT ${dst}, ${inputRefName(f2)}`;
    }
    case opcode.const: {
      if (f1 === constKind.bool) return `CONST_BOOL w${f2}, ${f3 !== 0}`;
      if (f1 === constKind.u64) return `CONST_U64 w${f2}, c${f3}`;
      if (f1 === constKind.i64) return `CONST_I64 w${f2}, c${f3}`;
      if (f1 === constKind.pubkey) return `CONST_PUBKEY k${f2}, pk${f3}`;
      const off = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xffff;
      if (f1 === constKind.u128) return `CONST_U128 q${f2}, blob[${off}..${off + len}]`;
      if (f1 === constKind.i128) return `CONST_I128 q${f2}, blob[${off}..${off + len}]`;
      return `CONST_BYTES b${f2}, blob[${off}..${off + len}]`;
    }
    case opcode.move:
      return `MOVE ${regName(f1, f2)}, ${regName(f1, f3)}`;
    case opcode.alu64: {
      const { dst, a, b, sub } = unpackR3(w0);
      const subOp = sub & 0x1f;
      const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      const name = ALU64_NAMES[subOp] ?? `ALU64_${subOp}`;
      if (subOp >= alu64Sub.boolNot) return `${name} w${dst}, w${a}`;
      const isSigned = subOp >= alu64Sub.addI64 && subOp <= alu64Sub.maxI64;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `w${b}`;
      return `${name} w${dst}, w${a}, ${rhs}`;
    }
    case opcode.alu128: {
      const { dst, a, b, sub } = unpackR3(w0);
      const subOp = sub & 0x1f;
      const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      const name = ALU128_NAMES[subOp] ?? `ALU128_${subOp}`;
      if (subOp >= alu128Sub.castU64ToU128 && subOp <= alu128Sub.castI64ToI128) return `${name} q${dst}, w${a}`;
      if (subOp >= alu128Sub.castU128ToU64 && subOp <= alu128Sub.castI128ToU64) return `${name} w${dst}, q${a}`;
      if (subOp >= alu128Sub.castU128ToI128) return `${name} q${dst}, q${a}`;
      if (subOp === alu128Sub.shlU128 || subOp === alu128Sub.shrU128) {
        return `${name} q${dst}, q${a}, ${hasImm ? `${w1 >>> 0}` : `w${b}`}`;
      }
      const isSigned = subOp >= alu128Sub.addI128 && subOp <= alu128Sub.maxI128;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `q${b}`;
      return `${name} q${dst}, q${a}, ${rhs}`;
    }
    case opcode.mulDiv: {
      const is128 = (f1 & MUL_DIV_FLAG_IS_U128) !== 0;
      const up = (f1 & MUL_DIV_FLAG_ROUND_UP) !== 0;
      const [b, c] = unpackB4(w1);
      const p = is128 ? 'q' : 'w';
      return `${up ? 'MUL_DIV_CEIL' : 'MUL_DIV'}_${is128 ? 'U128' : 'U64'} ${p}${f2}, ${p}${f3}, ${p}${b}, ${p}${c}`;
    }
    case opcode.pow10: {
      const is64 = (f1 & POW10_FLAG_U64) !== 0;
      return `POW10_${is64 ? 'U64' : 'U128'} ${is64 ? 'w' : 'q'}${f2}, w${f3}`;
    }
    case opcode.signedDelta: {
      const { dst, a, b, sub } = unpackR3(w0);
      if (sub === signedDeltaMode.u64ToI64) return `SIGNED_DELTA_U64_I64 w${dst}, w${a}, w${b}`;
      if (sub === signedDeltaMode.u64ToI128) return `SIGNED_DELTA_U64_I128 q${dst}, w${a}, w${b}`;
      if (sub === signedDeltaMode.i64ToI128) return `SIGNED_DELTA_I64_I128 q${dst}, w${a}, w${b}`;
      return `SIGNED_DELTA_U128_I128 q${dst}, q${a}, q${b}`;
    }
    case opcode.cmp64: {
      const { dst, a, b, sub } = unpackR3(w0);
      const cc = CMP_NAMES[sub & 0x7] ?? '?';
      const isBool = (sub & CMP_FLAG_BOOL) !== 0;
      const isSigned = (sub & CMP_FLAG_SIGNED) !== 0;
      const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
      const suffix = isBool ? 'BOOL' : isSigned ? 'I64' : 'U64';
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `w${b}`;
      return `CMP_${cc}_${suffix} w${dst}, w${a}, ${rhs}`;
    }
    case opcode.cmp128: {
      const { dst, a, b, sub } = unpackR3(w0);
      const cc = CMP_NAMES[sub & 0x7] ?? '?';
      const isSigned = (sub & CMP_FLAG_SIGNED) !== 0;
      const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `q${b}`;
      return `CMP_${cc}_${isSigned ? 'I128' : 'U128'} w${dst}, q${a}, ${rhs}`;
    }
    case opcode.eqFixed: {
      const { dst, a, b, sub } = unpackR3(w0);
      const isBytes = (sub & EQ_FIXED_FLAG_BYTES) !== 0;
      const isNe = (sub & EQ_FIXED_FLAG_NE) !== 0;
      const p = isBytes ? 'b' : 'k';
      return `${isNe ? 'NE' : 'EQ'}_${isBytes ? 'BYTES' : 'PK'} w${dst}, ${p}${a}, ${p}${b}`;
    }
    case opcode.select: {
      const [tReg, fReg] = unpackB4(w1);
      return `SELECT ${regName(f1, f2)}, w${f3}, ${regName(f1, tReg)}, ${regName(f1, fReg)}`;
    }
    case opcode.require:
      return `REQUIRE w${f1}`;
    case opcode.if:
      return `IF w${f1}, skip=${f2 | (f3 << 8)}`;
    case opcode.else:
      return `ELSE skip=${f2 | (f3 << 8)}`;
    case opcode.endif:
      return 'ENDIF';
    case opcode.forEach:
      return `FOREACH words=${f2 | (f3 << 8)}`;
    case opcode.repeat:
      return `REPEAT w${f1}, max=${f2}, words=${w1 & 0xffff}`;
    case opcode.breakIf:
      return `BREAK_IF w${f1}`;
    case opcode.accountMeta: {
      const name = ACCT_META_NAMES[f1] ?? `META_${f1}`;
      if (f1 >= accountMetaSub.grantOwner && f1 <= accountMetaSub.grantMaxRuns) {
        const dst =
          f1 === accountMetaSub.grantOwner ||
          f1 === accountMetaSub.grantDelegate ||
          f1 === accountMetaSub.grantCaller
            ? `k${f2}`
            : `w${f2}`;
        return `${name} ${dst}`;
      }
      const dst = f1 === accountMetaSub.key || f1 === accountMetaSub.owner ? `k${f2}` : `w${f2}`;
      if (f1 === accountMetaSub.loopIndex) return `LOOP_INDEX ${dst}`;
      if (f1 === accountMetaSub.groupLen) return `GROUP_LEN ${dst}, g${f3}`;
      return `ACCOUNT_${name} ${dst}, ${acctRefName(f3)}`;
    }
    case opcode.readAccount: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === readKindCode.bytes) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `READ_ACCOUNT_BYTES b${f2}, ${acctRefName(f3)}, off=${offStr}, len=${lenStr}`;
      }
      return `READ_ACCOUNT_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, ${acctRefName(f3)}, off=${offStr}`;
    }
    case opcode.revalidateAccount:
      return `REVALIDATE_ACCOUNT ${acctRefName(f1)}`;
    case opcode.readBytes: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const [offLo, offHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      return `READ_BYTES_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, b${f3}, off=${offStr}`;
    }
    case opcode.sliceBytes: {
      const dynOff = (f1 & SLICE_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & SLICE_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
      return `SLICE_BYTES b${f2}, b${f3}, off=${offStr}, len=${lenStr}`;
    }
    case opcode.bytesLen:
      return `BYTES_LEN w${f1}, b${f2}`;
    case opcode.captureReturnData:
      return `CAPTURE_RETURN_DATA b${f1}, prog=${f2 === NO_INDEX ? 'last' : acctRefName(f2)}`;
    case opcode.sha256: {
      const start = w1 & 0xffff;
      return `SHA256 k${f1}, segs[${start}..${start + f2}]`;
    }
    case opcode.verifyMerkle: {
      const mode = (f1 & MERKLE_FLAG_POSITIONAL) !== 0 ? 'positional' : 'sorted';
      const [rootPk, proofBytes] = unpackB4(w1);
      return `VERIFY_MERKLE(${mode}) w${f2}, leaf=k${f3}, root=k${rootPk}, proof=b${proofBytes}`;
    }
    case opcode.derivePda: {
      const start = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xff;
      return `DERIVE_PDA k${f2}, prog=${acctRefName(f3)}, seeds[${start}..${start + len}]`;
    }
    case opcode.createPda: {
      const start = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xff;
      const bump = (w1 >>> 24) & 0xff;
      return `CREATE_PDA k${f2}, prog=${acctRefName(f3)}, seeds[${start}..${start + len}], bump=w${bump}`;
    }
    case opcode.clock:
      return `CLOCK_${CLOCK_NAMES[f1] ?? f1} w${f2}`;
    case opcode.ixMeta: {
      const [ixReg, posReg] = unpackB4(w1);
      const name = IX_META_NAMES[f1] ?? `IX_META_${f1}`;
      const dst = f1 === ixMetaSub.program || f1 === ixMetaSub.acctKey ? `k${f2}` : `w${f2}`;
      if (f1 === ixMetaSub.count || f1 === ixMetaSub.currentIdx) return `IX_${name} ${dst}, ${acctRefName(f3)}`;
      if (f1 === ixMetaSub.acctKey || f1 === ixMetaSub.acctFlags) {
        return `IX_${name} ${dst}, ${acctRefName(f3)}, ix=w${ixReg}, pos=w${posReg}`;
      }
      return `IX_${name} ${dst}, ${acctRefName(f3)}, ix=w${ixReg}`;
    }
    case opcode.ixRead: {
      const kind = f1 & 0x0f;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [ixReg, offReg, lenLo, lenHi] = unpackB4(w1);
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === readKindCode.bytes) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `IX_READ_BYTES b${f2}, ${acctRefName(f3)}, ix=w${ixReg}, off=w${offReg}, len=${lenStr}`;
      }
      return `IX_READ_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, ${acctRefName(f3)}, ix=w${ixReg}, off=w${offReg}`;
    }
    case opcode.invoke:
      return f2 === NO_INDEX ? `INVOKE cpi${f1}` : `INVOKE cpi${f1}, when=w${f2}`;
    case opcode.guardSignerGroup: {
      const flags: string[] = [];
      if ((f1 & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) !== 0) flags.push('sorted_unique');
      if ((f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) !== 0) flags.push('allow_signer_writable');
      const mask = (BigInt(w2 >>> 0) << 32n) | BigInt(w1 >>> 0);
      return `GUARD_SIGNER_GROUP g${f2}, signer=${acctRefName(f3)}, allowed=0x${mask.toString(16)}${flags.length ? `, flags=${flags.join('|')}` : ''}`;
    }
    case opcode.emit: {
      const start = w1 & 0xffff;
      return `EMIT segs[${start}..${start + f2}]`;
    }
    case opcode.setReturnData: {
      const start = w1 & 0xffff;
      return `SET_RETURN_DATA segs[${start}..${start + f2}]`;
    }
    case opcode.invokeVaultSigned:
      return f2 === NO_INDEX ? `INVOKE_VAULT_SIGNED cpi${f1}` : `INVOKE_VAULT_SIGNED cpi${f1}, when=w${f2}`;
    case opcode.readBoundParam: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === readKindCode.bytes) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `READ_BOUND_PARAM_BYTES b${f2}, off=${offStr}, len=${lenStr}`;
      }
      return `READ_BOUND_PARAM_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, off=${offStr}`;
    }
    case opcode.readGrantState: {
      const kind = f1 & 0x0f;
      const [offLo, offHi] = unpackB4(w1);
      const off = offLo | (offHi << 8);
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      return `READ_GRANT_STATE_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, off=${off}`;
    }
    case opcode.writeGrantState: {
      const kind = f1 & 0x0f;
      const [offLo, offHi] = unpackB4(w1);
      const off = offLo | (offHi << 8);
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      return `WRITE_GRANT_STATE_${kindName.toUpperCase()} off=${off}, ${readDstReg(kind, f2)}`;
    }
    case opcode.dutchBounty: {
      const [maxReg, durReg, readyReg] = unpackB4(w1);
      const readyStr = (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) !== 0 ? `w${readyReg}` : 'grant';
      return `DUTCH_BOUNTY w${f2}, min=w${f3}, max=w${maxReg}, dur=w${durReg}, ready=${readyStr}`;
    }
    default:
      return `UNKNOWN_${op}`;
  }
}

/**
 * Deterministic human-readable `BVM2` disassembler matching `/tmp/bvm2-spec.md` §10.
 */
export function disassembleTemplate(bytes: Uint8Array, manifest?: CapabilityManifest): string {
  const parsed = parseProgram(bytes);
  const { header } = parsed;
  const lines: string[] = [];

  lines.push(
    `; BVM2 v${header.version} flags=${hex2(header.flags)} ` +
      `banks(w64=${header.regsW64}/carry=${header.carryLimitW64}, ` +
      `w128=${header.regsW128}/carry=${header.carryLimitW128}, ` +
      `pk=${header.regsPk}/carry=${header.carryLimitPk}, ` +
      `bytes=${header.regsBytes}/carry=${header.carryLimitBytes}) ` +
      `batch(stride=${header.batchStride}, min=${header.batchMinIterations}, max=${header.batchMaxIterations}) ` +
      `groups=${header.accountGroupCount}`,
  );

  if (manifest) {
    lines.push(
      `; MANIFEST caps=${hex8(manifest.capFlags)} wc_cu=${manifest.worstCaseVmCu} ` +
        `max_cpis=${manifest.maxExpandedCpis} max_cpi_accts=${manifest.maxCpiAccounts} ` +
        `callees=${manifest.pinnedCalleeCount} hash=${hex(manifest.calleeSetHash)}`,
    );
  }

  lines.push('ACCOUNTS:');
  for (let i = 0; i < parsed.accounts.length; i += 1) {
    const a = parsed.accounts[i]!;
    const slot = i < header.fixedAccountCount ? `a${i}` : `r${i - header.fixedAccountCount}`;
    const parts = [`flags=${formatAccountFlags(a.flags)}`];
    if (a.addressIndex !== NO_INDEX) parts.push(`addr=pk${a.addressIndex}`);
    if (a.ownerAIndex !== NO_INDEX) {
      parts.push(
        a.ownerBIndex !== NO_INDEX ? `owners=[pk${a.ownerAIndex},pk${a.ownerBIndex}]` : `owners=[pk${a.ownerAIndex}]`,
      );
    }
    if (a.minDataLen > 0) parts.push(`min_len=${a.minDataLen}`);
    if (a.discLen > 0) {
      const discHex = hex(parsed.blob.subarray(a.discBlobOffset, a.discBlobOffset + a.discLen));
      parts.push(`disc@${a.discOffset}=${discHex}`);
    }
    lines.push(`  ${slot}: ${parts.join(' ')}`);
  }

  lines.push('INPUTS:');
  for (let i = 0; i < parsed.inputs.length; i += 1) {
    const inp = parsed.inputs[i]!;
    const slot = i < header.fixedInputCount ? `i${i}` : `ri${i - header.fixedInputCount}`;
    const typeName =
      inp.inputType === inputTypeCode.bytes
        ? `bytes(${inp.maxLen})`
        : (INPUT_TYPE_NAMES[inp.inputType] ?? `type${inp.inputType}`);
    lines.push(`  ${slot}: ${typeName}`);
  }

  lines.push('CONSTS:');
  for (let i = 0; i < parsed.constsU64.length; i += 1) {
    lines.push(`  c${i} = 0x${parsed.constsU64[i]!.toString(16)}`);
  }

  lines.push('PUBKEYS:');
  for (let i = 0; i < parsed.pubkeys.length; i += 1) {
    lines.push(`  pk${i} = ${encodeBase58(parsed.pubkeys[i]!)}`);
  }

  lines.push('CODE:');
  const loopEnds: number[] = [];
  let indentLevel = 0;
  for (const inst of parsed.instructions) {
    while (loopEnds.length > 0 && inst.pc >= loopEnds.at(-1)!) {
      loopEnds.pop();
      indentLevel = Math.max(0, indentLevel - 1);
    }
    const op = inst.words[0]! & 0xff;
    if (op === opcode.else || op === opcode.endif) {
      indentLevel = Math.max(0, indentLevel - 1);
    }
    const pcStr = String(inst.pc).padStart(4, '0');
    const indent = '  '.repeat(indentLevel);
    lines.push(`  ${pcStr}: ${indent}${formatInstruction(parsed, inst)}`);
    if (op === opcode.if || op === opcode.else) {
      indentLevel += 1;
    } else if (op === opcode.forEach) {
      const [, , lo, hi] = unpackB4(inst.words[0]!);
      loopEnds.push(inst.pc + 1 + (lo | (hi << 8)));
      indentLevel += 1;
    } else if (op === opcode.repeat) {
      const bodyWords = (inst.words[1] ?? 0) & 0xffff;
      loopEnds.push(inst.pc + 2 + bodyWords);
      indentLevel += 1;
    }
  }

  lines.push('CPIS:');
  for (let i = 0; i < parsed.cpis.length; i += 1) {
    const cpi = parsed.cpis[i]!;
    const groupStr = cpi.accountGroup === NO_INDEX ? 'none' : `g${cpi.accountGroup}`;
    const acctList = parsed.cpiAccounts
      .slice(cpi.accountStart, cpi.accountStart + cpi.accountLen)
      .map((rec) => `${acctRefName(rec.account)}(${formatAccountFlags(rec.flags)})`)
      .join(',');
    const segList = parsed.segments
      .slice(cpi.segmentStart, cpi.segmentStart + cpi.segmentLen)
      .map(formatSegment)
      .join(',');
    lines.push(
      `  cpi${i}: prog=${acctRefName(cpi.programAccount)} group=${groupStr} max_data=${cpi.maxDataLen} ` +
        `accounts=[${acctList}] segments=[${segList}]`,
    );
  }

  return `${lines.join('\n')}\n`;
}
