import { describe, expect, test } from 'vitest';

import { compiledEnsureUsdcAta } from '../examples/ensure-usdc-ata.js';
import { buildTransferRun, describeFailure } from '../examples/run-transfer.js';
import { compiledTransfer, uploadPlan } from '../examples/transfer.js';

describe('shipped examples', () => {
  test('the transfer example compiles cleanly and uploads in one shot', () => {
    expect(compiledTransfer.stats.cpis).toBe(1);
    expect(compiledTransfer.stats.instructions).toBeGreaterThan(0);
    expect(uploadPlan.mode).toBe('oneShot');
  });

  test('the run example binds accounts and explains failures', async () => {
    const instruction = await buildTransferRun(55_000n);
    expect(instruction.accounts).toHaveLength(4);
    expect(Array.from(instruction.data ?? [])).toEqual([6, 0, 0xd8, 0xd6, 0, 0, 0, 0, 0, 0]);
    const payPc = compiledTransfer.sourceMap.find((entry) => entry.label === 'paySender')!.pc;
    expect(describeFailure((payPc << 16) | 6018)).toBe('RequirementFailed at steps[0] (paySender)');
    expect(describeFailure(1)).toBe('code 1 came from an invoked program');
  });

  test('the devnet ATA example compiles under the pin lints', () => {
    expect(compiledEnsureUsdcAta.stats).toMatchObject({ cpis: 1, maxExpandedCpis: 1 });
    expect(compiledEnsureUsdcAta.stats.instructions).toBeGreaterThan(0);
  });
});
