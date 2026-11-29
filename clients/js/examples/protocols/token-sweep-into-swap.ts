/** Sell a token account's whole balance through Jupiter: docs/examples/protocols/token-sweep.md. */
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
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  addressBytes,
} from './shared.js';

const balanceOf = (name: string) =>
  expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

/** The route's platform fee account and rate are chosen by whoever builds the run: cap the rate. */
export const MAX_PLATFORM_FEE_BPS = 0n;

const routeArgs = expression.input('routeArgs');
const planLen = expression.variable('planLen');

export const tokenSweepIntoSwap = defineTemplate({
  inputs: {
    /** Complete Jupiter `route` args after the 8-byte discriminator (sliced & rescaled on-chain). */
    routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
    /** Do not sell less than this. */
    dustFloor: { type: 'u64' },
  },
  accounts: {
    jupiter: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    seller: { signer: true, writable: true },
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
  },
  accountGroups: ['routeAccounts'],
  steps: [
    step.let('sellerKey', expression.accountKey('seller')),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('sellerKey'),
      ),
      'sweepsTheSellersOwnBalance',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('destinationAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('sellerKey'),
      ),
      'proceedsGoToTheSeller',
    ),
    step.let('available', balanceOf('sourceAta'), 'readSellableBalance'),
    step.require(
      expression.greaterThan(expression.variable('available'), expression.input('dustFloor')),
      'worthSelling',
    ),

    // Parse Jupiter `routeArgs` tail directly in-VM via `readBytes` + `sliceBytes`.
    step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
    step.require(
      expression.greaterThanOrEqual(expression.variable('routeLen'), expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)),
      'routeArgsWellFormed',
    ),
    step.let(
      'planLen',
      expression.subtract(expression.variable('routeLen'), expression.u64(JUPITER_ROUTE_TAIL_LENGTH)),
      'computePlanLen',
    ),
    step.let('quotedInAmount', expression.readBytes(routeArgs, planLen, 'u64'), 'readQuotedInAmount'),
    step.let(
      'quotedOutAmount',
      expression.readBytes(routeArgs, expression.add(planLen, expression.u64(8)), 'u64'),
      'readQuotedOutAmount',
    ),
    step.let(
      'slippageBps',
      expression.readBytes(routeArgs, expression.add(planLen, expression.u64(16)), 'u16'),
      'readSlippageBps',
    ),
    step.let(
      'platformFeeBps',
      expression.readBytes(routeArgs, expression.add(planLen, expression.u64(18)), 'u8'),
      'readPlatformFeeBps',
    ),
    step.require(
      expression.lessThanOrEqual(expression.variable('platformFeeBps'), expression.u64(MAX_PLATFORM_FEE_BPS)),
      'platformFeeWithinCap',
    ),
    step.let(
      'quotedOut',
      expression.multiplyDivide(
        expression.variable('quotedOutAmount'),
        expression.variable('available'),
        expression.variable('quotedInAmount'),
      ),
      'rescaleQuoteToBalance',
    ),
    step.guardSignerGroup({
      group: 'routeAccounts',
      signer: account.fixed('seller'),
      allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
      allowSignerWritable: true,
      label: 'guardRouteAccounts',
    }),
    step.snapshot('proceedsBefore', balanceOf('destinationAta'), 'readProceedsBefore'),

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
        data.encode('bytes', expression.sliceBytes(routeArgs, 0, planLen)),
        data.encode('u64', expression.variable('available')),
        data.encode('u64', expression.variable('quotedOut')),
        data.encode('u16', expression.variable('slippageBps')),
        data.encode('u8', expression.variable('platformFeeBps')),
      ],
      label: 'sell',
    }),

    step.require(
      expression.greaterThanOrEqual(
        expression.subtract(balanceOf('destinationAta'), expression.snapshot('proceedsBefore')),
        expression.multiplyDivide(
          expression.variable('quotedOut'),
          expression.subtract(expression.u64(10_000), expression.variable('slippageBps')),
          expression.u64(10_000),
        ),
      ),
      'saleMetTheQuote',
    ),
    step.require(
      expression.lessThanOrEqual(balanceOf('sourceAta'), expression.input('dustFloor')),
      'nothingMeaningfulLeftBehind',
    ),
  ],
});
// #endregion template

export const compiled = compileTemplate(tokenSweepIntoSwap);
