/**
 * A split sell: one Jupiter route, sold in equal slices by a count loop (BVM2).
 *
 * Upgrades to BVM2:
 * - 8-byte Anchor discriminator on Pyth `PriceUpdateV2`
 * - Whole `routeArgs` inspected via `readBytes` + `sliceBytes`
 * - `guardSignerGroup` on `routeAccounts`
 */
import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  data,
  defineModule,
  defineTemplate,
  expression,
  step,
  tokenTransfer,
  type Step,
} from '@jac0xb/ballista';
import {
  JUPITER_ROUTE,
  JUPITER_ROUTE_MAX_ARGS_LENGTH,
  JUPITER_ROUTE_MIN_ARGS_LENGTH,
  JUPITER_ROUTE_TAIL_LENGTH,
  JUPITER_V6,
  PYTH,
  PYTH_RECEIVER,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_MINT_OFFSET,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  WRAPPED_SOL_MINT,
  addressBytes,
} from '../protocols/shared.js';

export const USDC_MINT = 'EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v' as const;
export const SOL_USD_EXPONENT = -8;
const SOL_USD_SCALE = 10n ** 11n;
export const SLICE_EVENT_TAG = new TextEncoder().encode('SLCE');
export const MAX_SLICES = 8;
export const MAX_PAYOUTS = 4;
export const MAX_PLATFORM_FEE_BPS = 0n;

const balanceOf = (name: string) => expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');
const variable = expression.variable;
const input = expression.input;
const TOKEN_PROGRAMS = [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES];

export const splitSellInputs = {
  feedId: { type: 'pubkey' },
  routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
  toleranceBps: { type: 'u64' },
  slices: { type: 'u64' },
} as const;

export const splitSellAccounts = {
  jupiter: { executable: true, address: addressBytes(JUPITER_V6) },
  tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
  priceUpdate: {
    owner: addressBytes(PYTH_RECEIVER),
    minDataLength: PYTH.length,
    discriminator: PYTH.discriminator,
  },
  seller: { signer: true },
  sourceAta: { writable: true, owners: TOKEN_PROGRAMS, minDataLength: TOKEN_ACCOUNT_LENGTH },
  destinationAta: { writable: true, owners: TOKEN_PROGRAMS, minDataLength: TOKEN_ACCOUNT_LENGTH },
} as const;

export const payoutBatch = {
  maxIterations: MAX_PAYOUTS,
  minIterations: 1,
  row: {
    recipientAta: { writable: true, owners: TOKEN_PROGRAMS, minDataLength: TOKEN_ACCOUNT_LENGTH },
  },
  rowInputs: { amount: { type: 'u64' } },
} as const;

export function splitSellSteps(): Step[] {
  const priceUpdate = account.fixed('priceUpdate');
  const mintOf = (name: string) => expression.accountData(account.fixed(name), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey');
  const ownerOf = (name: string) => expression.accountData(account.fixed(name), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey');
  const routeArgs = input('routeArgs');
  const planLen = variable('planLen');
  return [
    step.require(
      expression.equal(
        expression.accountData(priceUpdate, PYTH.verificationLevel, 'u8'),
        expression.u64(PYTH.verificationLevelFull),
      ),
      'priceIsFullyVerified',
    ),
    step.require(
      expression.equal(expression.accountData(priceUpdate, PYTH.feedId, 'pubkey'), input('feedId')),
      'priceIsTheExpectedFeed',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(expression.clockUnixTimestamp(), expression.accountData(priceUpdate, PYTH.publishTime, 'i64')),
        expression.i64(60),
      ),
      'oracleIsFresh',
    ),
    step.require(
      expression.equal(expression.accountData(priceUpdate, PYTH.exponent, 'i32'), expression.i64(SOL_USD_EXPONENT)),
      'priceIsInSolUsdUnits',
    ),
    step.let('oraclePrice', expression.cast('u64', expression.accountData(priceUpdate, PYTH.price, 'i64')), 'readOraclePrice'),
    step.require(expression.greaterThan(variable('oraclePrice'), expression.u64(0)), 'oraclePriceIsPositive'),

    step.require(
      expression.equal(mintOf('sourceAta'), expression.pubkey(addressBytes(WRAPPED_SOL_MINT))),
      'sourceHoldsWrappedSol',
    ),
    step.require(expression.equal(mintOf('destinationAta'), expression.pubkey(addressBytes(USDC_MINT))), 'destinationHoldsUsdc'),
    step.let('sellerKey', expression.accountKey('seller')),
    step.require(expression.equal(ownerOf('sourceAta'), variable('sellerKey')), 'sellsTheSellersOwnTokens'),
    step.require(expression.equal(ownerOf('destinationAta'), variable('sellerKey')), 'proceedsGoToTheSeller'),

    step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
    step.require(expression.greaterThanOrEqual(variable('routeLen'), expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)), 'routeArgsWellFormed'),
    step.let('planLen', expression.subtract(variable('routeLen'), expression.u64(JUPITER_ROUTE_TAIL_LENGTH)), 'computePlanLen'),
    step.let('quotedInAmount', expression.readBytes(routeArgs, planLen, 'u64'), 'readQuotedInAmount'),
    step.let('quotedOutAmount', expression.readBytes(routeArgs, expression.add(planLen, expression.u64(8)), 'u64'), 'readQuotedOutAmount'),
    step.let('slippageBps', expression.readBytes(routeArgs, expression.add(planLen, expression.u64(16)), 'u16'), 'readSlippageBps'),
    step.let('platformFeeBps', expression.readBytes(routeArgs, expression.add(planLen, expression.u64(18)), 'u8'), 'readPlatformFeeBps'),
    step.require(
      expression.lessThanOrEqual(variable('platformFeeBps'), expression.u64(MAX_PLATFORM_FEE_BPS)),
      'platformFeeWithinCap',
    ),
    step.guardSignerGroup({
      group: 'routeAccounts',
      signer: account.fixed('seller'),
      allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
      allowSignerWritable: true,
      label: 'guardRouteAccounts',
    }),

    step.require(expression.greaterThan(input('slices'), expression.u64(0)), 'atLeastOneSlice'),
    step.let('slice', expression.divide(balanceOf('sourceAta'), input('slices')), 'sizeTheSlice'),
    step.let(
      'sliceQuote',
      expression.multiplyDivide(variable('quotedOutAmount'), variable('slice'), variable('quotedInAmount')),
      'rescaleQuoteToTheSlice',
    ),
    step.let(
      'sliceFloor',
      expression.multiplyDivide(
        expression.multiplyDivide(variable('slice'), variable('oraclePrice'), expression.u64(SOL_USD_SCALE)),
        expression.subtract(expression.u64(10_000), input('toleranceBps')),
        expression.u64(10_000),
      ),
      'computeSliceFloor',
    ),
    step.let('routePlan', expression.sliceBytes(routeArgs, 0, planLen), 'sliceRoutePlan'),

    step.let('totalReceived', expression.u64(0)),
    step.repeat(
      input('slices'),
      [
        step.let('sourceBefore', balanceOf('sourceAta'), 'readSourceBeforeSlice'),
        step.let('proceedsBefore', balanceOf('destinationAta'), 'readProceedsBeforeSlice'),
        step.invoke({
          program: account.fixed('jupiter'),
          accounts: [
            { account: account.fixed('tokenProgram'), signer: false, writable: false },
            { account: account.fixed('seller'), signer: true, writable: false },
            { account: account.fixed('sourceAta'), signer: false, writable: true },
            { account: account.fixed('destinationAta'), signer: false, writable: true },
          ],
          accountGroup: 'routeAccounts',
          data: [
            data.literal(JUPITER_ROUTE),
            data.encode('bytes', variable('routePlan')),
            data.encode('u64', variable('slice')),
            data.encode('u64', variable('sliceQuote')),
            data.encode('u16', variable('slippageBps')),
            data.encode('u8', variable('platformFeeBps')),
          ],
          label: 'sellSlice',
        }),
        step.let('sold', expression.subtract(variable('sourceBefore'), balanceOf('sourceAta')), 'measureSliceSold'),
        step.require(expression.equal(variable('sold'), variable('slice')), 'soldExactlyTheSlice'),
        step.let('received', expression.subtract(balanceOf('destinationAta'), variable('proceedsBefore')), 'measureSliceReceived'),
        step.require(expression.greaterThanOrEqual(variable('received'), variable('sliceFloor')), 'sliceBeatTheOracle'),
        step.emit(
          [
            data.literal(SLICE_EVENT_TAG),
            data.encode('u8', expression.loopIndex()),
            data.encode('u64', variable('sold')),
            data.encode('u64', variable('received')),
          ],
          'logSlice',
        ),
        step.assign('totalReceived', expression.add(variable('totalReceived'), variable('received')), 'addToTotalReceived'),
      ],
      { max: MAX_SLICES, carry: ['totalReceived'], label: 'sellSlices' },
    ),
  ];
}

/** Reusable compile-time `TemplateModule` for split-sell (zero extra SVM CPI frames when inlined!). */
export const splitSellModule = defineModule({
  inputs: splitSellInputs,
  accounts: splitSellAccounts,
  accountGroups: ['routeAccounts'],
  steps: splitSellSteps(),
  exports: ['totalReceived'],
});

const returnTotalReceived = () =>
  step.setReturnData([data.encode('u64', variable('totalReceived'))], 'returnTotalReceived');

export function payoutSteps(options: { source: string; payer: string; bound: string; label: string }): Step[] {
  return [
    step.let('paid', expression.u64(0)),
    step.forEach(
      [
        step.assign('paid', expression.add(variable('paid'), expression.rowInput('amount')), 'addUpPayouts'),
        step.require(expression.lessThanOrEqual(variable('paid'), variable(options.bound)), options.label),
        tokenTransfer({
          tokenProgram: account.fixed('tokenProgram'),
          source: account.fixed(options.source),
          destination: account.iteration('recipientAta'),
          authority: account.fixed(options.payer),
          amount: expression.rowInput('amount'),
          label: 'payRecipient',
        }),
      ],
      { carry: ['paid'], label: 'payRecipients' },
    ),
  ];
}

export const splitSellPayout = defineTemplate({
  inputs: splitSellInputs,
  accounts: splitSellAccounts,
  batch: payoutBatch,
  accountGroups: ['routeAccounts'],
  steps: [
    ...splitSellSteps(),
    ...payoutSteps({ source: 'destinationAta', payer: 'seller', bound: 'totalReceived', label: 'payoutsWithinProceeds' }),
    returnTotalReceived(),
  ],
});

export const splitSellInner = defineTemplate({
  inputs: splitSellInputs,
  accounts: splitSellAccounts,
  accountGroups: ['routeAccounts'],
  steps: [...splitSellSteps(), returnTotalReceived()],
});
