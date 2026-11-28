import { MAX_POST_CONDITIONS, MAX_RUNTIME_ACCOUNTS, MAX_TRAILER_BYTES } from './wire.js';

export const PC_SOL_MIN_DELTA = 1;
export const PC_SOL_MAX_DEBIT = 2;
export const PC_TOKEN_MIN_DELTA = 3;
export const PC_TOKEN_MAX_DEBIT = 4;
export const PC_TOKEN_AUTHORITY_UNCHANGED = 5;
export const PC_ACCOUNT_OWNER_IS = 6;
export const PC_ACCOUNT_DATA_EQ = 7;

export const MAX_POST_CONDITION_DATA_EQ_LEN = 64;

/** Identifies a runtime account in a post-condition: either its numeric runtime index or a fixed account name. */
export type PostConditionAccount = number | string;

export type PostCondition<TAccount extends PostConditionAccount = PostConditionAccount> =
  | { kind: 'solMinDelta'; account: TAccount; minDelta: bigint | number }
  | { kind: 'solMaxDebit'; account: TAccount; maxDebit: bigint | number }
  | { kind: 'tokenMinDelta'; account: TAccount; minDelta: bigint | number }
  | { kind: 'tokenMaxDebit'; account: TAccount; maxDebit: bigint | number }
  | { kind: 'tokenAuthorityUnchanged'; account: TAccount }
  | { kind: 'accountOwnerIs'; account: TAccount; expectedOwner: Uint8Array }
  | { kind: 'accountDataEq'; account: TAccount; offset: number; expected: Uint8Array };

export type ResolvedPostCondition = PostCondition<number>;

/** Builder helpers for caller-attached Lighthouse v2 post-conditions. */
export const postConditions = {
  solMinDelta: <T extends PostConditionAccount>(account: T, minDelta: bigint | number): PostCondition<T> => ({
    kind: 'solMinDelta',
    account,
    minDelta,
  }),
  solMaxDebit: <T extends PostConditionAccount>(account: T, maxDebit: bigint | number): PostCondition<T> => ({
    kind: 'solMaxDebit',
    account,
    maxDebit,
  }),
  tokenMinDelta: <T extends PostConditionAccount>(account: T, minDelta: bigint | number): PostCondition<T> => ({
    kind: 'tokenMinDelta',
    account,
    minDelta,
  }),
  tokenMaxDebit: <T extends PostConditionAccount>(account: T, maxDebit: bigint | number): PostCondition<T> => ({
    kind: 'tokenMaxDebit',
    account,
    maxDebit,
  }),
  tokenAuthorityUnchanged: <T extends PostConditionAccount>(account: T): PostCondition<T> => ({
    kind: 'tokenAuthorityUnchanged',
    account,
  }),
  accountOwnerIs: <T extends PostConditionAccount>(account: T, expectedOwner: Uint8Array): PostCondition<T> => ({
    kind: 'accountOwnerIs',
    account,
    expectedOwner: expectedOwner.slice(),
  }),
  accountDataEq: <T extends PostConditionAccount>(
    account: T,
    offset: number,
    expected: Uint8Array,
  ): PostCondition<T> => ({
    kind: 'accountDataEq',
    account,
    offset,
    expected: expected.slice(),
  }),
};

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const U64_MAX = (1n << 64n) - 1n;

function assertAccountIndex(index: number, runtimeAccountCount?: number): void {
  const limit = runtimeAccountCount ?? MAX_RUNTIME_ACCOUNTS;
  if (!Number.isInteger(index) || index < 0 || index >= limit) {
    throw new RangeError(`Post-condition account index ${index} out of range (0..${limit - 1})`);
  }
}

function pushU16(out: number[], value: number): void {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff) throw new RangeError(`Expected u16, got ${value}`);
  out.push(value & 0xff, (value >>> 8) & 0xff);
}

function pushI64(out: number[], value: bigint | number): void {
  const big = BigInt(value);
  if (big < I64_MIN || big > I64_MAX) throw new RangeError(`Expected i64, got ${value}`);
  const encoded = BigInt.asUintN(64, big);
  for (let i = 0; i < 8; i += 1) out.push(Number((encoded >> BigInt(i * 8)) & 0xffn));
}

function pushU64(out: number[], value: bigint | number): void {
  const big = BigInt(value);
  if (big < 0n || big > U64_MAX) throw new RangeError(`Expected u64, got ${value}`);
  for (let i = 0; i < 8; i += 1) out.push(Number((big >> BigInt(i * 8)) & 0xffn));
}

/** Resolves named fixed accounts in post-conditions to their `0..runtimeAccounts.length` indices. */
export function resolvePostConditions(
  conditions: readonly PostCondition[],
  fixedAccountOrder: readonly string[],
  runtimeAccountCount?: number,
): ResolvedPostCondition[] {
  return conditions.map((cond) => {
    const accountIndex =
      typeof cond.account === 'number'
        ? cond.account
        : fixedAccountOrder.indexOf(cond.account);
    if (accountIndex < 0) {
      throw new TypeError(`Post-condition references unknown fixed account: ${String(cond.account)}`);
    }
    assertAccountIndex(accountIndex, runtimeAccountCount);
    return { ...cond, account: accountIndex } as ResolvedPostCondition;
  });
}

/** Encodes `1..=16` caller-attached Lighthouse post-conditions into a `<= 512`-byte trailer. */
export function encodePostConditionTrailer(
  conditions: readonly ResolvedPostCondition[],
  runtimeAccountCount?: number,
): Uint8Array {
  if (conditions.length === 0 || conditions.length > MAX_POST_CONDITIONS) {
    throw new RangeError(`Post-condition trailer requires 1 to ${MAX_POST_CONDITIONS} conditions`);
  }
  const out: number[] = [conditions.length];
  for (const cond of conditions) {
    assertAccountIndex(cond.account, runtimeAccountCount);
    switch (cond.kind) {
      case 'solMinDelta':
        out.push(PC_SOL_MIN_DELTA, cond.account);
        pushI64(out, cond.minDelta);
        break;
      case 'solMaxDebit':
        out.push(PC_SOL_MAX_DEBIT, cond.account);
        pushU64(out, cond.maxDebit);
        break;
      case 'tokenMinDelta':
        out.push(PC_TOKEN_MIN_DELTA, cond.account);
        pushI64(out, cond.minDelta);
        break;
      case 'tokenMaxDebit':
        out.push(PC_TOKEN_MAX_DEBIT, cond.account);
        pushU64(out, cond.maxDebit);
        break;
      case 'tokenAuthorityUnchanged':
        out.push(PC_TOKEN_AUTHORITY_UNCHANGED, cond.account);
        break;
      case 'accountOwnerIs':
        if (!(cond.expectedOwner instanceof Uint8Array) || cond.expectedOwner.length !== 32) {
          throw new TypeError('accountOwnerIs expectedOwner must be 32 bytes');
        }
        out.push(PC_ACCOUNT_OWNER_IS, cond.account, ...cond.expectedOwner);
        break;
      case 'accountDataEq':
        if (
          !(cond.expected instanceof Uint8Array) ||
          cond.expected.length < 1 ||
          cond.expected.length > MAX_POST_CONDITION_DATA_EQ_LEN
        ) {
          throw new RangeError(`accountDataEq expected length must be 1 to ${MAX_POST_CONDITION_DATA_EQ_LEN} bytes`);
        }
        out.push(PC_ACCOUNT_DATA_EQ, cond.account);
        pushU16(out, cond.offset);
        out.push(cond.expected.length, ...cond.expected);
        break;
    }
  }
  if (out.length > MAX_TRAILER_BYTES) {
    throw new RangeError(`Post-condition trailer is ${out.length} bytes; maximum is ${MAX_TRAILER_BYTES}`);
  }
  return Uint8Array.from(out);
}

/** Decodes a binary caller-attached post-condition trailer with exact-EOF validation. */
export function decodePostConditionTrailer(bytes: Uint8Array): ResolvedPostCondition[] {
  if (bytes.length === 0 || bytes.length > MAX_TRAILER_BYTES) {
    throw new RangeError(`Post-condition trailer must be 1 to ${MAX_TRAILER_BYTES} bytes`);
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = bytes[0]!;
  if (count === 0 || count > MAX_POST_CONDITIONS) {
    throw new RangeError(`Post-condition count ${count} out of range (1..=${MAX_POST_CONDITIONS})`);
  }
  let offset = 1;
  const result: ResolvedPostCondition[] = [];
  for (let i = 0; i < count; i += 1) {
    if (offset + 2 > bytes.length) throw new RangeError('Post-condition trailer is truncated');
    const kind = bytes[offset]!;
    const account = bytes[offset + 1]!;
    offset += 2;
    switch (kind) {
      case PC_SOL_MIN_DELTA:
        if (offset + 8 > bytes.length) throw new RangeError('Truncated PC_SOL_MIN_DELTA');
        result.push({ kind: 'solMinDelta', account, minDelta: view.getBigInt64(offset, true) });
        offset += 8;
        break;
      case PC_SOL_MAX_DEBIT:
        if (offset + 8 > bytes.length) throw new RangeError('Truncated PC_SOL_MAX_DEBIT');
        result.push({ kind: 'solMaxDebit', account, maxDebit: view.getBigUint64(offset, true) });
        offset += 8;
        break;
      case PC_TOKEN_MIN_DELTA:
        if (offset + 8 > bytes.length) throw new RangeError('Truncated PC_TOKEN_MIN_DELTA');
        result.push({ kind: 'tokenMinDelta', account, minDelta: view.getBigInt64(offset, true) });
        offset += 8;
        break;
      case PC_TOKEN_MAX_DEBIT:
        if (offset + 8 > bytes.length) throw new RangeError('Truncated PC_TOKEN_MAX_DEBIT');
        result.push({ kind: 'tokenMaxDebit', account, maxDebit: view.getBigUint64(offset, true) });
        offset += 8;
        break;
      case PC_TOKEN_AUTHORITY_UNCHANGED:
        result.push({ kind: 'tokenAuthorityUnchanged', account });
        break;
      case PC_ACCOUNT_OWNER_IS:
        if (offset + 32 > bytes.length) throw new RangeError('Truncated PC_ACCOUNT_OWNER_IS');
        result.push({ kind: 'accountOwnerIs', account, expectedOwner: bytes.slice(offset, offset + 32) });
        offset += 32;
        break;
      case PC_ACCOUNT_DATA_EQ: {
        if (offset + 3 > bytes.length) throw new RangeError('Truncated PC_ACCOUNT_DATA_EQ');
        const dataOffset = view.getUint16(offset, true);
        const len = bytes[offset + 2]!;
        offset += 3;
        if (len === 0 || len > MAX_POST_CONDITION_DATA_EQ_LEN || offset + len > bytes.length) {
          throw new RangeError('Invalid PC_ACCOUNT_DATA_EQ length');
        }
        result.push({ kind: 'accountDataEq', account, offset: dataOffset, expected: bytes.slice(offset, offset + len) });
        offset += len;
        break;
      }
      default:
        throw new TypeError(`Unknown post-condition kind ${kind}`);
    }
  }
  if (offset !== bytes.length) throw new RangeError('Unexpected trailing bytes in post-condition trailer');
  return result;
}
