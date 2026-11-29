import { describe, expect, test } from 'vitest';

import {
  compiledAiAgentPaymentVault,
  uploadPlan as aiAgentUploadPlan,
} from '../examples/ai-agent-payment-vault.js';
import {
  compiledDeferredSquadsSwap,
  uploadPlan as squadsSwapUploadPlan,
} from '../examples/deferred-squads-swap.js';
import { compiledEnsureUsdcAta } from '../examples/ensure-usdc-ata.js';
import {
  compiledPythStopLossIntent,
  uploadPlan as stopLossUploadPlan,
} from '../examples/pyth-stop-loss-intent.js';
import { buildTransferRun, describeFailure } from '../examples/run-transfer.js';
import { compiledTransfer, uploadPlan } from '../examples/transfer.js';
import { capabilityFlag, isVaultEligible } from './index.js';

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

  test('all three Phase 2 PolicyVault flagship examples are CAP_VAULT_ELIGIBLE and fit < 958 B 1-tx upload', () => {
    for (const [name, compiled, plan] of [
      ['ai-agent-payment-vault', compiledAiAgentPaymentVault, aiAgentUploadPlan],
      ['deferred-squads-swap', compiledDeferredSquadsSwap, squadsSwapUploadPlan],
      ['pyth-stop-loss-intent', compiledPythStopLossIntent, stopLossUploadPlan],
    ] as const) {
      expect(compiled.bytes.length, `${name} byte size`).toBeLessThan(958);
      expect(isVaultEligible(compiled.manifest.capFlags), `${name} vault eligible`).toBe(true);
      expect(compiled.manifest.capFlags & capabilityFlag.usesVaultSigning, `${name} usesVaultSigning`).not.toBe(0);
      expect(compiled.manifest.capFlags & capabilityFlag.usesGrantState, `${name} usesGrantState`).not.toBe(0);
      expect(plan.mode).toBe('oneShot');
      expect(plan.immutable).toBe(true);
    }
    expect(compiledPythStopLossIntent.manifest.capFlags & capabilityFlag.usesDutchBounty).not.toBe(0);
  });
});
