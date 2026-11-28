import { sha256 } from '@noble/hashes/sha2.js';

import {
  EMPTY_BOUND_PARAMS_HASH,
  GRANT_ACCOUNT_DISCRIMINATOR,
  GRANT_ACCOUNT_HEADER_LENGTH,
  GRANT_ACCOUNT_VERSION,
  GRANT_FLAGS_MASK,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  GRANT_FLAG_REVOKED,
  MAX_BOUND_PARAMS_BYTES,
  MAX_GRANT_STATE_LENGTH,
} from './wire.js';

/** Decoded on-chain `GrantAccount` (`200 B` header + `0..=128 B` inline mutable policy state). */
export interface DecodedGrantAccount {
  version: 1;
  bump: number;
  vaultBump: number;
  flags: number;
  autoCloseOnExhaust: boolean;
  publicDelegate: boolean;
  revoked: boolean;
  stateLength: number;
  salt: number;
  grantId: number;
  owner: Uint8Array;
  policyTemplate: Uint8Array;
  templatePayloadHash: Uint8Array;
  delegate: Uint8Array;
  boundParamsHash: Uint8Array;
  maxRuns: number;
  runsUsed: number;
  expiryTs: bigint;
  readySlot: bigint;
  state: Uint8Array;
}

/** Alias for the decoded 200-byte `GrantAccountHeader` plus inline state slice. */
export type GrantAccountHeader = DecodedGrantAccount;

/** One typed little-endian field encoded by `encodeBoundParams`. */
export type BoundParamField =
  | { type: 'bool'; value: boolean }
  | { type: 'u8'; value: number | bigint }
  | { type: 'u16'; value: number | bigint }
  | { type: 'u32'; value: number | bigint }
  | { type: 'i32'; value: number | bigint }
  | { type: 'u64'; value: number | bigint }
  | { type: 'i64'; value: number | bigint }
  | { type: 'u128'; value: number | bigint }
  | { type: 'i128'; value: number | bigint }
  | { type: 'pubkey'; value: Uint8Array }
  | { type: 'bytes'; value: Uint8Array };

const INT_RANGES = {
  u8: [0n, 0xffn, 1],
  u16: [0n, 0xffffn, 2],
  u32: [0n, 0xffff_ffffn, 4],
  i32: [-0x8000_0000n, 0x7fff_ffffn, 4],
  u64: [0n, (1n << 64n) - 1n, 8],
  i64: [-(1n << 63n), (1n << 63n) - 1n, 8],
  u128: [0n, (1n << 128n) - 1n, 16],
  i128: [-(1n << 127n), (1n << 127n) - 1n, 16],
} as const;

function isAllZero32(bytes: Uint8Array): boolean {
  if (bytes.length !== 32) return false;
  for (let i = 0; i < 32; i += 1) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

/**
 * Parses and validates a 200..=328-byte on-chain `GrantAccount` (`GrantAccountHeader` v1 + inline `state`),
 * enforcing every invariant from `common/src/template/grant.rs`.
 */
export function decodeGrantAccount(data: Uint8Array): DecodedGrantAccount {
  if (data.length < GRANT_ACCOUNT_HEADER_LENGTH) {
    throw new RangeError('Grant account is truncated');
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data[0] !== GRANT_ACCOUNT_DISCRIMINATOR) {
    throw new TypeError('Invalid grant account discriminator');
  }
  if (data[1] !== GRANT_ACCOUNT_VERSION) {
    throw new TypeError('Unsupported grant account version');
  }
  const bump = data[2]!;
  const vaultBump = data[3]!;
  const flags = data[4]!;
  if ((flags & ~GRANT_FLAGS_MASK) !== 0) {
    throw new TypeError('Invalid grant account flags');
  }
  const stateLength = data[5]!;
  if (stateLength > MAX_GRANT_STATE_LENGTH) {
    throw new RangeError(`Grant state length ${stateLength} exceeds maximum ${MAX_GRANT_STATE_LENGTH}`);
  }
  if (data.length !== GRANT_ACCOUNT_HEADER_LENGTH + stateLength) {
    throw new RangeError(
      `Grant account length ${data.length} does not match header (${GRANT_ACCOUNT_HEADER_LENGTH}) + state (${stateLength})`,
    );
  }
  const salt = view.getUint16(6, true);
  const grantId = view.getUint16(8, true);
  for (let i = 10; i < 16; i += 1) {
    if (data[i] !== 0) {
      throw new TypeError('Invalid grant account reserved bytes');
    }
  }
  const owner = data.slice(16, 48);
  const policyTemplate = data.slice(48, 80);
  const templatePayloadHash = data.slice(80, 112);
  const delegate = data.slice(112, 144);
  const boundParamsHash = data.slice(144, 176);
  const maxRuns = view.getUint32(176, true);
  const runsUsed = view.getUint32(180, true);
  const expiryTs = view.getBigInt64(184, true);
  const readySlot = view.getBigUint64(192, true);
  const state = data.slice(GRANT_ACCOUNT_HEADER_LENGTH, GRANT_ACCOUNT_HEADER_LENGTH + stateLength);

  const autoCloseOnExhaust = (flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) !== 0;
  const publicDelegate = (flags & GRANT_FLAG_PUBLIC_DELEGATE) !== 0;
  const revoked = (flags & GRANT_FLAG_REVOKED) !== 0;

  if (expiryTs < 0n) {
    throw new RangeError('Grant expiry_ts cannot be negative');
  }
  if (autoCloseOnExhaust && maxRuns === 0) {
    throw new TypeError('Grant with AUTO_CLOSE_ON_EXHAUST requires maxRuns > 0');
  }
  if (publicDelegate !== isAllZero32(delegate)) {
    throw new TypeError('Grant delegate must be all zeroes if and only if PUBLIC_DELEGATE is set');
  }
  if (maxRuns > 0 && runsUsed > maxRuns) {
    throw new RangeError(`Grant runsUsed (${runsUsed}) exceeds maxRuns (${maxRuns})`);
  }

  return {
    version: 1,
    bump,
    vaultBump,
    flags,
    autoCloseOnExhaust,
    publicDelegate,
    revoked,
    stateLength,
    salt,
    grantId,
    owner,
    policyTemplate,
    templatePayloadHash,
    delegate,
    boundParamsHash,
    maxRuns,
    runsUsed,
    expiryTs,
    readySlot,
    state,
  };
}

/** Alias for `decodeGrantAccount`. */
export const parseGrantAccountHeader = decodeGrantAccount;

/**
 * Encodes a flat little-endian `bound_params` buffer (`0..=1_024 B`) for `CreateGrant` hashing
 * and `RunAsGrant` (`OP_READ_BOUND_PARAM`).
 */
export function encodeBoundParams(fields: readonly BoundParamField[]): Uint8Array {
  const out: number[] = [];
  for (const field of fields) {
    if (field.type === 'bool') {
      out.push(field.value ? 1 : 0);
      continue;
    }
    if (field.type === 'pubkey') {
      if (!(field.value instanceof Uint8Array) || field.value.length !== 32) {
        throw new TypeError('Expected 32-byte pubkey bound param');
      }
      out.push(...field.value);
      continue;
    }
    if (field.type === 'bytes') {
      if (!(field.value instanceof Uint8Array)) {
        throw new TypeError('Expected Uint8Array bytes bound param');
      }
      out.push(...field.value);
      continue;
    }
    if (typeof field.value !== 'bigint' && typeof field.value !== 'number') {
      throw new TypeError(`Expected ${field.type} bound param`);
    }
    if (typeof field.value === 'number' && !Number.isInteger(field.value)) {
      throw new RangeError(`Expected integer for ${field.type} bound param`);
    }
    const big = BigInt(field.value);
    const [min, max, width] = INT_RANGES[field.type];
    if (big < min || big > max) {
      throw new RangeError(`Bound param value ${big} is outside ${field.type} range`);
    }
    const encoded = BigInt.asUintN(width * 8, big);
    for (let i = 0; i < width; i += 1) {
      out.push(Number((encoded >> BigInt(i * 8)) & 0xffn));
    }
  }
  if (out.length > MAX_BOUND_PARAMS_BYTES) {
    throw new RangeError(`Encoded bound params (${out.length} B) exceed maximum ${MAX_BOUND_PARAMS_BYTES} bytes`);
  }
  return Uint8Array.from(out);
}

/**
 * Computes `bound_params_hash = SHA-256(boundParams)` (`EMPTY_BOUND_PARAMS_HASH` when empty),
 * matching `RunAsGrant`'s on-chain verification.
 */
export function hashBoundParams(boundParams: Uint8Array): Uint8Array {
  if (boundParams.length > MAX_BOUND_PARAMS_BYTES) {
    throw new RangeError(`Bound params (${boundParams.length} B) exceed maximum ${MAX_BOUND_PARAMS_BYTES} bytes`);
  }
  if (boundParams.length === 0) {
    return EMPTY_BOUND_PARAMS_HASH.slice();
  }
  return Uint8Array.from(sha256(boundParams));
}

/**
 * Pure reference implementation of `OP_DUTCH_BOUNTY` (`kernel::compute_dutch_bounty`).
 *
 * Returns `undefined` iff `minBounty > maxBounty`.
 */
export function computeDutchBounty(
  minBounty: bigint,
  maxBounty: bigint,
  readySlot: bigint,
  durationSlots: bigint,
  currentSlot: bigint,
): bigint | undefined {
  const U64_MAX = (1n << 64n) - 1n;
  for (const [name, value] of [
    ['minBounty', minBounty],
    ['maxBounty', maxBounty],
    ['readySlot', readySlot],
    ['durationSlots', durationSlots],
    ['currentSlot', currentSlot],
  ] as const) {
    if (value < 0n || value > U64_MAX) {
      throw new RangeError(`${name} must be a u64`);
    }
  }
  if (minBounty > maxBounty) return undefined;
  if (durationSlots === 0n) return maxBounty;
  if (currentSlot <= readySlot) return minBounty;
  const elapsed = currentSlot - readySlot;
  if (elapsed >= durationSlots) return maxBounty;
  return minBounty + ((maxBounty - minBounty) * elapsed) / durationSlots;
}
