/**
 * Canonical deterministic `BVM2` disassembler (§10, §13.6), byte-for-byte identical to
 * `common/src/template/disassemble.rs` and `clients/js/src/disassemble.ts`.
 */

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  ALU128_CAST_I128_TO_U64,
  ALU128_CAST_I64_TO_I128,
  ALU128_CAST_U128_TO_I128,
  ALU128_CAST_U128_TO_U64,
  ALU128_CAST_U64_TO_U128,
  ALU128_ADD_I128,
  ALU128_MAX_I128,
  ALU128_NAMES,
  ALU128_SHL_U128,
  ALU128_SHR_U128,
  ALU64_ADD_I64,
  ALU64_BOOL_NOT,
  ALU64_MAX_I64,
  ALU64_NAMES,
  ALU_FLAG_IMM_RHS,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  CLOCK_NAMES,
  CMP_FLAG_BOOL,
  CMP_FLAG_IMM_RHS,
  CMP_FLAG_SIGNED,
  CMP_NAMES,
  CONST_BOOL,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  DATA_LITERAL,
  DATA_REG_BOOL,
  DATA_REG_BYTES,
  DATA_REG_I128,
  DATA_REG_I32,
  DATA_REG_I64,
  DATA_REG_PUBKEY,
  DATA_REG_U128,
  DATA_REG_U16,
  DATA_REG_U32,
  DATA_REG_U64,
  DATA_REG_U8,
  DELTA_I64_TO_I128,
  DELTA_U64_TO_I128,
  DELTA_U64_TO_I64,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  EQ_FIXED_FLAG_BYTES,
  EQ_FIXED_FLAG_NE,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
  INPUT_BYTES,
  INPUT_PUBKEY,
  INPUT_TYPE_NAMES,
  INPUT_U128,
  ITERATION_ACCOUNT_BIT,
  IX_META_ACCT_FLAGS,
  IX_META_ACCT_KEY,
  IX_META_COUNT,
  IX_META_CURRENT_IDX,
  IX_META_NAMES,
  IX_META_PROGRAM,
  MERKLE_FLAG_POSITIONAL,
  META_GRANT_CALLER,
  META_GRANT_DELEGATE,
  META_GRANT_OWNER,
  META_GROUP_LEN,
  META_KEY,
  META_LOOP_INDEX,
  META_NAMES,
  META_OWNER,
  MUL_DIV_FLAG_IS_U128,
  MUL_DIV_FLAG_ROUND_UP,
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
  POW10_FLAG_U64,
  READ_BYTES,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_I128,
  READ_KIND_NAMES,
  READ_PUBKEY,
  READ_U128,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
} from './constants.js';
import { encodeBase58, hexEncode } from './crypto.js';
import { type CapabilityManifest, type DataSegment, type ParsedInstruction, type ParsedProgram, parseProgram, unpackB4, unpackR3 } from './wire.js';

const hex2 = (n: number) => `0x${n.toString(16).padStart(2, '0')}`;
const hex8 = (n: number) => `0x${(n >>> 0).toString(16).padStart(8, '0')}`;

export function regName(bank: number, r: number): string {
  if (bank === BANK_W64) return `w${r}`;
  if (bank === BANK_W128) return `q${r}`;
  if (bank === BANK_PK) return `k${r}`;
  return `b${r}`;
}

export function acctRefName(ref: number): string {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? `r${ref & ~ITERATION_ACCOUNT_BIT}` : `a${ref}`;
}

export function inputRefName(ref: number): string {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? `ri${ref & ~ITERATION_ACCOUNT_BIT}` : `i${ref}`;
}

export function formatAccountFlags(flags: number): string {
  const parts: string[] = [];
  if ((flags & ACCOUNT_SIGNER) !== 0) parts.push('S');
  if ((flags & ACCOUNT_VAULT_SIGNER) !== 0) parts.push('VS');
  if ((flags & ACCOUNT_WRITABLE) !== 0) parts.push('W');
  if ((flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) parts.push('DW');
  if ((flags & ACCOUNT_STRICT_READONLY) !== 0) parts.push('SRO');
  if ((flags & ACCOUNT_EXECUTABLE) !== 0) parts.push('X');
  return parts.length > 0 ? parts.join('|') : '-';
}

export function formatSegment(seg: DataSegment): string {
  switch (seg.kind) {
    case DATA_LITERAL:
      return `lit(${seg.offset}+${seg.len})`;
    case DATA_REG_U8:
      return `u8(w${seg.register})`;
    case DATA_REG_U16:
      return `u16(w${seg.register})`;
    case DATA_REG_U32:
      return `u32(w${seg.register})`;
    case DATA_REG_I32:
      return `i32(w${seg.register})`;
    case DATA_REG_U64:
      return `u64(w${seg.register})`;
    case DATA_REG_I64:
      return `i64(w${seg.register})`;
    case DATA_REG_U128:
      return `u128(q${seg.register})`;
    case DATA_REG_I128:
      return `i128(q${seg.register})`;
    case DATA_REG_PUBKEY:
      return `pk(k${seg.register})`;
    case DATA_REG_BOOL:
      return `bool(w${seg.register})`;
    case DATA_REG_BYTES:
      return `bytes(b${seg.register})`;
    default:
      return `seg?${seg.kind}`;
  }
}

function readDstReg(kind: number, reg: number): string {
  if (kind === READ_U128 || kind === READ_I128) return `q${reg}`;
  if (kind === READ_PUBKEY) return `k${reg}`;
  if (kind === READ_BYTES) return `b${reg}`;
  return `w${reg}`;
}

/** Formats a single decoded instruction (mnemonic + typed operands). */
export function formatInstruction(parsed: ParsedProgram, inst: Pick<ParsedInstruction, 'words'>): string {
  const w0 = inst.words[0]!;
  const w1 = inst.words[1] ?? 0;
  const w2 = inst.words[2] ?? 0;
  const [op, f1, f2, f3] = unpackB4(w0);
  switch (op) {
    case OP_LOAD_INPUT: {
      const isRow = (f2 & ITERATION_ACCOUNT_BIT) !== 0;
      const desc = parsed.inputs[isRow ? parsed.header.fixedInputCount + (f2 & ~ITERATION_ACCOUNT_BIT) : f2];
      const dst =
        desc?.inputType === INPUT_U128 ? `q${f1}` : desc?.inputType === INPUT_PUBKEY ? `k${f1}` : desc?.inputType === INPUT_BYTES ? `b${f1}` : `w${f1}`;
      return `LOAD_INPUT ${dst}, ${inputRefName(f2)}`;
    }
    case OP_CONST: {
      if (f1 === CONST_BOOL) return `CONST_BOOL w${f2}, ${f3 !== 0}`;
      if (f1 === CONST_U64) return `CONST_U64 w${f2}, c${f3}`;
      if (f1 === CONST_I64) return `CONST_I64 w${f2}, c${f3}`;
      if (f1 === CONST_PUBKEY) return `CONST_PUBKEY k${f2}, pk${f3}`;
      const off = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xffff;
      if (f1 === CONST_U128) return `CONST_U128 q${f2}, blob[${off}..${off + len}]`;
      if (f1 === CONST_I128) return `CONST_I128 q${f2}, blob[${off}..${off + len}]`;
      return `CONST_BYTES b${f2}, blob[${off}..${off + len}]`;
    }
    case OP_MOVE:
      return `MOVE ${regName(f1, f2)}, ${regName(f1, f3)}`;
    case OP_ALU_64: {
      const { dst, a, b, sub } = unpackR3(w0);
      const subOp = sub & 0x1f;
      const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      const name = ALU64_NAMES[subOp] ?? `ALU64_${subOp}`;
      if (subOp >= ALU64_BOOL_NOT) return `${name} w${dst}, w${a}`;
      const isSigned = subOp >= ALU64_ADD_I64 && subOp <= ALU64_MAX_I64;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `w${b}`;
      return `${name} w${dst}, w${a}, ${rhs}`;
    }
    case OP_ALU_128: {
      const { dst, a, b, sub } = unpackR3(w0);
      const subOp = sub & 0x1f;
      const hasImm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      const name = ALU128_NAMES[subOp] ?? `ALU128_${subOp}`;
      if (subOp >= ALU128_CAST_U64_TO_U128 && subOp <= ALU128_CAST_I64_TO_I128) return `${name} q${dst}, w${a}`;
      if (subOp >= ALU128_CAST_U128_TO_U64 && subOp <= ALU128_CAST_I128_TO_U64) return `${name} w${dst}, q${a}`;
      if (subOp >= ALU128_CAST_U128_TO_I128) return `${name} q${dst}, q${a}`;
      if (subOp === ALU128_SHL_U128 || subOp === ALU128_SHR_U128) return `${name} q${dst}, q${a}, ${hasImm ? `${w1 >>> 0}` : `w${b}`}`;
      const isSigned = subOp >= ALU128_ADD_I128 && subOp <= ALU128_MAX_I128;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `q${b}`;
      return `${name} q${dst}, q${a}, ${rhs}`;
    }
    case OP_MUL_DIV: {
      const is128 = (f1 & MUL_DIV_FLAG_IS_U128) !== 0;
      const up = (f1 & MUL_DIV_FLAG_ROUND_UP) !== 0;
      const [b, c] = unpackB4(w1);
      const p = is128 ? 'q' : 'w';
      return `${up ? 'MUL_DIV_CEIL' : 'MUL_DIV'}_${is128 ? 'U128' : 'U64'} ${p}${f2}, ${p}${f3}, ${p}${b}, ${p}${c}`;
    }
    case OP_POW10: {
      const is64 = (f1 & POW10_FLAG_U64) !== 0;
      return `POW10_${is64 ? 'U64' : 'U128'} ${is64 ? 'w' : 'q'}${f2}, w${f3}`;
    }
    case OP_SIGNED_DELTA: {
      const { dst, a, b, sub } = unpackR3(w0);
      if (sub === DELTA_U64_TO_I64) return `SIGNED_DELTA_U64_I64 w${dst}, w${a}, w${b}`;
      if (sub === DELTA_U64_TO_I128) return `SIGNED_DELTA_U64_I128 q${dst}, w${a}, w${b}`;
      if (sub === DELTA_I64_TO_I128) return `SIGNED_DELTA_I64_I128 q${dst}, w${a}, w${b}`;
      return `SIGNED_DELTA_U128_I128 q${dst}, q${a}, q${b}`;
    }
    case OP_CMP_64: {
      const { dst, a, b, sub } = unpackR3(w0);
      const cc = CMP_NAMES[sub & 0x7] ?? '?';
      const isBool = (sub & CMP_FLAG_BOOL) !== 0;
      const isSigned = (sub & CMP_FLAG_SIGNED) !== 0;
      const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
      const suffix = isBool ? 'BOOL' : isSigned ? 'I64' : 'U64';
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `w${b}`;
      return `CMP_${cc}_${suffix} w${dst}, w${a}, ${rhs}`;
    }
    case OP_CMP_128: {
      const { dst, a, b, sub } = unpackR3(w0);
      const cc = CMP_NAMES[sub & 0x7] ?? '?';
      const isSigned = (sub & CMP_FLAG_SIGNED) !== 0;
      const hasImm = (sub & CMP_FLAG_IMM_RHS) !== 0;
      const rhs = hasImm ? (isSigned ? `${w1 | 0}` : `${w1 >>> 0}`) : `q${b}`;
      return `CMP_${cc}_${isSigned ? 'I128' : 'U128'} w${dst}, q${a}, ${rhs}`;
    }
    case OP_EQ_FIXED: {
      const { dst, a, b, sub } = unpackR3(w0);
      const isBytes = (sub & EQ_FIXED_FLAG_BYTES) !== 0;
      const isNe = (sub & EQ_FIXED_FLAG_NE) !== 0;
      const p = isBytes ? 'b' : 'k';
      return `${isNe ? 'NE' : 'EQ'}_${isBytes ? 'BYTES' : 'PK'} w${dst}, ${p}${a}, ${p}${b}`;
    }
    case OP_SELECT: {
      const [tReg, fReg] = unpackB4(w1);
      return `SELECT ${regName(f1, f2)}, w${f3}, ${regName(f1, tReg)}, ${regName(f1, fReg)}`;
    }
    case OP_REQUIRE:
      return `REQUIRE w${f1}`;
    case OP_IF:
      return `IF w${f1}, skip=${f2 | (f3 << 8)}`;
    case OP_ELSE:
      return `ELSE skip=${f2 | (f3 << 8)}`;
    case OP_ENDIF:
      return 'ENDIF';
    case OP_FOREACH:
      return `FOREACH words=${f2 | (f3 << 8)}`;
    case OP_REPEAT:
      return `REPEAT w${f1}, max=${f2}, words=${w1 & 0xffff}`;
    case OP_BREAK_IF:
      return `BREAK_IF w${f1}`;
    case OP_ACCOUNT_META: {
      const name = META_NAMES[f1] ?? `META_${f1}`;
      const isPk = f1 === META_KEY || f1 === META_OWNER || f1 === META_GRANT_OWNER || f1 === META_GRANT_DELEGATE || f1 === META_GRANT_CALLER;
      const dst = isPk ? `k${f2}` : `w${f2}`;
      if (f1 === META_LOOP_INDEX) return `LOOP_INDEX ${dst}`;
      if (f1 === META_GROUP_LEN) return `GROUP_LEN ${dst}, g${f3}`;
      if (f1 >= META_GRANT_OWNER) return `${name} ${dst}`;
      return `ACCOUNT_${name} ${dst}, ${acctRefName(f3)}`;
    }
    case OP_READ_ACCOUNT: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === READ_BYTES) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `READ_ACCOUNT_BYTES b${f2}, ${acctRefName(f3)}, off=${offStr}, len=${lenStr}`;
      }
      return `READ_ACCOUNT_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, ${acctRefName(f3)}, off=${offStr}`;
    }
    case OP_REVALIDATE_ACCOUNT:
      return `REVALIDATE_ACCOUNT ${acctRefName(f1)}`;
    case OP_READ_BYTES: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const [offLo, offHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      return `READ_BYTES_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, b${f3}, off=${offStr}`;
    }
    case OP_SLICE_BYTES: {
      const dynOff = (f1 & SLICE_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & SLICE_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
      return `SLICE_BYTES b${f2}, b${f3}, off=${offStr}, len=${lenStr}`;
    }
    case OP_BYTES_LEN:
      return `BYTES_LEN w${f1}, b${f2}`;
    case OP_CAPTURE_RETURN_DATA:
      return `CAPTURE_RETURN_DATA b${f1}, prog=${f2 === NO_INDEX ? 'last' : acctRefName(f2)}`;
    case OP_SHA256: {
      const start = w1 & 0xffff;
      return `SHA256 k${f1}, segs[${start}..${start + f2}]`;
    }
    case OP_VERIFY_MERKLE: {
      const mode = (f1 & MERKLE_FLAG_POSITIONAL) !== 0 ? 'positional' : 'sorted';
      const [rootPk, proofBytes] = unpackB4(w1);
      return `VERIFY_MERKLE(${mode}) w${f2}, leaf=k${f3}, root=k${rootPk}, proof=b${proofBytes}`;
    }
    case OP_DERIVE_PDA: {
      const start = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xff;
      return `DERIVE_PDA k${f2}, prog=${acctRefName(f3)}, seeds[${start}..${start + len}]`;
    }
    case OP_CREATE_PDA: {
      const start = w1 & 0xffff;
      const len = (w1 >>> 16) & 0xff;
      const bump = (w1 >>> 24) & 0xff;
      return `CREATE_PDA k${f2}, prog=${acctRefName(f3)}, seeds[${start}..${start + len}], bump=w${bump}`;
    }
    case OP_CLOCK:
      return `CLOCK_${CLOCK_NAMES[f1] ?? f1} w${f2}`;
    case OP_IX_META: {
      const [ixReg, posReg] = unpackB4(w1);
      const name = IX_META_NAMES[f1] ?? `IX_META_${f1}`;
      const dst = f1 === IX_META_PROGRAM || f1 === IX_META_ACCT_KEY ? `k${f2}` : `w${f2}`;
      if (f1 === IX_META_COUNT || f1 === IX_META_CURRENT_IDX) return `IX_${name} ${dst}, ${acctRefName(f3)}`;
      if (f1 === IX_META_ACCT_KEY || f1 === IX_META_ACCT_FLAGS) return `IX_${name} ${dst}, ${acctRefName(f3)}, ix=w${ixReg}, pos=w${posReg}`;
      return `IX_${name} ${dst}, ${acctRefName(f3)}, ix=w${ixReg}`;
    }
    case OP_IX_READ: {
      const kind = f1 & 0x0f;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [ixReg, offReg, lenLo, lenHi] = unpackB4(w1);
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === READ_BYTES) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `IX_READ_BYTES b${f2}, ${acctRefName(f3)}, ix=w${ixReg}, off=w${offReg}, len=${lenStr}`;
      }
      return `IX_READ_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, ${acctRefName(f3)}, ix=w${ixReg}, off=w${offReg}`;
    }
    case OP_INVOKE:
      return f2 === NO_INDEX ? `INVOKE cpi${f1}` : `INVOKE cpi${f1}, when=w${f2}`;
    case OP_GUARD_SIGNER_GROUP: {
      const flags: string[] = [];
      if ((f1 & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) !== 0) flags.push('sorted_unique');
      if ((f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) !== 0) flags.push('allow_signer_writable');
      const mask = (BigInt(w2 >>> 0) << 32n) | BigInt(w1 >>> 0);
      return `GUARD_SIGNER_GROUP g${f2}, signer=${acctRefName(f3)}, allowed=0x${mask.toString(16)}${flags.length ? `, flags=${flags.join('|')}` : ''}`;
    }
    case OP_EMIT: {
      const start = w1 & 0xffff;
      return `EMIT segs[${start}..${start + f2}]`;
    }
    case OP_SET_RETURN_DATA: {
      const start = w1 & 0xffff;
      return `SET_RETURN_DATA segs[${start}..${start + f2}]`;
    }
    case OP_INVOKE_VAULT_SIGNED:
      return f2 === NO_INDEX ? `INVOKE_VAULT_SIGNED cpi${f1}` : `INVOKE_VAULT_SIGNED cpi${f1}, when=w${f2}`;
    case OP_READ_BOUND_PARAM: {
      const kind = f1 & 0x0f;
      const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
      const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
      const [offLo, offHi, lenLo, lenHi] = unpackB4(w1);
      const offStr = dynOff ? `w${offLo}` : `${offLo | (offHi << 8)}`;
      const kindName = READ_KIND_NAMES[kind] ?? `kind${kind}`;
      if (kind === READ_BYTES) {
        const lenStr = dynLen ? `w${lenLo}` : `${lenLo | (lenHi << 8)}`;
        return `READ_BOUND_PARAM_BYTES b${f2}, off=${offStr}, len=${lenStr}`;
      }
      return `READ_BOUND_PARAM_${kindName.toUpperCase()} ${readDstReg(kind, f2)}, off=${offStr}`;
    }
    case OP_READ_GRANT_STATE: {
      const [offLo, offHi] = unpackB4(w1);
      const off = offLo | (offHi << 8);
      const kindName = READ_KIND_NAMES[f1] ?? `kind${f1}`;
      return `READ_GRANT_STATE_${kindName.toUpperCase()} ${readDstReg(f1, f2)}, off=${off}`;
    }
    case OP_WRITE_GRANT_STATE: {
      const [offLo, offHi] = unpackB4(w1);
      const off = offLo | (offHi << 8);
      const kindName = READ_KIND_NAMES[f1] ?? `kind${f1}`;
      return `WRITE_GRANT_STATE_${kindName.toUpperCase()} off=${off}, ${readDstReg(f1, f2)}`;
    }
    case OP_DUTCH_BOUNTY: {
      const [maxReg, durReg, readyReg] = unpackB4(w1);
      const ready = (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) !== 0 ? `w${readyReg}` : 'grant';
      return `DUTCH_BOUNTY w${f2}, min=w${f3}, max=w${maxReg}, dur=w${durReg}, ready=${ready}`;
    }
    default:
      return `UNKNOWN_${op}`;
  }
}

export function formatManifestLine(m: CapabilityManifest): string {
  return (
    `; MANIFEST caps=${hex8(m.capFlags)} wc_cu=${m.worstCaseVmCu} ` +
    `max_cpis=${m.maxExpandedCpis} max_cpi_accts=${m.maxCpiAccounts} ` +
    `callees=${m.pinnedCalleeCount} hash=${hexEncode(m.calleeSetHash)}`
  );
}

export interface DisassemblyLine {
  pc: number;
  depth: number;
  text: string;
}

/** Per-instruction lines of the `CODE:` section with nesting depth (for UI rendering). */
export function codeLines(parsed: ParsedProgram): DisassemblyLine[] {
  const out: DisassemblyLine[] = [];
  const loopEnds: number[] = [];
  let indent = 0;
  for (const inst of parsed.instructions) {
    while (loopEnds.length > 0 && inst.pc >= loopEnds[loopEnds.length - 1]!) {
      loopEnds.pop();
      indent = Math.max(0, indent - 1);
    }
    const op = inst.words[0]! & 0xff;
    if (op === OP_ELSE || op === OP_ENDIF) indent = Math.max(0, indent - 1);
    out.push({ pc: inst.pc, depth: indent, text: formatInstruction(parsed, inst) });
    if (op === OP_IF || op === OP_ELSE) indent += 1;
    else if (op === OP_FOREACH) {
      const [, , lo, hi] = unpackB4(inst.words[0]!);
      loopEnds.push(inst.pc + 1 + (lo | (hi << 8)));
      indent += 1;
    } else if (op === OP_REPEAT) {
      loopEnds.push(inst.pc + 2 + ((inst.words[1] ?? 0) & 0xffff));
      indent += 1;
    }
  }
  return out;
}

/** Canonical deterministic disassembly (all six section headers, trailing `\n`). */
export function disassembleTemplate(bytes: Uint8Array | ParsedProgram, manifest?: CapabilityManifest): string {
  const parsed = bytes instanceof Uint8Array ? parseProgram(bytes) : bytes;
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
  if (manifest) lines.push(formatManifestLine(manifest));

  lines.push('ACCOUNTS:');
  parsed.accounts.forEach((a, i) => {
    const slot = i < header.fixedAccountCount ? `a${i}` : `r${i - header.fixedAccountCount}`;
    const parts = [`flags=${formatAccountFlags(a.flags)}`];
    if (a.addressIndex !== NO_INDEX) parts.push(`addr=pk${a.addressIndex}`);
    if (a.ownerAIndex !== NO_INDEX) {
      parts.push(a.ownerBIndex !== NO_INDEX ? `owners=[pk${a.ownerAIndex},pk${a.ownerBIndex}]` : `owners=[pk${a.ownerAIndex}]`);
    }
    if (a.minDataLen > 0) parts.push(`min_len=${a.minDataLen}`);
    if (a.discLen > 0) parts.push(`disc@${a.discOffset}=${hexEncode(parsed.blob.subarray(a.discBlobOffset, a.discBlobOffset + a.discLen))}`);
    lines.push(`  ${slot}: ${parts.join(' ')}`);
  });

  lines.push('INPUTS:');
  parsed.inputs.forEach((inp, i) => {
    const slot = i < header.fixedInputCount ? `i${i}` : `ri${i - header.fixedInputCount}`;
    const typeName = inp.inputType === INPUT_BYTES ? `bytes(${inp.maxLen})` : (INPUT_TYPE_NAMES[inp.inputType] ?? `type${inp.inputType}`);
    lines.push(`  ${slot}: ${typeName}`);
  });

  lines.push('CONSTS:');
  parsed.constsU64.forEach((c, i) => lines.push(`  c${i} = 0x${c.toString(16)}`));

  lines.push('PUBKEYS:');
  parsed.pubkeys.forEach((pk, i) => lines.push(`  pk${i} = ${encodeBase58(pk)}`));

  lines.push('CODE:');
  for (const line of codeLines(parsed)) {
    lines.push(`  ${String(line.pc).padStart(4, '0')}: ${'  '.repeat(line.depth)}${line.text}`);
  }

  lines.push('CPIS:');
  parsed.cpis.forEach((cpi, i) => {
    const groupStr = cpi.accountGroup === NO_INDEX ? 'none' : `g${cpi.accountGroup}`;
    const acctList = parsed.cpiAccounts
      .slice(cpi.accountStart, cpi.accountStart + cpi.accountLen)
      .map((rec) => `${acctRefName(rec.account)}(${formatAccountFlags(rec.flags)})`)
      .join(',');
    const segList = parsed.segments.slice(cpi.segmentStart, cpi.segmentStart + cpi.segmentLen).map(formatSegment).join(',');
    lines.push(`  cpi${i}: prog=${acctRefName(cpi.programAccount)} group=${groupStr} max_data=${cpi.maxDataLen} accounts=[${acctList}] segments=[${segList}]`);
  });

  return `${lines.join('\n')}\n`;
}
