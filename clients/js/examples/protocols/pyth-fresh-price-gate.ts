/**
 * Run a Jupiter swap only on a fresh, confident Pyth price in a band:
 * docs/examples/protocols/pyth-gate.md.
 */
// #region template
import {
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
  JUPITER_V6,
  PYTH,
  PYTH_RECEIVER,
  addressBytes,
} from './shared.js';

const price = expression.accountData(account.fixed('priceUpdate'), PYTH.price, 'i64');
const confidence = expression.accountData(account.fixed('priceUpdate'), PYTH.confidence, 'u64');
const publishTime = expression.accountData(account.fixed('priceUpdate'), PYTH.publishTime, 'i64');

/** The route's platform fee account and rate are chosen by whoever builds the run: cap the rate. */
export const MAX_PLATFORM_FEE_BPS = 0n;

const routeArgs = expression.input('routeArgs');
const routeLen = expression.variable('routeLen');

export const pythFreshPriceGate = defineTemplate({
  inputs: {
    feedId: { type: 'pubkey' },
    exponent: { type: 'i32' },
    maximumAge: { type: 'i64' },
    maximumConfidence: { type: 'u64' },
    floorPrice: { type: 'i64' },
    ceilingPrice: { type: 'i64' },
    /** Complete Jupiter `route` args after the 8-byte discriminator. */
    routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
  },
  accounts: {
    priceUpdate: {
      owner: addressBytes(PYTH_RECEIVER),
      minDataLength: PYTH.length,
      discriminator: PYTH.discriminator,
    },
    actionProgram: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    actor: { signer: true, writable: true },
    sourceAta: { writable: true },
    destinationAta: { writable: true },
  },
  accountGroups: ['actionAccounts'],
  steps: [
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
        expression.input('feedId'),
      ),
      'priceIsTheExpectedFeed',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('priceUpdate'), PYTH.exponent, 'i32'),
        expression.input('exponent'),
      ),
      'priceExponentIsExpected',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(expression.clockUnixTimestamp(), publishTime),
        expression.input('maximumAge'),
      ),
      'priceIsFresh',
    ),
    step.require(
      expression.lessThanOrEqual(confidence, expression.input('maximumConfidence')),
      'publishersAgree',
    ),
    step.require(expression.greaterThanOrEqual(price, expression.input('floorPrice')), 'priceAboveFloor'),
    step.require(expression.lessThanOrEqual(price, expression.input('ceilingPrice')), 'priceBelowCeiling'),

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
    step.guardSignerGroup({
      group: 'actionAccounts',
      signer: account.fixed('actor'),
      allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
      allowSignerWritable: true,
      label: 'guardActionAccounts',
    }),
    step.invoke({
      program: account.fixed('actionProgram'),
      accounts: [
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('actor'), signer: true, writable: false },
        { account: account.fixed('sourceAta'), signer: false, writable: true },
        { account: account.fixed('destinationAta'), signer: false, writable: true },
      ],
      accountGroup: 'actionAccounts',
      data: [data.literal(JUPITER_ROUTE), data.encode('bytes', routeArgs)],
      label: 'actOnTheOracle',
    }),
  ],
});
// #endregion template

export const compiled = compileTemplate(pythFreshPriceGate);
