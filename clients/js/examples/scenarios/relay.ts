/**
 * Two small templates for nested-run testing (`captureReturnData` + `readBytes` + `setReturnData`).
 */
import { BALLISTA_PROGRAM_ADDRESS, INSTRUCTION_RUN, account, data, defineTemplate, expression, step } from '@jac0xb/ballista';
import { addressBytes } from '../protocols/shared.js';

const ballista = addressBytes(BALLISTA_PROGRAM_ADDRESS);

export const returnClaim = defineTemplate({
  inputs: { claimed: { type: 'u64' } },
  accounts: {},
  steps: [step.setReturnData([data.encode('u64', expression.input('claimed'))], 'returnTheClaim')],
});

export const ballistaRelay = defineTemplate({
  inputs: {
    /** The next run's data after `[INSTRUCTION_RUN, run_flags=0]`. */
    nextRun: { type: 'bytes', maxLength: 512 },
  },
  accounts: {
    ballista: { executable: true, address: ballista },
    next: {},
  },
  accountGroups: ['nextAccounts'],
  steps: [
    step.invoke({
      program: account.fixed('ballista'),
      programAddress: ballista,
      accounts: [{ account: account.fixed('next'), signer: false, writable: false }],
      accountGroup: 'nextAccounts',
      data: [data.literal(Uint8Array.of(INSTRUCTION_RUN, 0)), data.encode('bytes', expression.input('nextRun'))],
      label: 'runNext',
    }),
    step.captureReturnData('nextReturn', { expectedProgram: account.fixed('ballista'), label: 'captureNextResult' }),
    step.let('returned', expression.readBytes(expression.variable('nextReturn'), 0, 'u64'), 'readNextResult'),
    step.setReturnData([data.encode('u64', expression.variable('returned'))], 'passTheResultUp'),
  ],
});
