/**
 * Byte-exact Lighthouse v2 caller-attached Post-Condition Trailer (§7):
 * `count: u8 (1..=16)` followed by `count` records, `<= 512` bytes total, exact EOF.
 */

import {
  MAX_POST_CONDITION_DATA_EQ_LEN,
  MAX_POST_CONDITIONS,
  MAX_RUNTIME_ACCOUNTS,
  MAX_TRAILER_BYTES,
  PC_ACCOUNT_DATA_EQ,
  PC_ACCOUNT_OWNER_IS,
  PC_SOL_MAX_DEBIT,
  PC_SOL_MIN_DELTA,
  PC_TOKEN_AUTHORITY_UNCHANGED,
  PC_TOKEN_MAX_DEBIT,
  PC_TOKEN_MIN_DELTA,
} from './constants.js';

export type PostConditionKind =
  | 'solMinDelta'
  | 'solMaxDebit'
  | 'tokenMinDelta'
  | 'tokenMaxDebit'
  | 'tokenAuthorityUnchanged'
  | 'accountOwnerIs'
  | 'accountDataEq';

export type PostCondition =
  | { kind: 'solMinDelta'; account: number; minDelta: bigint }
  | { kind: 'solMaxDebit'; account: number; maxDebit: bigint }
  | { kind: 'tokenMinDelta'; account: number; minDelta: bigint }
  | { kind: 'tokenMaxDebit'; account: number; maxDebit: bigint }
  | { kind: 'tokenAuthorityUnchanged'; account: number }
  | { kind: 'accountOwnerIs'; account: number; expectedOwner: Uint8Array }
  | { kind: 'accountDataEq'; account: number; offset: number; expected: Uint8Array };

export const POST_CONDITION_KIND_CODES: Readonly<Record<PostConditionKind, number>> = {
  solMinDelta: PC_SOL_MIN_DELTA,
  solMaxDebit: PC_SOL_MAX_DEBIT,
  tokenMinDelta: PC_TOKEN_MIN_DELTA,
  tokenMaxDebit: PC_TOKEN_MAX_DEBIT,
  tokenAuthorityUnchanged: PC_TOKEN_AUTHORITY_UNCHANGED,
  accountOwnerIs: PC_ACCOUNT_OWNER_IS,
  accountDataEq: PC_ACCOUNT_DATA_EQ,
};

/** On-wire size of one record (including the 1-byte kind). */
export function postConditionRecordSize(pc: PostCondition): number {
  switch (pc.kind) {
    case 'solMinDelta':
    case 'solMaxDebit':
    case 'tokenMinDelta':
    case 'tokenMaxDebit':
      return 10;
    case 'tokenAuthorityUnchanged':
      return 2;
    case 'accountOwnerIs':
      return 34;
    case 'accountDataEq':
      return 5 + pc.expected.length;
  }
}

export class TrailerError extends Error {
  constructor(
    message: string,
    readonly index: number | 'framing',
  ) {
    super(message);
    this.name = 'TrailerError';
  }
}

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const U64_MAX = (1n << 64n) - 1n;

function pushLe(out: number[], value: bigint, bytes: number): void {
  for (let i = 0; i < bytes; i += 1) out.push(Number((value >> BigInt(i * 8)) & 0xffn));
}

/** Encodes `1..=16` post-conditions into a `<= 512`-byte trailer. */
export function encodePostConditionTrailer(conditions: readonly PostCondition[], runtimeAccountCount = MAX_RUNTIME_ACCOUNTS): Uint8Array {
  if (conditions.length === 0 || conditions.length > MAX_POST_CONDITIONS) {
    throw new TrailerError(`Trailer requires 1 to ${MAX_POST_CONDITIONS} post-conditions (got ${conditions.length})`, 'framing');
  }
  const out: number[] = [conditions.length];
  conditions.forEach((c, idx) => {
    if (!Number.isInteger(c.account) || c.account < 0 || c.account >= runtimeAccountCount || c.account > 0xff) {
      throw new TrailerError(`Post-condition #${idx}: account index ${c.account} out of range (0..${runtimeAccountCount - 1})`, idx);
    }
    out.push(POST_CONDITION_KIND_CODES[c.kind], c.account);
    switch (c.kind) {
      case 'solMinDelta':
      case 'tokenMinDelta': {
        const v = BigInt(c.minDelta);
        if (v < I64_MIN || v > I64_MAX) throw new TrailerError(`Post-condition #${idx}: minDelta must fit i64`, idx);
        pushLe(out, BigInt.asUintN(64, v), 8);
        break;
      }
      case 'solMaxDebit':
      case 'tokenMaxDebit': {
        const v = BigInt(c.maxDebit);
        if (v < 0n || v > U64_MAX) throw new TrailerError(`Post-condition #${idx}: maxDebit must fit u64`, idx);
        pushLe(out, v, 8);
        break;
      }
      case 'tokenAuthorityUnchanged':
        break;
      case 'accountOwnerIs':
        if (c.expectedOwner.length !== 32) throw new TrailerError(`Post-condition #${idx}: expectedOwner must be 32 bytes`, idx);
        out.push(...c.expectedOwner);
        break;
      case 'accountDataEq':
        if (!Number.isInteger(c.offset) || c.offset < 0 || c.offset > 0xffff) throw new TrailerError(`Post-condition #${idx}: offset must be a u16`, idx);
        if (c.expected.length < 1 || c.expected.length > MAX_POST_CONDITION_DATA_EQ_LEN) {
          throw new TrailerError(`Post-condition #${idx}: expected bytes must be 1..=${MAX_POST_CONDITION_DATA_EQ_LEN}`, idx);
        }
        out.push(c.offset & 0xff, (c.offset >>> 8) & 0xff, c.expected.length, ...c.expected);
        break;
    }
  });
  if (out.length > MAX_TRAILER_BYTES) throw new TrailerError(`Trailer is ${out.length} bytes; maximum is ${MAX_TRAILER_BYTES}`, 'framing');
  return Uint8Array.from(out);
}

/** Decodes a trailer with exact-EOF validation (mirrors `trailer.rs`). */
export function decodePostConditionTrailer(bytes: Uint8Array, runtimeAccountCount?: number): PostCondition[] {
  if (bytes.length === 0 || bytes.length > MAX_TRAILER_BYTES) throw new TrailerError(`Trailer must be 1 to ${MAX_TRAILER_BYTES} bytes (got ${bytes.length})`, 'framing');
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = bytes[0]!;
  if (count === 0 || count > MAX_POST_CONDITIONS) throw new TrailerError(`Post-condition count ${count} out of range (1..=${MAX_POST_CONDITIONS})`, 'framing');
  let off = 1;
  const out: PostCondition[] = [];
  for (let i = 0; i < count; i += 1) {
    if (off + 2 > bytes.length) throw new TrailerError(`Post-condition #${i}: truncated header`, i);
    const kind = bytes[off]!;
    const account = bytes[off + 1]!;
    if (runtimeAccountCount !== undefined && account >= runtimeAccountCount) throw new TrailerError(`Post-condition #${i}: account ${account} >= ${runtimeAccountCount}`, i);
    off += 2;
    const need = (n: number) => {
      if (off + n > bytes.length) throw new TrailerError(`Post-condition #${i}: truncated body`, i);
    };
    switch (kind) {
      case PC_SOL_MIN_DELTA:
        need(8);
        out.push({ kind: 'solMinDelta', account, minDelta: view.getBigInt64(off, true) });
        off += 8;
        break;
      case PC_SOL_MAX_DEBIT:
        need(8);
        out.push({ kind: 'solMaxDebit', account, maxDebit: view.getBigUint64(off, true) });
        off += 8;
        break;
      case PC_TOKEN_MIN_DELTA:
        need(8);
        out.push({ kind: 'tokenMinDelta', account, minDelta: view.getBigInt64(off, true) });
        off += 8;
        break;
      case PC_TOKEN_MAX_DEBIT:
        need(8);
        out.push({ kind: 'tokenMaxDebit', account, maxDebit: view.getBigUint64(off, true) });
        off += 8;
        break;
      case PC_TOKEN_AUTHORITY_UNCHANGED:
        out.push({ kind: 'tokenAuthorityUnchanged', account });
        break;
      case PC_ACCOUNT_OWNER_IS:
        need(32);
        out.push({ kind: 'accountOwnerIs', account, expectedOwner: bytes.slice(off, off + 32) });
        off += 32;
        break;
      case PC_ACCOUNT_DATA_EQ: {
        need(3);
        const dataOffset = view.getUint16(off, true);
        const len = bytes[off + 2]!;
        off += 3;
        if (len === 0 || len > MAX_POST_CONDITION_DATA_EQ_LEN) throw new TrailerError(`Post-condition #${i}: data length ${len} out of range`, i);
        need(len);
        out.push({ kind: 'accountDataEq', account, offset: dataOffset, expected: bytes.slice(off, off + len) });
        off += len;
        break;
      }
      default:
        throw new TrailerError(`Post-condition #${i}: unknown kind ${kind}`, i);
    }
  }
  if (off !== bytes.length) throw new TrailerError(`${bytes.length - off} unexpected trailing bytes`, 'framing');
  return out;
}

export function trailerByteLength(conditions: readonly PostCondition[]): number {
  return 1 + conditions.reduce((n, c) => n + postConditionRecordSize(c), 0);
}
