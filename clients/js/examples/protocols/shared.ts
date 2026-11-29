/**
 * Constants shared by the live-protocol examples.
 *
 * Every program address, Anchor discriminator, and account offset here was read from the protocol's
 * own source. A protocol upgrade can move a field, so re-derive these from the current IDL before
 * uploading a template.
 */
import { addressBytes, anchorAccountDiscriminator, anchorDiscriminator } from '@jac0xb/ballista';

/** The SDK's address and Anchor discriminator helpers, re-exported for examples. */
export { addressBytes, anchorAccountDiscriminator, anchorDiscriminator };

// ---------------------------------------------------------------- programs

/** Jupiter aggregator v6. */
export const JUPITER_V6 = 'JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4' as const;
/** Kamino Lend, the primary market program. */
export const KAMINO_LEND = 'KLend2g3cP87fffoy8q1mQqGKjrxjC8boSyAYavgmjD' as const;
/** Orca Whirlpools, from `declare_id!` in programs/whirlpool/src/lib.rs. */
export const ORCA_WHIRLPOOL = 'whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc' as const;
/** Pyth Solana receiver, the non-`pro-compatible` build. */
export const PYTH_RECEIVER = 'rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ' as const;
/** SPL Memo. Orca's v2 instructions take it, for Token-2022 transfers that require a memo. */
export const MEMO_PROGRAM = 'MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr' as const;
/** The instructions sysvar. Every Kamino v2 lending instruction takes it as an account. */
export const SYSVAR_INSTRUCTIONS = 'Sysvar1nstructions1111111111111111111111111' as const;
/** Kamino Farms, which Kamino Lend invokes whenever a lending instruction touches a reserve with a farm. */
export const KAMINO_FARMS = 'FarmsPZpWu9i7Kky8tPN37rs2TpmMrAZrC7S7vJa91Hr' as const;
/** pump.fun's bonding-curve program. */
export const PUMP_FUN = '6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P' as const;
/** Pump Fees, which pump.fun invokes on every trade for its fee rates. */
export const PUMP_FEES = 'pfeeUxB6jkeY1Hxd7CsFCAjcbHA9rWtchMGdZ6VojVZ' as const;

// ----------------------------------------------------------------- layouts

/** SPL Token / Token-2022 account: `amount` is a little-endian u64 at offset 64 of the 165-byte layout. */
export const TOKEN_ACCOUNT_AMOUNT_OFFSET = 64;
export const TOKEN_ACCOUNT_LENGTH = 165;
export const TOKEN_ACCOUNT_MINT_OFFSET = 0;
export const TOKEN_ACCOUNT_OWNER_OFFSET = 32;

export const WRAPPED_SOL_MINT = 'So11111111111111111111111111111111111111112' as const;
export const USDC_MINT = 'EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v' as const;

export function pythFeedId(hex: string): Uint8Array<ArrayBuffer> {
  if (!/^[0-9a-f]{64}$/.test(hex)) throw new Error('A Pyth feed id is 64 lowercase hex digits');
  return Uint8Array.from({ length: 32 }, (_, index) => Number.parseInt(hex.slice(2 * index, 2 * index + 2), 16));
}

export const SPL_MINT = { length: 82, decimals: 44 } as const;

/** Pyth `PriceUpdateV2` account layout + 8-byte Anchor discriminator (`sha256("account:PriceUpdateV2")[0..8]`). */
export const PYTH = {
  discriminator: anchorAccountDiscriminator('PriceUpdateV2'),
  length: 134,
  verificationLevel: 40,
  verificationLevelFull: 1,
  feedId: 41,
  price: 73,
  confidence: 81,
  exponent: 89,
  publishTime: 93,
} as const;

/** pump.fun `BondingCurve` layout + 8-byte Anchor discriminator (`sha256("account:BondingCurve")[0..8]`). */
export const PUMP_BONDING_CURVE = {
  discriminator: anchorAccountDiscriminator('BondingCurve'),
  minLength: 49,
  complete: 48,
} as const;

/** Orca `Position` layout + 8-byte Anchor discriminator (`sha256("account:Position")[0..8]`). */
export const ORCA_POSITION = {
  discriminator: anchorAccountDiscriminator('Position'),
  length: 216,
  liquidity: 72,
  feeOwedA: 112,
  feeOwedB: 136,
} as const;

// ------------------------------------------------------------ instructions

export const JUPITER_ROUTE = anchorDiscriminator('route');
export const JUPITER_ROUTE_FIXED_ACCOUNTS = 4;
/** `in_amount(8) + quoted_out_amount(8) + slippage_bps(2) + platform_fee_bps(1)` at the tail of `routeArgs`. */
export const JUPITER_ROUTE_TAIL_LENGTH = 19;
/** Minimum valid length of `routeArgs`: 4-byte Borsh vec length prefix + 19-byte tail. */
export const JUPITER_ROUTE_MIN_ARGS_LENGTH = 4 + JUPITER_ROUTE_TAIL_LENGTH;
/** Max `routeArgs` byte length (512B plan + 19B tail). */
export const JUPITER_ROUTE_MAX_ARGS_LENGTH = 531;

/** `route` instruction data as the Swap API returns it, split into `args` (whole BVM2 input) and tail fields. */
export function splitJupiterRoute(data: Uint8Array) {
  const isRoute =
    data.length >= 8 + JUPITER_ROUTE_MIN_ARGS_LENGTH &&
    JUPITER_ROUTE.every((byte, index) => data[index] === byte);
  if (!isRoute) {
    throw new Error('Not Jupiter `route` data; request the Swap API with useSharedAccounts: false');
  }
  const tailStart = data.length - JUPITER_ROUTE_TAIL_LENGTH;
  const tail = new DataView(data.buffer, data.byteOffset + tailStart, JUPITER_ROUTE_TAIL_LENGTH);
  return {
    /** Everything after the 8-byte discriminator (passed directly as `routeArgs` in BVM2 templates). */
    args: data.slice(8),
    routePlan: data.slice(8, tailStart),
    inAmount: tail.getBigUint64(0, true),
    quotedOutAmount: tail.getBigUint64(8, true),
    slippageBps: tail.getUint16(16, true),
    platformFeeBps: tail.getUint8(18),
  };
}

export interface JupiterSwapInstruction {
  programId: string;
  accounts: readonly { pubkey: string; isSigner: boolean; isWritable: boolean }[];
  /** Base64. */
  data: string;
}

export const KAMINO_DEPOSIT = anchorDiscriminator('deposit_reserve_liquidity_and_obligation_collateral_v2');
export const KAMINO_REPAY = anchorDiscriminator('repay_obligation_liquidity_v2');
export const KAMINO_REFRESH_RESERVE = anchorDiscriminator('refresh_reserve');
export const KAMINO_REFRESH_OBLIGATION = anchorDiscriminator('refresh_obligation');
export const KAMINO_LIQUIDATE = anchorDiscriminator('liquidate_obligation_and_redeem_reserve_collateral_v2');
export const ORCA_COLLECT_FEES = anchorDiscriminator('collect_fees');
export const ORCA_UPDATE_FEES_AND_REWARDS = anchorDiscriminator('update_fees_and_rewards');
export const ORCA_INCREASE_LIQUIDITY_BY_TOKEN_AMOUNTS_V2 = anchorDiscriminator(
  'increase_liquidity_by_token_amounts_v2',
);
export const ORCA_BY_TOKEN_AMOUNTS = Uint8Array.of(0);
export const PUMP_FUN_BUY = anchorDiscriminator('buy');
export const PUMP_FUN_SELL = anchorDiscriminator('sell');
export const PUMP_TRACK_VOLUME = Uint8Array.of(1);
export const OPTION_NONE = Uint8Array.of(0);
export const BORSH_FALSE = Uint8Array.of(0);
export const BORSH_TRUE = Uint8Array.of(1);
