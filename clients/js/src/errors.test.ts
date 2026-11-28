import { describe, expect, test } from 'vitest';

import {
  BALLISTA_PROGRAM_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  decodeBallistaError,
  decodeBallistaFailure,
  defineTemplate,
  explainRunError,
  expression,
  failedInvocation,
  failedProgram,
  step,
  systemTransfer,
} from './index.js';

const budgeted = compileTemplate(
  defineTemplate({
    inputs: { amount: { type: 'u64' }, budget: { type: 'u64' } },
    accounts: {
      systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
      source: { signer: true, writable: true },
    },
    batch: { maxIterations: 3, row: { recipient: { writable: true } } },
    steps: [
      step.let('total', expression.u64(0)),
      step.forEach(
        [
          systemTransfer({
            systemProgram: account.fixed('systemProgram'),
            from: account.fixed('source'),
            to: account.iteration('recipient'),
            lamports: expression.input('amount'),
            label: 'pay',
          }),
          step.assign('total', expression.add(expression.variable('total'), expression.input('amount'))),
        ],
        { carry: ['total'] },
      ),
      step.require(expression.lessThanOrEqual(expression.variable('total'), expression.input('budget')), 'withinBudget'),
    ],
  }),
);

describe('error decoding', () => {
  test('splits all 58 runtime (6000..=6057) and 39 verifier (6100..=6138) codes into kind and context', () => {
    expect(decodeBallistaError(6000)).toMatchObject({ name: 'InvalidInstructionData', source: 'runtime' });
    expect(decodeBallistaError(6001)).toMatchObject({ name: 'InvalidTemplateAccount', source: 'runtime' });
    expect(decodeBallistaError(6005)).toMatchObject({ name: 'TemplateImmutable', source: 'runtime' });
    expect(decodeBallistaError(6009)).toMatchObject({ name: 'CapabilityMismatch', source: 'runtime' });
    expect(decodeBallistaError(6018)).toEqual({
      code: 6018,
      kind: 6018,
      name: 'RequirementFailed',
      context: 0,
      source: 'runtime',
    });
    expect(decodeBallistaError((8 << 16) | 6018)).toMatchObject({ name: 'RequirementFailed', context: 8 });
    expect(decodeBallistaError((65 << 16) | 6024)).toMatchObject({ name: 'CpiAccountLimitExceeded', context: 65 });
    expect(decodeBallistaError((4 << 16) | 6025)).toMatchObject({ name: 'LoopCountExceeded', context: 4, source: 'runtime' });
    expect(decodeBallistaError((4 << 16) | 6026)).toMatchObject({ name: 'InstructionOutOfRange', context: 4 });
    expect(decodeBallistaError((3 << 16) | 6027)).toMatchObject({ name: 'BytesOutOfRange', context: 3 });
    expect(decodeBallistaError(6028)).toMatchObject({ name: 'WritableAccountBytesRead', source: 'runtime' });
    expect(decodeBallistaError((2 << 16) | 6029)).toMatchObject({ name: 'StrictReadonlyViolation', context: 2 });
    expect(decodeBallistaError((5 << 16) | 6030)).toMatchObject({ name: 'SignerGroupViolation', context: 5 });
    expect(decodeBallistaError(((0xffff << 16) | 6031) >>> 0)).toMatchObject({ name: 'InvalidPostCondition', context: 0xffff });
    expect(decodeBallistaError((2 << 16) | 6032)).toMatchObject({ name: 'PostConditionFailed', context: 2 });
    expect(decodeBallistaError(6033)).toMatchObject({ name: 'AccountNotWritable', source: 'runtime' });
    expect(decodeBallistaError(6034)).toMatchObject({ name: 'InvalidGrantAccount', source: 'runtime' });
    expect(decodeBallistaError(6045)).toMatchObject({ name: 'GrantRequired', source: 'runtime' });
    expect(decodeBallistaError((6 << 16) | 6048)).toMatchObject({ name: 'BoundParamsOutOfRange', context: 6, source: 'runtime' });
    expect(decodeBallistaError((7 << 16) | 6049)).toMatchObject({ name: 'GrantStateOutOfBounds', context: 7, source: 'runtime' });
    expect(decodeBallistaError((9 << 16) | 6050)).toMatchObject({ name: 'InvalidDutchBounty', context: 9, source: 'runtime' });
    expect(decodeBallistaError(6051)).toMatchObject({ name: 'GrantTemplateMismatch', source: 'runtime' });
    expect(decodeBallistaError(6052)).toMatchObject({ name: 'InvalidFeeConfig', source: 'runtime' });
    expect(decodeBallistaError(6053)).toMatchObject({ name: 'FeeConfigAlreadyInitialized', source: 'runtime' });
    expect(decodeBallistaError(6054)).toMatchObject({ name: 'InvalidFeeAuthority', source: 'runtime' });
    expect(decodeBallistaError(6055)).toMatchObject({ name: 'FeeConfigFrozen', source: 'runtime' });
    expect(decodeBallistaError(6056)).toMatchObject({ name: 'FeeExceedsCap', source: 'runtime' });
    expect(decodeBallistaError(6057)).toMatchObject({ name: 'InvalidFeeTreasury', source: 'runtime' });
    expect(decodeBallistaError(6058)).toBeUndefined();
    expect(decodeBallistaError(6099)).toBeUndefined();

    expect(decodeBallistaError((3 << 16) | 6115)).toMatchObject({ name: 'InvalidCpi', context: 3, source: 'verifier' });
    expect(decodeBallistaError(6125)).toMatchObject({ name: 'ExcessiveComputeUnits', source: 'verifier' });
    expect(decodeBallistaError(6131)).toMatchObject({ name: 'InvalidMinIterations', source: 'verifier' });
    expect(decodeBallistaError(6132)).toMatchObject({ name: 'TooManyAccountGroups', source: 'verifier' });
    expect(decodeBallistaError((2 << 16) | 6133)).toMatchObject({ name: 'InvalidLoop', context: 2, source: 'verifier' });
    expect(decodeBallistaError((4 << 16) | 6134)).toMatchObject({ name: 'InvalidBranch', context: 4, source: 'verifier' });
    expect(decodeBallistaError((5 << 16) | 6135)).toMatchObject({ name: 'InvalidOutput', context: 5, source: 'verifier' });
    expect(decodeBallistaError(6136)).toMatchObject({ name: 'InvalidIntrospection', source: 'verifier' });
    expect(decodeBallistaError(6137)).toMatchObject({ name: 'InvalidAccountGroup', source: 'verifier' });
    expect(decodeBallistaError((0x0810 << 16) | 6138)).toMatchObject({
      name: 'VaultPolicyNotEligible',
      context: 0x0810,
      source: 'verifier',
    });
    expect(decodeBallistaError(6139)).toBeUndefined();
    expect(decodeBallistaError(1)).toBeUndefined();
    expect(decodeBallistaError(-1)).toBeUndefined();
  });

  test('explains a failed require by its step and label', () => {
    const requirePc = budgeted.sourceMap.findLast((entry) => entry.label === 'withinBudget')!.pc;
    const explanation = explainRunError((requirePc << 16) | 6018, budgeted);
    expect(explanation).toMatchObject({
      error: { name: 'RequirementFailed', context: requirePc },
      step: { pc: requirePc, path: 'steps[2]', label: 'withinBudget' },
      message: 'RequirementFailed at steps[2] (withinBudget)',
    });
  });

  test('explains account, fixed/row input, range, CPI limit, and post-condition failures accurately', () => {
    expect(explainRunError((1 << 16) | 6023, budgeted)).toMatchObject({
      account: { index: 1, name: 'source' },
      message: 'AccountConstraintFailed: account source does not satisfy its constraint',
    });
    expect(explainRunError((4 << 16) | 6023, budgeted)).toMatchObject({
      account: { index: 4, name: 'recipient', row: 2 },
      message: 'AccountConstraintFailed: account recipient in row 2 does not satisfy its constraint',
    });
    expect(explainRunError((1 << 16) | 6010, budgeted)).toMatchObject({
      input: 'budget',
      message: 'InvalidRunInputs: input budget could not be decoded',
    });
    expect(explainRunError(((0xffff << 16) | 6010) >>> 0, budgeted)?.message).toBe(
      'InvalidRunInputs: malformed group prefix, trailing input bytes, or input overflow',
    );
    expect(explainRunError((2 << 16) | 6010, budgeted)?.message).toBe(
      'InvalidRunInputs: unexpected trailing input bytes',
    );

    // Row input decode errors resolve both row input name and row index.
    const withRowInputs = compileTemplate(
      defineTemplate({
        inputs: { fee: { type: 'u64' } },
        accounts: {
          systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
          source: { signer: true, writable: true },
        },
        batch: {
          maxIterations: 4,
          row: { recipient: { writable: true } },
          rowInputs: { amount: { type: 'u64' }, memo: { type: 'u16' } },
        },
        steps: [
          step.forEach([
            step.require(expression.greaterThan(expression.rowInput('memo'), expression.u64(0))),
            systemTransfer({
              systemProgram: account.fixed('systemProgram'),
              from: account.fixed('source'),
              to: account.iteration('recipient'),
              lamports: expression.add(expression.rowInput('amount'), expression.input('fee')),
            }),
          ]),
        ],
      }),
    );
    // ctx=4 -> fixed=1, rowCount=2 -> offset 3 => row 1, rowInput index 1 ('memo')
    expect(explainRunError((4 << 16) | 6010, withRowInputs)).toMatchObject({
      input: 'memo',
      message: 'InvalidRunInputs: row input memo in row 1 could not be decoded',
    });

    // CpiAccountLimitExceeded context is account count, NEVER mapped through sourceMap!
    const cpiLimit = explainRunError((65 << 16) | 6024, budgeted);
    expect(cpiLimit?.step).toBeUndefined();
    expect(cpiLimit?.message).toBe('CpiAccountLimitExceeded: CPI attempted to pass 65 accounts (maximum is 64)');

    // Post-condition framing (0xFFFF) and per-index failures.
    expect(explainRunError(((0xffff << 16) | 6031) >>> 0, budgeted)?.message).toBe(
      'InvalidPostCondition: malformed post-condition trailer',
    );
    expect(explainRunError((2 << 16) | 6031, budgeted)?.message).toBe(
      'InvalidPostCondition: post-condition #2 is invalid',
    );
    expect(explainRunError((3 << 16) | 6032, budgeted)).toMatchObject({
      postCondition: 3,
      message: 'PostConditionFailed: post-condition #3 failed',
    });

    expect(explainRunError((4 << 16) | 6012, budgeted)?.message).toBe(
      'InvalidAccountRange: 4 runtime accounts or iterations were supplied',
    );
    expect(explainRunError(6115, budgeted)?.message).toBe('InvalidCpi (verifier context 0)');
    expect(explainRunError(1, budgeted)).toBeUndefined();
  });

  test('explains a count above its maximum by the repeat step', () => {
    const counted = compileTemplate(
      defineTemplate({
        inputs: { rounds: { type: 'u64' } },
        accounts: {},
        steps: [step.repeat(expression.input('rounds'), [step.require(expression.bool(true))], { max: 3, label: 'rounds' })],
      }),
    );
    const repeatPc = counted.sourceMap.find((entry) => entry.label === 'rounds')!.pc;
    expect(explainRunError((repeatPc << 16) | 6025, counted)?.message).toBe('LoopCountExceeded at steps[0] (rounds)');
  });

  test('falls back to the instruction index when a program counter has no source entry', () => {
    expect(explainRunError((200 << 16) | 6016, budgeted)?.message).toBe('ArithmeticOverflow at instruction 200');
  });
});

describe('codes from Kit', () => {
  test('decode as a bigint as they do as a number', () => {
    expect(decodeBallistaError((8n << 16n) | 6018n)).toEqual(decodeBallistaError((8 << 16) | 6018));
    expect(decodeBallistaError((8n << 16n) | 6018n)).toMatchObject({
      code: 530_306,
      name: 'RequirementFailed',
      context: 8,
    });
    expect(decodeBallistaError(0xffff_17d4n)).toMatchObject({ name: 'Truncated', context: 0xffff });
    expect(decodeBallistaError(1n)).toBeUndefined();
    expect(decodeBallistaError(-1n)).toBeUndefined();
    expect(decodeBallistaError(0x1_0000_1782n)).toBeUndefined();
  });

  test('explain as a bigint as they do as a number', () => {
    const requirePc = budgeted.sourceMap.findLast((entry) => entry.label === 'withinBudget')!.pc;
    expect(explainRunError((BigInt(requirePc) << 16n) | 6018n, budgeted)?.message).toBe(
      'RequirementFailed at steps[2] (withinBudget)',
    );
  });
});

describe('which program failed', () => {
  const JUPITER = 'JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4';
  const OTHER_DEPLOYMENT = 'BLSTAtest1111111111111111111111111111111111';
  const jupiterRefused = [
    `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
    `Program ${JUPITER} invoke [2]`,
    'Program log: Instruction: Route',
    'Program log: AnchorError occurred. Error Code: SlippageToleranceExceeded. Error Number: 6001. Error Message: Slippage tolerance exceeded.',
    `Program ${JUPITER} consumed 31337 of 180000 compute units`,
    `Program ${JUPITER} failed: custom program error: 0x1771`,
    `Program ${BALLISTA_PROGRAM_ADDRESS} consumed 52000 of 200000 compute units`,
    `Program ${BALLISTA_PROGRAM_ADDRESS} failed: custom program error: 0x1771`,
  ];
  const requirePc = budgeted.sourceMap.findLast((entry) => entry.label === 'withinBudget')!.pc;
  const ballistaCode = (requirePc << 16) | 6018;
  const ballistaRefused = [
    `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
    `Program 11111111111111111111111111111111 invoke [2]`,
    `Program 11111111111111111111111111111111 success`,
    `Program log: 0x${requirePc.toString(16)}, 0xd, 0xff, 0x9, 0xff`,
    `Program ${BALLISTA_PROGRAM_ADDRESS} consumed 4100 of 200000 compute units`,
    `Program ${BALLISTA_PROGRAM_ADDRESS} failed: custom program error: 0x${ballistaCode.toString(16)}`,
  ];

  test('is the first program to log a failure, with invoke height and ordinal', () => {
    expect(failedProgram(jupiterRefused)).toBe(JUPITER);
    expect(failedInvocation(jupiterRefused)).toEqual({ program: JUPITER, height: 2, invocation: 1 });
    expect(failedProgram(ballistaRefused)).toBe(BALLISTA_PROGRAM_ADDRESS);
    expect(failedInvocation(ballistaRefused)).toEqual({ program: BALLISTA_PROGRAM_ADDRESS, height: 1, invocation: 0 });
    expect(failedProgram([`Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`, 'Log truncated'])).toBeUndefined();
    expect(failedProgram([])).toBeUndefined();
    expect(failedProgram([`Program log: Program ${JUPITER} failed: custom program error: 0x1`])).toBeUndefined();
  });

  test("decodes a code as Ballista's only when Ballista failed", () => {
    expect(decodeBallistaError(6001)).toMatchObject({ name: 'InvalidTemplateAccount' });
    expect(decodeBallistaFailure(6001, jupiterRefused)).toBeUndefined();
    expect(decodeBallistaFailure(6001n, jupiterRefused)).toBeUndefined();
    expect(decodeBallistaFailure(ballistaCode, ballistaRefused)).toMatchObject({
      name: 'RequirementFailed',
      context: requirePc,
    });
    expect(decodeBallistaFailure(ballistaCode, [])).toBeUndefined();
  });

  test('takes another deployment of Ballista', () => {
    const logs = ballistaRefused.map((line) => line.replaceAll(BALLISTA_PROGRAM_ADDRESS, OTHER_DEPLOYMENT));
    expect(decodeBallistaFailure(ballistaCode, logs)).toBeUndefined();
    expect(decodeBallistaFailure(ballistaCode, logs, OTHER_DEPLOYMENT)).toMatchObject({ name: 'RequirementFailed' });
  });

  test('F9: does not explain a failure inside a nested run by a step of the outer template', () => {
    const failed = `failed: custom program error: 0x${ballistaCode.toString(16)}`;
    const nestedRefused = [
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [2]`,
      `Program log: 0x${requirePc.toString(16)}, 0xd, 0xff, 0x9, 0xff`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} consumed 900 of 190000 compute units`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} ${failed}`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} consumed 4100 of 200000 compute units`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} ${failed}`,
    ];
    // The `require` that failed is the inner template's (height 2); default expectedHeight is 1,
    // so `explainRunError` refuses to map it onto the outer template's sourceMap!
    const outerExplanation = explainRunError(ballistaCode, budgeted, { logs: nestedRefused });
    expect(outerExplanation?.step).toBeUndefined();
    expect(outerExplanation?.message).toContain('nested Ballista invocation at height 2');

    // When inspecting the inner template explicitly with `expectedHeight: 2`, it resolves cleanly.
    const innerExplanation = explainRunError(ballistaCode, budgeted, { logs: nestedRefused, expectedHeight: 2 });
    expect(innerExplanation?.step).toMatchObject({ path: 'steps[2]', label: 'withinBudget' });
  });

  test('explains a run error only when Ballista failed, given the logs', () => {
    expect(explainRunError(6001, budgeted)?.message).toMatch(/^InvalidTemplateAccount/);
    expect(explainRunError(6001, budgeted, { logs: jupiterRefused })).toBeUndefined();
    expect(explainRunError(BigInt(ballistaCode), budgeted, { logs: ballistaRefused })?.message).toBe(
      'RequirementFailed at steps[2] (withinBudget)',
    );
  });
});
