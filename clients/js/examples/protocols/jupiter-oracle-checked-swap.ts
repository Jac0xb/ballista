/**
 * Sell SOL for USDC through Jupiter, checked against Pyth's price:
 * docs/examples/protocols/jupiter-oracle-swap.md.
 *
 * Showcases BVM2:
 * - 8-byte Anchor discriminator on `PriceUpdateV2`
 * - Whole `routeArgs: bytes` inspected via `readBytes` (1 input instead of 5)
 * - `guardSignerGroup` locking down the forwarded `routeAccounts` group
 * - Structured `step.if` / `else` for Pyth decimal scaling
 */
// #region template
import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  data,
  defineTemplate,
  expression,
  step,
} from '@jac0xb/ballista';
import {
  JUPITER_ROUTE,
  JUPITER_ROUTE_MAX_ARGS_LENGTH,
  JUPITER_ROUTE_MIN_ARGS_LENGTH,
  JUPITER_ROUTE_TAIL_LENGTH,
  JUPITER_V6,
  PYTH,
  PYTH_RECEIVER,
  SPL_MINT,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_MINT_OFFSET,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  USDC_MINT,
  WRAPPED_SOL_MINT,
  addressBytes,
  pythFeedId,
} from './shared.js';

const balanceOf = (name: string) =>
  expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

/** The route's platform fee account and rate are chosen by whoever builds the run: cap the rate. */
export const MAX_PLATFORM_FEE_BPS = 0n;

/** The Pyth feed the price must come from: SOL/USD. */
export const FEED_ID = pythFeedId('ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d');

/** 1%, in basis points: how far below the oracle's valuation the fill may land. */
export const TOLERANCE_BPS = 100n;

const routeArgs = expression.input('routeArgs');
const routeLen = expression.variable('routeLen');

export const jupiterOracleCheckedSwap = defineTemplate({
  inputs: {
    /** Complete Jupiter `route` args after the 8-byte discriminator. */
    routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
  },
  accounts: {
    jupiter: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    priceUpdate: {
      owner: addressBytes(PYTH_RECEIVER),
      minDataLength: PYTH.length,
      discriminator: PYTH.discriminator,
    },
    trader: { signer: true, writable: true },
    sourceAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    destinationAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    sourceMint: {
      address: addressBytes(WRAPPED_SOL_MINT),
      owner: TOKEN_PROGRAM_ADDRESS_BYTES,
      minDataLength: SPL_MINT.length,
    },
    destinationMint: {
      address: addressBytes(USDC_MINT),
      owner: TOKEN_PROGRAM_ADDRESS_BYTES,
      minDataLength: SPL_MINT.length,
    },
  },
  accountGroups: ['routeAccounts'],
  steps: [
    // Verify Pyth verification level (`Full`), feed ID, and freshness.
    step.require(
      expression.equal(
        expression.accountData(account.fixed('priceUpdate'), PYTH.verificationLevel, 'u8'),
        expression.u64(PYTH.verificationLevelFull),
      ),
      'priceIsFullyVerified',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('priceUpdate'), PYTH.feedId, 'pubkey'),
        expression.pubkey(FEED_ID),
      ),
      'priceIsTheExpectedFeed',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(
          expression.clockUnixTimestamp(),
          expression.accountData(account.fixed('priceUpdate'), PYTH.publishTime, 'i64'),
        ),
        expression.i64(60),
      ),
      'oracleIsFresh',
    ),

    // Each token account must hold the mint whose decimals scale it and belong to the trader.
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey'),
        expression.accountField(account.fixed('sourceMint'), 'key'),
      ),
      'sourceHoldsTheSourceMint',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('destinationAta'), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey'),
        expression.accountField(account.fixed('destinationMint'), 'key'),
      ),
      'destinationHoldsTheDestinationMint',
    ),
    step.let('traderKey', expression.accountKey('trader')),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('traderKey'),
      ),
      'sellsTheTradersOwnTokens',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('destinationAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('traderKey'),
      ),
      'proceedsGoToTheTrader',
    ),

    // Decimal scale = destinationDecimals + pythExponent - sourceDecimals.
    step.let(
      'scale',
      expression.subtract(
        expression.add(
          expression.cast('i64', expression.accountData(account.fixed('destinationMint'), SPL_MINT.decimals, 'u8')),
          expression.accountData(account.fixed('priceUpdate'), PYTH.exponent, 'i32'),
        ),
        expression.cast('i64', expression.accountData(account.fixed('sourceMint'), SPL_MINT.decimals, 'u8')),
      ),
      'computeDecimalScale',
    ),
    step.let(
      'oraclePrice',
      expression.accountData(account.fixed('priceUpdate'), PYTH.price, 'i64'),
      'readOraclePrice',
    ),
    step.require(
      expression.greaterThan(expression.variable('oraclePrice'), expression.i64(0)),
      'oraclePriceIsPositive',
    ),

    // Inspect whole `routeArgs` directly via `readBytes` (healing the 5-input ABI).
    step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
    step.require(
      expression.greaterThanOrEqual(routeLen, expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)),
      'routeArgsWellFormed',
    ),
    step.let(
      'platformFeeBps',
      expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'),
      'readPlatformFeeBps',
    ),
    step.require(
      expression.lessThanOrEqual(expression.variable('platformFeeBps'), expression.u64(MAX_PLATFORM_FEE_BPS)),
      'platformFeeWithinCap',
    ),
    step.let(
      'inAmount',
      expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(JUPITER_ROUTE_TAIL_LENGTH)), 'u64'),
      'readInAmount',
    ),

    // Guard forwarded route accounts so no other writable token account or authority of `trader` is drained.
    step.guardSignerGroup({
      group: 'routeAccounts',
      signer: account.fixed('trader'),
      allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
      allowSignerWritable: true,
      label: 'guardRouteAccounts',
    }),

    step.snapshot('sourceBefore', balanceOf('sourceAta'), 'readSourceBeforeSwap'),
    step.snapshot('balanceBefore', balanceOf('destinationAta'), 'readBalanceBeforeSwap'),

    step.invoke({
      program: account.fixed('jupiter'),
      accounts: [
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('trader'), signer: true, writable: false },
        { account: account.fixed('sourceAta'), signer: false, writable: true },
        { account: account.fixed('destinationAta'), signer: false, writable: true },
      ],
      accountGroup: 'routeAccounts',
      data: [data.literal(JUPITER_ROUTE), data.encode('bytes', routeArgs)],
      label: 'swap',
    }),

    step.let(
      'sold',
      expression.subtract(expression.snapshot('sourceBefore'), balanceOf('sourceAta')),
      'measureAmountSold',
    ),
    step.require(
      expression.equal(expression.variable('sold'), expression.variable('inAmount')),
      'soldTheRouteInput',
    ),

    // Compute oracle valuation using structured `step.if` / `else` so only one power-of-10 runs.
    step.let(
      'scaled',
      expression.multiply(
        expression.cast('u128', expression.variable('sold')),
        expression.cast('u128', expression.variable('oraclePrice')),
      ),
      'computeRawValue',
    ),
    step.if(
      expression.greaterThanOrEqual(expression.variable('scale'), expression.i64(0)),
      [
        step.assign(
          'scaled',
          expression.multiply(
            expression.variable('scaled'),
            expression.powerOfTen(expression.cast('u64', expression.variable('scale'))),
          ),
        ),
      ],
      [
        step.assign(
          'scaled',
          expression.divide(
            expression.variable('scaled'),
            expression.powerOfTen(expression.cast('u64', expression.neg(expression.variable('scale')))),
          ),
        ),
      ],
      'scaleByDecimals',
    ),
    step.let(
      'fairOut',
      expression.cast(
        'u64',
        expression.multiplyDivide(
          expression.variable('scaled'),
          expression.u128(10_000n - TOLERANCE_BPS),
          expression.u128(10_000),
        ),
      ),
      'computeOracleFloor',
    ),
    step.require(
      expression.greaterThanOrEqual(
        expression.subtract(balanceOf('destinationAta'), expression.snapshot('balanceBefore')),
        expression.variable('fairOut'),
      ),
      'fillBeatTheOracle',
    ),
  ],
});
// #endregion template

export const compiled = compileTemplate(jupiterOracleCheckedSwap);
