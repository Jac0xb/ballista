/**
 * Scenario B: both nested Ballista run (`captureReturnData` + `readBytes`) AND BVM2 compile-time
 * module inlining (`step.inline(splitSellModule, ...)` with 0 extra SVM CPI frames!).
 */
import {
  BALLISTA_PROGRAM_ADDRESS,
  INSTRUCTION_RUN,
  account,
  data,
  defineTemplate,
  expression,
  step,
} from '@jac0xb/ballista';
import { addressBytes } from '../protocols/shared.js';
import { payoutBatch, payoutSteps, splitSellAccounts, splitSellModule } from './split-sell.js';

export const TEST_CREATOR = '2WGAww33k4mjMVckFknzzv62LcCSY7Q57mA75n1vwDmB';
export const INNER_TEMPLATE_ID = 31;
export const INNER_TEMPLATE_ADDRESS = 'BdqkiRneA8meWntv1JEDTxdFcg8xsxRLr9EEVgycUTQ3';
export const PAYOUT_EVENT_TAG = new TextEncoder().encode('PAID');

const ballista = addressBytes(BALLISTA_PROGRAM_ADDRESS);

/** Nested Ballista run calling `splitSellInner` via CPI + `captureReturnData` + `readBytes`. */
export const nestedSplitSellPayout = defineTemplate({
  inputs: {
    /** `splitSellInner`'s run data after `[INSTRUCTION_RUN, run_flags=0]`. */
    innerRun: { type: 'bytes', maxLength: 512 },
  },
  accounts: {
    ballista: { executable: true, address: ballista },
    innerTemplate: { address: addressBytes(INNER_TEMPLATE_ADDRESS) },
    ...splitSellAccounts,
  },
  batch: payoutBatch,
  accountGroups: ['routeAccounts'],
  steps: [
    step.invoke({
      program: account.fixed('ballista'),
      programAddress: ballista,
      accounts: [
        { account: account.fixed('innerTemplate'), signer: false, writable: false },
        ...Object.entries(splitSellAccounts).map(([name, constraint]) => ({
          account: account.fixed(name),
          signer: 'signer' in constraint && constraint.signer,
          writable: 'writable' in constraint && constraint.writable,
        })),
      ],
      accountGroup: 'routeAccounts',
      data: [data.literal(Uint8Array.of(INSTRUCTION_RUN, 0)), data.encode('bytes', expression.input('innerRun'))],
      label: 'runInnerSplitSell',
    }),
    step.captureReturnData('innerReturn', { expectedProgram: account.fixed('ballista'), label: 'captureInnerReturn' }),
    step.let('innerTotal', expression.readBytes(expression.variable('innerReturn'), 0, 'u64'), 'readInnerTotal'),
    ...payoutSteps({ source: 'destinationAta', payer: 'seller', bound: 'innerTotal', label: 'payoutsWithinInnerTotal' }),
    step.emit(
      [
        data.literal(PAYOUT_EVENT_TAG),
        data.encode('u64', expression.variable('innerTotal')),
        data.encode('u64', expression.variable('paid')),
      ],
      'logPayout',
    ),
  ],
});

/**
 * Compile-time inlined version of `nestedSplitSellPayout` using `step.inline(splitSellModule)`.
 * Composes `splitSellModule` and `payoutSteps` into a single `BVM2` template with 0 extra SVM CPI frames!
 */
export const inlinedSplitSellPayout = defineTemplate({
  accounts: {},
  batch: payoutBatch,
  steps: [
    step.inline(
      splitSellModule,
      {
        bindExports: { totalReceived: 'innerTotal' },
        prefixLabels: false,
      },
      'inlineSplitSell',
    ),
    ...payoutSteps({ source: 'destinationAta', payer: 'seller', bound: 'innerTotal', label: 'payoutsWithinInnerTotal' }),
    step.emit(
      [
        data.literal(PAYOUT_EVENT_TAG),
        data.encode('u64', expression.variable('innerTotal')),
        data.encode('u64', expression.variable('paid')),
      ],
      'logPayout',
    ),
  ],
});
