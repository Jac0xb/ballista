import {
  FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
  FEE_CONFIG_ACCOUNT_LENGTH,
  FEE_CONFIG_ACCOUNT_VERSION,
  FEE_CONFIG_FLAGS_MASK,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_TEMPLATE_FEE_LAMPORTS,
} from './wire.js';

/** Decoded on-chain `FeeConfig` singleton PDA account (`88 B`). */
export interface DecodedFeeConfigAccount {
  version: 1;
  bump: number;
  flags: number;
  authority: Uint8Array;
  frozen: boolean;
  treasury: Uint8Array;
  templateFeeLamports: bigint;
  grantFeeLamports: bigint;
}

/** Alias for the decoded 88-byte `FeeConfigHeader`. */
export type FeeConfigHeader = DecodedFeeConfigAccount;

function isAllZero32(bytes: Uint8Array): boolean {
  if (bytes.length !== 32) return false;
  for (let i = 0; i < 32; i += 1) {
    if (bytes[i] !== 0) return false;
  }
  return true;
}

/**
 * Parses and validates an exact 88-byte on-chain `FeeConfig` account (`FeeConfigHeader` v1),
 * enforcing all 7 invariants from `common/src/template/account.rs`:
 * 1. Exact 88-byte length
 * 2. `discriminator === 3` (`FEE_CONFIG_ACCOUNT_DISCRIMINATOR`)
 * 3. `version === 1` (`FEE_CONFIG_ACCOUNT_VERSION`)
 * 4. `flags === 0` (`(flags & ~FEE_CONFIG_FLAGS_MASK) === 0`)
 * 5. `reserved0` bytes (`4..8`) all zero
 * 6. Non-zero 32-byte `treasury` (`40..72`)
 * 7. `templateFeeLamports <= MAX_TEMPLATE_FEE_LAMPORTS` (`100_000_000n`) and
 *    `grantFeeLamports <= MAX_GRANT_FEE_LAMPORTS` (`20_000_000n`)
 */
export function decodeFeeConfigAccount(data: Uint8Array): DecodedFeeConfigAccount {
  if (data.length < FEE_CONFIG_ACCOUNT_LENGTH) {
    throw new RangeError('FeeConfig account is truncated');
  }
  if (data.length !== FEE_CONFIG_ACCOUNT_LENGTH) {
    throw new RangeError(
      `FeeConfig account length ${data.length} does not match expected ${FEE_CONFIG_ACCOUNT_LENGTH}`,
    );
  }
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data[0] !== FEE_CONFIG_ACCOUNT_DISCRIMINATOR) {
    throw new TypeError('Invalid FeeConfig account discriminator');
  }
  if (data[1] !== FEE_CONFIG_ACCOUNT_VERSION) {
    throw new TypeError('Unsupported FeeConfig account version');
  }
  const bump = data[2]!;
  const flags = data[3]!;
  if ((flags & ~FEE_CONFIG_FLAGS_MASK) !== 0) {
    throw new TypeError('Invalid FeeConfig account flags');
  }
  for (let i = 4; i < 8; i += 1) {
    if (data[i] !== 0) {
      throw new TypeError('Invalid FeeConfig account reserved bytes');
    }
  }
  const authority = data.slice(8, 40);
  const treasury = data.slice(40, 72);
  if (isAllZero32(treasury)) {
    throw new TypeError('FeeConfig treasury cannot be the zero address');
  }
  const templateFeeLamports = view.getBigUint64(72, true);
  const grantFeeLamports = view.getBigUint64(80, true);
  if (templateFeeLamports > MAX_TEMPLATE_FEE_LAMPORTS) {
    throw new RangeError(
      `FeeConfig templateFeeLamports (${templateFeeLamports}) exceeds maximum ${MAX_TEMPLATE_FEE_LAMPORTS}`,
    );
  }
  if (grantFeeLamports > MAX_GRANT_FEE_LAMPORTS) {
    throw new RangeError(
      `FeeConfig grantFeeLamports (${grantFeeLamports}) exceeds maximum ${MAX_GRANT_FEE_LAMPORTS}`,
    );
  }
  return {
    version: 1,
    bump,
    flags,
    authority,
    frozen: isAllZero32(authority),
    treasury,
    templateFeeLamports,
    grantFeeLamports,
  };
}

/** Alias for `decodeFeeConfigAccount`. */
export const parseFeeConfigAccount = decodeFeeConfigAccount;
