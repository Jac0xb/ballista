/** Decodes the register reads/writes of a single `BVM2` instruction (for liveness & decompiling). */

import {
  ALU_FLAG_IMM_RHS,
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  type Bank,
  CMP_FLAG_IMM_RHS,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  DATA_LITERAL,
  dataSegmentRegSpec,
  EQ_FIXED_FLAG_BYTES,
  inputTypeRegType,
  ITERATION_ACCOUNT_BIT,
  MUL_DIV_FLAG_IS_U128,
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
  OP_EMIT,
  OP_EQ_FIXED,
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
  OP_SELECT,
  OP_SET_RETURN_DATA,
  OP_SHA256,
  OP_SIGNED_DELTA,
  OP_SLICE_BYTES,
  OP_VERIFY_MERKLE,
  OP_WRITE_GRANT_STATE,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  META_GRANT_CALLER,
  META_GRANT_DELEGATE,
  META_GRANT_EXPIRY_TS,
  META_GRANT_OWNER,
  POW10_FLAG_U64,
  READ_BYTES,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_KIND_MASK,
  readScalarSpec,
  type RegType,
  regTypeBank,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
} from './constants.js';
import { type ParsedInstruction, type ParsedProgram, unpackB4, unpackR3 } from './wire.js';

export interface RegRef {
  bank: Bank;
  reg: number;
}

export interface InstructionOperands {
  /** Destination register and its static type (`undefined` type = copies the source type). */
  write?: RegRef & { type?: RegType };
  reads: RegRef[];
}

const W = (reg: number): RegRef => ({ bank: BANK_W64, reg });
const Q = (reg: number): RegRef => ({ bank: BANK_W128, reg });
const K = (reg: number): RegRef => ({ bank: BANK_PK, reg });
const B = (reg: number): RegRef => ({ bank: BANK_BYTES, reg });

const ALU64_OUT: RegType[] = [
  'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64', 'u64',
  'i64', 'i64', 'i64', 'i64', 'i64', 'i64', 'i64', 'bool', 'bool', 'bool', 'i64', 'u64', 'i64', 'u64',
];
const ALU128_OUT: RegType[] = [
  'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128', 'u128',
  'i128', 'i128', 'i128', 'i128', 'i128', 'i128', 'i128', 'u128', 'u128', 'i128', 'i128', 'u64', 'i64', 'i64', 'u64', 'i128', 'u128', 'i128', 'u128',
];

export function segmentReads(p: ParsedProgram, start: number, len: number): RegRef[] {
  const out: RegRef[] = [];
  for (let i = start; i < start + len; i += 1) {
    const s = p.segments[i];
    if (!s || s.kind === DATA_LITERAL) continue;
    const spec = dataSegmentRegSpec(s.kind);
    if (spec) out.push({ bank: regTypeBank(spec[0]), reg: s.register });
  }
  return out;
}

export function instructionOperands(p: ParsedProgram, inst: Pick<ParsedInstruction, 'words'>): InstructionOperands {
  const w0 = inst.words[0]!;
  const w1 = inst.words[1] ?? 0;
  const [op, f1, f2, f3] = unpackB4(w0);
  const { dst, a, b, sub } = unpackR3(w0);
  const [w10, w11, w12] = unpackB4(w1);
  switch (op) {
    case OP_LOAD_INPUT: {
      const isRow = (f2 & ITERATION_ACCOUNT_BIT) !== 0;
      const desc = p.inputs[isRow ? p.header.fixedInputCount + (f2 & ~ITERATION_ACCOUNT_BIT) : f2];
      const t = desc ? inputTypeRegType(desc.inputType) : undefined;
      return { write: { bank: t ? regTypeBank(t) : BANK_W64, reg: f1, type: t }, reads: [] };
    }
    case OP_CONST: {
      const t: RegType =
        f1 === CONST_BOOL ? 'bool' : f1 === CONST_U64 ? 'u64' : f1 === CONST_I64 ? 'i64' : f1 === CONST_PUBKEY ? 'pubkey' : f1 === CONST_U128 ? 'u128' : f1 === CONST_I128 ? 'i128' : f1 === CONST_BYTES ? 'bytes' : 'u64';
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads: [] };
    }
    case OP_MOVE:
      return { write: { bank: f1 as Bank, reg: f2 }, reads: [{ bank: f1 as Bank, reg: f3 }] };
    case OP_ALU_64: {
      const s = sub & 0x1f;
      const unary = s >= 21;
      const imm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      return { write: { ...W(dst), type: ALU64_OUT[s] ?? 'u64' }, reads: unary || imm ? [W(a)] : [W(a), W(b)] };
    }
    case OP_ALU_128: {
      const s = sub & 0x1f;
      const imm = (sub & ALU_FLAG_IMM_RHS) !== 0;
      const t = ALU128_OUT[s] ?? 'u128';
      const reads: RegRef[] = [];
      if (s >= 19 && s <= 22) reads.push(W(a));
      else reads.push(Q(a));
      if (s < 19 && !imm) reads.push(s === 7 || s === 8 ? W(b) : Q(b));
      return { write: { bank: regTypeBank(t), reg: dst, type: t }, reads };
    }
    case OP_MUL_DIV: {
      const is128 = (f1 & MUL_DIV_FLAG_IS_U128) !== 0;
      const R = is128 ? Q : W;
      return { write: { ...R(f2), type: is128 ? 'u128' : 'u64' }, reads: [R(f3), R(w10), R(w11)] };
    }
    case OP_POW10: {
      const is64 = f1 === POW10_FLAG_U64;
      return { write: is64 ? { ...W(f2), type: 'u64' } : { ...Q(f2), type: 'u128' }, reads: [W(f3)] };
    }
    case OP_SIGNED_DELTA: {
      if (sub === 0) return { write: { ...W(dst), type: 'i64' }, reads: [W(a), W(b)] };
      if (sub === 3) return { write: { ...Q(dst), type: 'i128' }, reads: [Q(a), Q(b)] };
      return { write: { ...Q(dst), type: 'i128' }, reads: [W(a), W(b)] };
    }
    case OP_CMP_64:
      return { write: { ...W(dst), type: 'bool' }, reads: (sub & CMP_FLAG_IMM_RHS) !== 0 ? [W(a)] : [W(a), W(b)] };
    case OP_CMP_128:
      return { write: { ...W(dst), type: 'bool' }, reads: (sub & CMP_FLAG_IMM_RHS) !== 0 ? [Q(a)] : [Q(a), Q(b)] };
    case OP_EQ_FIXED: {
      const R = (sub & EQ_FIXED_FLAG_BYTES) !== 0 ? B : K;
      return { write: { ...W(dst), type: 'bool' }, reads: [R(a), R(b)] };
    }
    case OP_SELECT:
      return { write: { bank: f1 as Bank, reg: f2 }, reads: [W(f3), { bank: f1 as Bank, reg: w10 }, { bank: f1 as Bank, reg: w11 }] };
    case OP_REQUIRE:
    case OP_IF:
    case OP_BREAK_IF:
      return { reads: [W(f1)] };
    case OP_REPEAT:
      return { reads: [W(f1)] };
    case OP_ACCOUNT_META: {
      const t: RegType =
        f1 === 0 || f1 === 1 || f1 === META_GRANT_OWNER || f1 === META_GRANT_DELEGATE || f1 === META_GRANT_CALLER
          ? 'pubkey'
          : f1 === 4 || f1 === 5
            ? 'bool'
            : f1 === META_GRANT_EXPIRY_TS
              ? 'i64'
              : 'u64';
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads: [] };
    }
    case OP_READ_ACCOUNT:
    case OP_READ_BOUND_PARAM: {
      const kind = f1 & READ_KIND_MASK;
      const reads: RegRef[] = [];
      if ((f1 & READ_FLAG_DYN_OFFSET) !== 0) reads.push(W(w10));
      if (kind === READ_BYTES && (f1 & READ_FLAG_DYN_LEN) !== 0) reads.push(W(w12));
      const t: RegType = kind === READ_BYTES ? 'bytes' : (readScalarSpec(kind)?.[0] ?? 'u64');
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads };
    }
    case OP_READ_GRANT_STATE: {
      const t = readScalarSpec(f1)?.[0] ?? 'u64';
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads: [] };
    }
    case OP_WRITE_GRANT_STATE: {
      const t = readScalarSpec(f1)?.[0] ?? 'u64';
      return { reads: [{ bank: regTypeBank(t), reg: f2 }] };
    }
    case OP_DUTCH_BOUNTY: {
      const reads = [W(f3), W(w10), W(w11)];
      if ((f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) !== 0) reads.push(W(w12));
      return { write: { ...W(f2), type: 'u64' }, reads };
    }
    case OP_READ_BYTES: {
      const t = readScalarSpec(f1 & READ_KIND_MASK)?.[0] ?? 'u64';
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads: [B(f3), ...((f1 & READ_FLAG_DYN_OFFSET) !== 0 ? [W(w10)] : [])] };
    }
    case OP_SLICE_BYTES:
      return {
        write: { ...B(f2), type: 'bytes' },
        reads: [B(f3), ...((f1 & SLICE_FLAG_DYN_OFFSET) !== 0 ? [W(w10)] : []), ...((f1 & SLICE_FLAG_DYN_LEN) !== 0 ? [W(w12)] : [])],
      };
    case OP_BYTES_LEN:
      return { write: { ...W(f1), type: 'u64' }, reads: [B(f2)] };
    case OP_CAPTURE_RETURN_DATA:
      return { write: { ...B(f1), type: 'bytes' }, reads: [] };
    case OP_SHA256:
      return { write: { ...K(f1), type: 'pubkey' }, reads: segmentReads(p, w10 | (w11 << 8), f2) };
    case OP_VERIFY_MERKLE:
      return { write: { ...W(f2), type: 'bool' }, reads: [K(f3), K(w10), B(w11)] };
    case OP_DERIVE_PDA:
    case OP_CREATE_PDA: {
      const reads = segmentReads(p, w10 | (w11 << 8), w12);
      if (op === OP_CREATE_PDA) reads.push(W((w1 >>> 24) & 0xff));
      return { write: { ...K(f2), type: 'pubkey' }, reads };
    }
    case OP_CLOCK:
      return { write: { ...W(f2), type: f1 === 1 ? 'i64' : 'u64' }, reads: [] };
    case OP_IX_META: {
      const t: RegType = f1 === 2 || f1 === 4 ? 'pubkey' : 'u64';
      const reads: RegRef[] = [];
      if (f1 >= 2) reads.push(W(w10));
      if (f1 === 4 || f1 === 5) reads.push(W(w11));
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads };
    }
    case OP_IX_READ: {
      const kind = f1 & READ_KIND_MASK;
      const t: RegType = kind === READ_BYTES ? 'bytes' : (readScalarSpec(kind)?.[0] ?? 'u64');
      const reads = [W(w10), W(w11)];
      if (kind === READ_BYTES && (f1 & READ_FLAG_DYN_LEN) !== 0) reads.push(W(w12));
      return { write: { bank: regTypeBank(t), reg: f2, type: t }, reads };
    }
    case OP_INVOKE:
    case OP_INVOKE_VAULT_SIGNED: {
      const cpi = p.cpis[f1];
      const reads = cpi ? segmentReads(p, cpi.segmentStart, cpi.segmentLen) : [];
      if (f2 !== NO_INDEX) reads.push(W(f2));
      return { reads };
    }
    case OP_EMIT:
    case OP_SET_RETURN_DATA:
      return { reads: segmentReads(p, w1 & 0xffff, f2) };
    default:
      return { reads: [] };
  }
}

export const regKey = (r: RegRef) => `${r.bank}:${r.reg}`;
