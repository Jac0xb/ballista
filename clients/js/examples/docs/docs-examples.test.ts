/**
 * The guide and example pages include their TypeScript from this directory. This test holds each
 * file to what the pages promise:
 *
 * - every template compiles to the bytes `fixtures/benchmarks.json` records for the example of the
 *   same name, which is the template the benchmarks measure;
 * - every run builds the run data and account privileges that fixture records.
 *
 * The few examples the benchmarks do not measure are recorded in
 * `clients/rust/tests/fixtures/docs-examples.json` in the same shape, which the Rust test
 * `clients/rust/tests/docs_examples.rs` reads to hold the Rust versions of every example to the
 * same bytes.
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import {
  AccountRole,
  generateKeyPairSigner,
  getAddressDecoder,
  type Address,
  type Instruction,
} from '@solana/kit';
import { describe, expect, test } from 'vitest';

import {
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  INSTRUCTION_CREATE_GRANT,
  INSTRUCTION_CREATE_TEMPLATE,
  INSTRUCTION_INIT_FEE_CONFIG,
  INSTRUCTION_RUN,
  INSTRUCTION_RUN_CHECKED,
  INSTRUCTION_RUN_INLINE,
  INSTRUCTION_UPDATE_FEE_CONFIG,
  RUN_FLAG_HAS_TRAILER,
  TEMPLATE_FLAG_IMMUTABLE,
  capabilityFlag,
  compileTemplate,
  decodePostConditionTrailer,
  defineTemplate,
  expression,
  isVaultEligible,
  step,
  type Template,
} from '@jac0xb/ballista';
import {
  BALLISTA_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  findFeeConfigAddress,
  findProgramDataAddress,
  getTemplateAddress,
} from '@jac0xb/ballista/kit';
import {
  assertPdaBumpTemplate,
  buildMerkleTreeExample,
  deferredSquadsSwapKeySteps,
  expressionsIfElseTemplate,
  expressionsMathTemplate,
  feeConfigExample,
  guardSignerGroupTemplate,
  inlineModuleExample,
  loopBreakIfTemplate,
  mentalModelTemplate,
  merkleLeafPartsTemplate,
  namedInputTypesTemplate,
  policyVaultDailyLimit,
  postConditionTrailerExample,
  pythStopLossKeySteps,
  runCheckedExample,
  signedDeltaTemplate,
  swapPostConditionsExample,
} from './guides.js';
import { assertCreateThenTransfer, runAssertCreateThenTransfer } from './assert-create-then-transfer.js';
import { assertRecipientAta, runAssertRecipientAta } from './assert-recipient-ata.js';
import { basisPointRevenueSplit, runBasisPointRevenueSplit } from './basis-point-revenue-split.js';
import { boundedKeeperCrank, runBoundedKeeperCrank } from './bounded-keeper-crank.js';
import { boundedSolPayroll, runBoundedSolPayroll } from './bounded-sol-payroll.js';
import { budgetedPayroll, explainBudgetFailure, runBudgetedPayroll } from './budgeted-payroll.js';
import { canonicalPositionAccount, runCanonicalPositionAccount } from './canonical-position-account.js';
import { claimOnlyWhenThereIsSomething, runClaimOnlyWhenThereIsSomething } from './claim-only-when-there-is-something.js';
import { claimThenDistribute, runClaimThenDistribute } from './claim-then-distribute.js';
import { closeEmptyTokenAccounts, runCloseEmptyTokenAccounts } from './close-empty-token-accounts.js';
import { conditionalAtaSetup, runConditionalAtaSetup } from './conditional-ata-setup.js';
import {
  consolidateOnlyTheFundedAccounts,
  runConsolidateOnlyTheFundedAccounts,
} from './consolidate-only-the-funded-accounts.js';
import { crankOncePerWaitingEntry, runCrankOncePerWaitingEntry } from './crank-once-per-waiting-entry.js';
import { crankOnlyTheRipeEntries, runCrankOnlyTheRipeEntries } from './crank-only-the-ripe-entries.js';
import { deadlineAndMinimumOutput, runDeadlineAndMinimumOutput } from './deadline-and-minimum-output.js';
import { deadlineRefund, runDeadlineRefund } from './deadline-refund.js';
import { distributeARuntimePotProRata, runDistributeARuntimePotProRata } from './distribute-a-runtime-pot-pro-rata.js';
import { exactLamportDelta, runExactLamportDelta } from './exact-lamport-delta.js';
import { exactTokenDebit, runExactTokenDebit } from './exact-token-debit.js';
import { existingAccountTokenPayroll, runExistingAccountTokenPayroll } from './existing-account-token-payroll.js';
import { forwardTheWholeTokenBalance, runForwardTheWholeTokenBalance } from './forward-the-whole-token-balance.js';
import { genericCpi, runGenericCpi } from './generic-cpi.js';
import { indexWeightedRewards, runIndexWeightedRewards } from './index-weighted-rewards.js';
import { initializeOnlyIfMissing, runInitializeOnlyIfMissing } from './initialize-only-if-missing.js';
import { liquidateOnlyWhenUnhealthy, runLiquidateOnlyWhenUnhealthy } from './liquidate-only-when-unhealthy.js';
import { listedCallersOnly, runListedCallersOnly } from './listed-callers-only.js';
import { maximumLamportSpend, runMaximumLamportSpend } from './maximum-lamport-spend.js';
import { encodeNamedInputs, namedInputs } from './named-inputs.js';
import { nestedSwapThenDeposit, runNestedSwapThenDeposit } from './nested-swap-then-deposit.js';
import { oraclePriceBand, runOraclePriceBand } from './oracle-price-band.js';
import { pinnedProgramAndOwner, runPinnedProgramAndOwner } from './pinned-program-and-owner.js';
import { primaryOrFallbackRoute, runPrimaryOrFallbackRoute } from './primary-or-fallback-route.js';
import { rebalanceThreeSwaps, runRebalanceThreeSwaps } from './rebalance-three-swaps.js';
import { reservePreservingSweep, runReservePreservingSweep } from './reserve-preserving-sweep.js';
import { rowAmounts, runRowAmounts } from './row-amounts.js';
import { runSplitWhatArrived, splitWhatArrived } from './split-what-arrived.js';
import { runSwapAndReturnWhatArrived, swapAndReturnWhatArrived } from './swap-and-return-what-arrived.js';
import { runSweepAboveAReserve, sweepAboveAReserve } from './sweep-above-a-reserve.js';
import { runSwapThroughACheckedRoute, swapThroughACheckedRoute } from './swap-through-a-checked-route.js';
import { runSwapThenDeposit, swapThenDeposit } from './swap-then-deposit.js';
import { runTimeGatedGovernanceExecution, timeGatedGovernanceExecution } from './time-gated-governance-execution.js';
import { runTokenTransfer, tokenTransferTemplate } from './token-transfer.js';
import { runTopUpToATarget, topUpToATarget } from './top-up-to-a-target.js';
import { runWaterfallUntilTheMoneyRunsOut, waterfallUntilTheMoneyRunsOut } from './waterfall-until-the-money-runs-out.js';

const BENCHMARKS_PATH = fileURLToPath(new URL('../../../../fixtures/benchmarks.json', import.meta.url));
const DOCS_ONLY_PATH = fileURLToPath(
  new URL('../../../rust/tests/fixtures/docs-examples.json', import.meta.url),
);

interface Recorded {
  templateHex: string;
  runData: string;
  runtimeAccountFlags: { signer: boolean; writable: boolean }[];
  rowCount: number;
}

const benchmarks = JSON.parse(readFileSync(BENCHMARKS_PATH, 'utf8')) as Record<string, Recorded>;

const hex = (bytes: Uint8Array) => Buffer.from(bytes).toString('hex');
/** A distinct placeholder address per index, the same bytes the Rust runs use. */
const key = (index: number): Address => getAddressDecoder().decode(new Uint8Array(32).fill(index + 1));
const keys = (start: number, count: number) => Array.from({ length: count }, (_, index) => key(start + index));
const TEMPLATE = key(200);

/** A System transfer's data padded to 32 bytes: the protocol-call stand-in the benchmarks use. */
const standInData = (() => {
  const bytes = new Uint8Array(32);
  bytes.set([2, 0, 0, 0]);
  new DataView(bytes.buffer).setBigUint64(4, 10_000n, true);
  return bytes;
})();

interface Case {
  name: string;
  template: Template;
  /** Builds the example's run with the inputs the fixture records, for `rows` batch rows. */
  run: (rows: number) => Instruction | Promise<Instruction>;
  /** Rows to record for an example the benchmarks do not measure. */
  docsOnlyRows?: number;
}

const cases: Case[] = [
  {
    name: 'sweep-above-a-reserve',
    template: sweepAboveAReserve,
    run: () => runSweepAboveAReserve({ templateAddress: TEMPLATE, vault: key(1), destination: key(2), reserve: 2_000_000n }),
  },
  {
    name: 'forward-the-whole-token-balance',
    template: forwardTheWholeTokenBalance,
    run: () =>
      runForwardTheWholeTokenBalance({ templateAddress: TEMPLATE, source: key(1), destination: key(2), authority: key(3) }),
  },
  {
    name: 'split-what-arrived',
    template: splitWhatArrived,
    run: () =>
      runSplitWhatArrived({
        templateAddress: TEMPLATE,
        vault: key(1),
        partner: key(2),
        treasury: key(3),
        reserve: 2_000_000n,
        shareBps: 3_000n,
      }),
  },
  {
    name: 'claim-only-when-there-is-something',
    template: claimOnlyWhenThereIsSomething,
    run: () =>
      runClaimOnlyWhenThereIsSomething({ templateAddress: TEMPLATE, rewards: key(1), claimant: key(2), destination: key(3) }),
  },
  {
    name: 'liquidate-only-when-unhealthy',
    template: liquidateOnlyWhenUnhealthy,
    run: () =>
      runLiquidateOnlyWhenUnhealthy({
        templateAddress: TEMPLATE,
        position: key(1),
        liquidator: key(2),
        vault: key(3),
        threshold: 2n,
      }),
  },
  {
    name: 'top-up-to-a-target',
    template: topUpToATarget,
    run: () => runTopUpToATarget({ templateAddress: TEMPLATE, funder: key(1), bot: key(2), target: 2_000_000_000n }),
  },
  {
    name: 'initialize-only-if-missing',
    template: initializeOnlyIfMissing,
    run: () => runInitializeOnlyIfMissing({ templateAddress: TEMPLATE, payer: key(1), position: key(2) }),
  },
  {
    name: 'waterfall-until-the-money-runs-out',
    template: waterfallUntilTheMoneyRunsOut,
    run: (rows) =>
      runWaterfallUntilTheMoneyRunsOut({
        templateAddress: TEMPLATE,
        treasury: key(1),
        reserve: 2_000_000n,
        creditors: keys(10, rows).map((address) => ({ address, owed: 1_000n })),
      }),
  },
  {
    name: 'consolidate-only-the-funded-accounts',
    template: consolidateOnlyTheFundedAccounts,
    run: (rows) =>
      runConsolidateOnlyTheFundedAccounts({
        templateAddress: TEMPLATE,
        vault: key(1),
        authority: key(2),
        sources: keys(10, rows),
      }),
  },
  {
    name: 'crank-only-the-ripe-entries',
    template: crankOnlyTheRipeEntries,
    run: (rows) => runCrankOnlyTheRipeEntries({ templateAddress: TEMPLATE, keeper: key(1), entries: keys(10, rows) }),
  },
  {
    name: 'distribute-a-runtime-pot-pro-rata',
    template: distributeARuntimePotProRata,
    run: (rows) =>
      runDistributeARuntimePotProRata({
        templateAddress: TEMPLATE,
        vault: key(1),
        reserve: 2_000_000n,
        holders: keys(10, rows).map((address) => ({ address, weightBps: 100n })),
      }),
  },
  {
    name: 'bounded-sol-payroll',
    template: boundedSolPayroll,
    run: (rows) =>
      runBoundedSolPayroll({ templateAddress: TEMPLATE, treasury: key(1), recipients: keys(10, rows), amount: 10_000n }),
  },
  {
    name: 'basis-point-revenue-split',
    template: basisPointRevenueSplit,
    run: () =>
      runBasisPointRevenueSplit({
        templateAddress: TEMPLATE,
        source: key(1),
        partner: key(2),
        treasury: key(3),
        total: 1_000_000n,
        partnerBps: 250n,
      }),
  },
  {
    name: 'index-weighted-rewards',
    template: indexWeightedRewards,
    run: (rows) =>
      runIndexWeightedRewards({ templateAddress: TEMPLATE, treasury: key(1), recipients: keys(10, rows), base: 1_000n }),
  },
  {
    name: 'deadline-refund',
    template: deadlineRefund,
    run: () =>
      runDeadlineRefund({
        templateAddress: TEMPLATE,
        escrowAuthority: key(1),
        customer: key(2),
        refundAmount: 10_000n,
        deadline: 9_000_000_000n,
      }),
  },
  {
    name: 'reserve-preserving-sweep',
    template: reservePreservingSweep,
    run: () =>
      runReservePreservingSweep({
        templateAddress: TEMPLATE,
        payer: key(1),
        vault: key(2),
        reserve: 1_000_000_000n,
        cap: 50_000n,
      }),
  },
  {
    name: 'assert-create-then-transfer',
    template: assertCreateThenTransfer,
    run: (rows) =>
      runAssertCreateThenTransfer({
        templateAddress: TEMPLATE,
        mint: key(1),
        payer: key(2),
        authority: key(3),
        source: key(4),
        recipients: keys(10, rows).map((wallet, index) => ({ wallet, ata: key(100 + index) })),
        amount: 1_000n,
      }),
  },
  {
    name: 'existing-account-token-payroll',
    template: existingAccountTokenPayroll,
    run: (rows) =>
      runExistingAccountTokenPayroll({
        templateAddress: TEMPLATE,
        source: key(1),
        authority: key(2),
        destinations: keys(10, rows),
        amount: 1_000n,
      }),
  },
  {
    name: 'conditional-ata-setup',
    template: conditionalAtaSetup,
    run: () =>
      runConditionalAtaSetup({ templateAddress: TEMPLATE, mint: key(1), payer: key(2), wallet: key(3), ata: key(4) }),
  },
  {
    name: 'close-empty-token-accounts',
    template: closeEmptyTokenAccounts,
    run: (rows) =>
      runCloseEmptyTokenAccounts({
        templateAddress: TEMPLATE,
        rentDestination: key(1),
        authority: key(2),
        tokenAccounts: keys(10, rows),
      }),
  },
  {
    name: 'exact-token-debit',
    template: exactTokenDebit,
    run: () =>
      runExactTokenDebit({
        templateAddress: TEMPLATE,
        source: key(1),
        destination: key(2),
        authority: key(3),
        amount: 1_000n,
      }),
  },
  {
    name: 'deadline-and-minimum-output',
    template: deadlineAndMinimumOutput,
    run: () =>
      runDeadlineAndMinimumOutput({
        templateAddress: TEMPLATE,
        payer: key(1),
        pool: key(2),
        deadline: 9_000_000_000n,
        quotedOut: 1_000n,
        minimumOut: 900n,
        routeData: standInData,
      }),
  },
  {
    name: 'pinned-program-and-owner',
    template: pinnedProgramAndOwner,
    run: () => runPinnedProgramAndOwner({ templateAddress: TEMPLATE, payer: key(1), position: key(2), amount: 10_000n }),
  },
  {
    name: 'oracle-price-band',
    template: oraclePriceBand,
    run: () =>
      runOraclePriceBand({
        templateAddress: TEMPLATE,
        oracle: key(1),
        payer: key(2),
        pool: key(3),
        minimumPrice: 1n,
        maximumPrice: 1_000_000n,
      }),
  },
  {
    name: 'maximum-lamport-spend',
    template: maximumLamportSpend,
    run: () => runMaximumLamportSpend({ templateAddress: TEMPLATE, payer: key(1), pool: key(2), maximumSpend: 1_000_000n }),
  },
  {
    name: 'canonical-position-account',
    template: canonicalPositionAccount,
    run: () => runCanonicalPositionAccount({ templateAddress: TEMPLATE, owner: key(1), positionId: 7n }),
  },
  {
    name: 'swap-then-deposit',
    template: swapThenDeposit,
    run: () =>
      runSwapThenDeposit({
        templateAddress: TEMPLATE,
        payer: key(1),
        pool: key(2),
        receivedTokens: key(3),
        minimumOut: 0n,
        swapData: standInData,
        depositData: standInData,
      }),
  },
  {
    name: 'claim-then-distribute',
    template: claimThenDistribute,
    run: (rows) =>
      runClaimThenDistribute({
        templateAddress: TEMPLATE,
        claimer: key(1),
        pool: key(2),
        treasuryTokens: key(3),
        authority: key(4),
        recipientTokens: keys(10, rows),
        amountPerRecipient: 1_000n,
      }),
  },
  {
    name: 'primary-or-fallback-route',
    template: primaryOrFallbackRoute,
    run: () =>
      runPrimaryOrFallbackRoute({
        templateAddress: TEMPLATE,
        payer: key(1),
        pool: key(2),
        usePrimary: true,
        primaryData: standInData,
        fallbackData: standInData,
      }),
  },
  {
    name: 'time-gated-governance-execution',
    template: timeGatedGovernanceExecution,
    run: () =>
      runTimeGatedGovernanceExecution({
        templateAddress: TEMPLATE,
        proposal: key(1),
        payer: key(2),
        target: key(3),
        executeData: standInData,
      }),
  },
  {
    name: 'bounded-keeper-crank',
    template: boundedKeeperCrank,
    run: (rows) =>
      runBoundedKeeperCrank({
        templateAddress: TEMPLATE,
        keeper: key(1),
        rows: keys(10, rows).map((market, index) => ({ market, queue: key(100 + index) })),
      }),
  },
  // Examples only the guide pages use.
  {
    name: 'row-amounts',
    template: rowAmounts,
    docsOnlyRows: 3,
    run: (rows) =>
      runRowAmounts({
        templateAddress: TEMPLATE,
        treasury: key(1),
        payees: keys(10, rows).map((address, index) => ({ address, lamports: 10_000n * BigInt(index + 1) })),
      }),
  },
  {
    name: 'budgeted-payroll',
    template: budgetedPayroll,
    docsOnlyRows: 3,
    run: (rows) =>
      runBudgetedPayroll({
        templateAddress: TEMPLATE,
        treasury: key(1),
        recipients: keys(10, rows),
        amount: 10_000n,
        budget: 250_000n,
      }),
  },
  {
    name: 'exact-lamport-delta',
    template: exactLamportDelta,
    docsOnlyRows: 0,
    run: () => runExactLamportDelta({ templateAddress: TEMPLATE, sender: key(1), recipient: key(2), amount: 50_000_000n }),
  },
  {
    name: 'token-transfer',
    template: tokenTransferTemplate,
    docsOnlyRows: 0,
    run: () =>
      runTokenTransfer({
        templateAddress: TEMPLATE,
        authority: key(1),
        source: key(2),
        destination: key(3),
        amount: 25_000n,
      }),
  },
  {
    name: 'generic-cpi',
    template: genericCpi,
    docsOnlyRows: 0,
    run: () =>
      runGenericCpi({
        templateAddress: TEMPLATE,
        vault: key(1),
        authority: key(2),
        amount: 25_000n,
        clientPayload: Uint8Array.of(9, 9, 9),
        enabled: true,
      }),
  },
  {
    name: 'rebalance-three-swaps',
    template: rebalanceThreeSwaps,
    docsOnlyRows: 0,
    run: () =>
      runRebalanceThreeSwaps({
        templateAddress: TEMPLATE,
        user: key(10),
        legs: [
          {
            source: key(1),
            destination: key(2),
            route: new Uint8Array(40).fill(1),
            pools: keys(20, 3).map((address) => ({ address, writable: true })),
            target: 5_000n,
            minOut: 4_900n,
          },
          { source: key(3), destination: key(4), route: new Uint8Array(), pools: [], target: 0n, minOut: 0n },
          {
            source: key(5),
            destination: key(6),
            route: new Uint8Array(24).fill(3),
            pools: keys(30, 2).map((address) => ({ address, writable: true })),
            target: 7_000n,
            minOut: 6_800n,
          },
        ],
      }),
  },
  {
    name: 'swap-through-a-checked-route',
    template: swapThroughACheckedRoute,
    docsOnlyRows: 0,
    run: () =>
      runSwapThroughACheckedRoute({
        templateAddress: TEMPLATE,
        user: key(10),
        source: key(1),
        destination: key(2),
        route: new Uint8Array(40).fill(1),
        pools: keys(20, 3).map((address) => ({ address, writable: true })),
      }),
  },
  {
    name: 'crank-once-per-waiting-entry',
    template: crankOncePerWaitingEntry,
    docsOnlyRows: 0,
    run: () => runCrankOncePerWaitingEntry({ templateAddress: TEMPLATE, keeper: key(1), queue: key(2) }),
  },
  {
    name: 'swap-and-return-what-arrived',
    template: swapAndReturnWhatArrived,
    docsOnlyRows: 0,
    run: () =>
      runSwapAndReturnWhatArrived({
        templateAddress: TEMPLATE,
        payer: key(1),
        pool: key(2),
        receivedTokens: key(3),
        minimumOut: 900n,
        swapData: standInData,
      }),
  },
  {
    name: 'nested-swap-then-deposit',
    template: nestedSwapThenDeposit,
    docsOnlyRows: 0,
    run: () =>
      runNestedSwapThenDeposit({
        templateAddress: TEMPLATE,
        payer: key(1),
        pool: key(2),
        receivedTokens: key(3),
        minimumOut: 900n,
        swapData: standInData,
      }),
  },
  // Examples whose Rust sits with the rest of their page's Rust.
  {
    name: 'listed-callers-only',
    template: listedCallersOnly,
    docsOnlyRows: 0,
    run: () =>
      runListedCallersOnly({
        templateAddress: TEMPLATE,
        caller: key(6),
        pool: key(2),
        proof: new Uint8Array(64).fill(9),
      }),
  },
  {
    name: 'assert-recipient-ata',
    template: assertRecipientAta,
    docsOnlyRows: 0,
    run: () =>
      runAssertRecipientAta({ templateAddress: TEMPLATE, recipient: key(1), mint: key(2), tokenProgram: key(3) }),
  },
  {
    name: 'named-inputs',
    template: namedInputs,
    docsOnlyRows: 0,
    // The page shows only the encoding. A BVM2 Run's data is [INSTRUCTION_RUN, run_flags=0, ...inputs].
    run: () => ({
      programAddress: BALLISTA_ADDRESS,
      data: Uint8Array.of(INSTRUCTION_RUN, 0, ...encodeNamedInputs(new Uint8Array(40).fill(1))),
    }),
  },
];

async function record(item: Case, rows: number): Promise<Recorded> {
  const compiled = compileTemplate(item.template);
  const instruction = await item.run(rows);
  const data = instruction.data ?? new Uint8Array();
  expect(data[0], `${item.name}: Run discriminator`).toBe(INSTRUCTION_RUN);
  expect(data[1], `${item.name}: Run flags`).toBe(0);
  return {
    templateHex: hex(compiled.bytes),
    runData: hex(data.slice(2)),
    // The template account is first; the rest follow the template's declared order.
    runtimeAccountFlags: (instruction.accounts ?? []).slice(1).map((entry) => ({
      signer: (Number(entry.role) & 2) !== 0,
      writable: (Number(entry.role) & 1) !== 0,
    })),
    rowCount: rows,
  };
}

describe('docs examples', () => {
  test('every benchmarked example compiles and runs exactly as the benchmark fixture records', async () => {
    for (const item of cases.filter((entry) => entry.docsOnlyRows === undefined)) {
      const expected = benchmarks[item.name];
      expect(expected, `${item.name} is in fixtures/benchmarks.json`).toBeDefined();
      const actual = await record(item, expected!.rowCount);
      expect(actual.templateHex, `${item.name}: template bytes`).toBe(expected!.templateHex);
      expect(actual.runData, `${item.name}: run data`).toBe(expected!.runData);
      expect(actual.runtimeAccountFlags, `${item.name}: account privileges`).toEqual(expected!.runtimeAccountFlags);
    }
  });

  test('records the guide-only examples for the Rust test', async () => {
    const output: Record<string, Recorded> = {};
    for (const item of cases.filter((entry) => entry.docsOnlyRows !== undefined)) {
      expect(benchmarks[item.name], `${item.name} is not a benchmark`).toBeUndefined();
      output[item.name] = await record(item, item.docsOnlyRows!);
    }
    if (process.env.UPDATE_RUST_FIXTURES === '1') {
      writeFileSync(DOCS_ONLY_PATH, `${JSON.stringify(output, null, 2)}\n`);
    }
    expect(Object.keys(output)).toHaveLength(13);
  });

  test('the budget example explains its labelled failure', () => {
    // RequirementFailed (6018) at word pc 8, the budget check after the loop.
    expect(explainBudgetFailure((8 << 16) | 6018)).toBe('RequirementFailed at steps[2] (withinBudget)');
  });
});

describe('guide snippets (guides.ts)', () => {
  test('policy-vault-daily-limit matches fixtures/ai-agent-payment-vault.hex byte-for-byte', () => {
    const compiled = policyVaultDailyLimit();
    const expectedHex = readFileSync(
      fileURLToPath(new URL('../../../../fixtures/ai-agent-payment-vault.hex', import.meta.url)),
      'utf8',
    ).trim();
    expect(hex(compiled.bytes)).toBe(expectedHex);
    expect(isVaultEligible(compiled.manifest.capFlags)).toBe(true);
  });

  test('deferred-squads-swap-steps and pyth-stop-loss-steps compile as vault-eligible templates', () => {
    const deferred = deferredSquadsSwapKeySteps();
    expect(isVaultEligible(deferred.manifest.capFlags)).toBe(true);
    expect(deferred.manifest.maxExpandedCpis).toBe(1);

    const stopLoss = pythStopLossKeySteps();
    expect(isVaultEligible(stopLoss.manifest.capFlags)).toBe(true);
    expect(stopLoss.manifest.maxExpandedCpis).toBe(3);
  });

  test('fee-config builds exact InitFeeConfig, UpdateFeeConfig, CreateTemplate, and CreateGrant instructions', async () => {
    const upgradeAuthority = key(30);
    const feeAuthority = key(31);
    const treasury = key(32);
    const creator = key(33);
    const owner = key(34);
    const delegate = key(35);
    const compiled = compileTemplate(sweepAboveAReserve, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    const [[feeConfigAddress], [programDataAddress], [templateAddress]] = await Promise.all([
      findFeeConfigAddress(),
      findProgramDataAddress(),
      getTemplateAddress(creator, 7),
    ]);

    const { initIx, updateIx, createTplIx, createGrantIx } = await feeConfigExample({
      upgradeAuthority,
      feeAuthority,
      treasury,
      creator,
      compiled,
      owner,
      templateAddress,
      delegate,
    });

    expect(initIx.data?.[0]).toBe(INSTRUCTION_INIT_FEE_CONFIG);
    expect(initIx.accounts).toEqual([
      { address: upgradeAuthority, role: AccountRole.WRITABLE_SIGNER },
      { address: upgradeAuthority, role: AccountRole.WRITABLE_SIGNER },
      { address: programDataAddress, role: AccountRole.READONLY },
      { address: feeConfigAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ]);
    const initView = new DataView(initIx.data!.buffer, initIx.data!.byteOffset, initIx.data!.byteLength);
    expect(initView.getBigUint64(66, true)).toBe(DEFAULT_TEMPLATE_FEE_LAMPORTS);
    expect(initView.getBigUint64(74, true)).toBe(DEFAULT_GRANT_FEE_LAMPORTS);

    expect(updateIx.data?.[0]).toBe(INSTRUCTION_UPDATE_FEE_CONFIG);
    expect(updateIx.accounts).toEqual([
      { address: feeAuthority, role: AccountRole.READONLY_SIGNER },
      { address: feeConfigAddress, role: AccountRole.WRITABLE },
    ]);

    expect(createTplIx.data?.[0]).toBe(INSTRUCTION_CREATE_TEMPLATE);
    expect(createTplIx.accounts).toEqual([
      { address: creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddress, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: feeConfigAddress, role: AccountRole.READONLY },
      { address: treasury, role: AccountRole.WRITABLE },
    ]);

    expect(createGrantIx.data?.[0]).toBe(INSTRUCTION_CREATE_GRANT);
    expect(createGrantIx.accounts).toHaveLength(7);
    expect(createGrantIx.accounts?.[5]).toEqual({ address: feeConfigAddress, role: AccountRole.READONLY });
    expect(createGrantIx.accounts?.[6]).toEqual({ address: treasury, role: AccountRole.WRITABLE });
  });

  test('run-checked and post-condition-trailer build exact wire instructions', async () => {
    const compiled = compileTemplate(sweepAboveAReserve, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    const vault = await generateKeyPairSigner();
    const destination = key(40);

    const checkedIx = runCheckedExample({
      compiled,
      templateAddress: TEMPLATE,
      vault,
      destination,
    });
    const checkedData = checkedIx.data!;
    expect(checkedData[0]).toBe(INSTRUCTION_RUN_CHECKED);
    expect(checkedData[1]).toBe(0);
    expect(hex(checkedData.subarray(2, 34))).toBe(hex(compiled.hash));
    const expectedPolicy =
      capabilityFlag.allProgramsPinned |
      capabilityFlag.noSelfReentry |
      capabilityFlag.noClockBranch |
      capabilityFlag.noUnscannedGroups |
      capabilityFlag.immutable;
    const checkedView = new DataView(checkedData.buffer, checkedData.byteOffset, checkedData.byteLength);
    expect(checkedView.getUint32(34, true)).toBe(expectedPolicy);
    expect(checkedView.getBigUint64(38, true)).toBe(2_000_000n);
    expect(checkedIx.accounts).toHaveLength(4);

    const inlineIx = postConditionTrailerExample({
      compiled,
      vault,
      destination,
    });
    const inlineData = inlineIx.data!;
    expect(inlineIx.accounts).toHaveLength(3);
    expect(inlineData[0]).toBe(INSTRUCTION_RUN_INLINE);
    expect(inlineData[1]).toBe(RUN_FLAG_HAS_TRAILER);
    const inlineView = new DataView(inlineData.buffer, inlineData.byteOffset, inlineData.byteLength);
    const programLen = inlineView.getUint16(2, true);
    expect(programLen).toBe(compiled.bytes.length);
    const inputsOffset = 4 + programLen;
    expect(inlineView.getBigUint64(inputsOffset, true)).toBe(2_000_000n);
    const trailer = decodePostConditionTrailer(inlineData.subarray(inputsOffset + 8));
    expect(trailer).toEqual([{ kind: 'solMaxDebit', account: 1, maxDebit: 500_000_000n }]);
  });

  test('swap-post-conditions encodes the exact 23-byte 3-rule Lighthouse trailer', () => {
    const swapStub = compileTemplate(
      defineTemplate({
        accounts: {
          sourceAta: { writable: true },
          destinationAta: { writable: true },
        },
        steps: [step.require(expression.bool(true))],
      }),
    );
    const ix = swapPostConditionsExample({
      compiled: swapStub,
      templateAddress: TEMPLATE,
      accounts: {
        sourceAta: { address: key(50) },
        destinationAta: { address: key(51) },
      },
      inputs: {},
    });
    const data = ix.data!;
    expect(data[0]).toBe(INSTRUCTION_RUN_CHECKED);
    expect(data[1]).toBe(RUN_FLAG_HAS_TRAILER);
    // RunChecked header = 1 (disc) + 1 (flags) + 32 (hash) + 4 (cap_flags) = 38 bytes; no inputs.
    const trailerBytes = data.subarray(38);
    expect(trailerBytes.length).toBe(23);
    expect(decodePostConditionTrailer(trailerBytes)).toEqual([
      { kind: 'tokenMaxDebit', account: 0, maxDebit: 1_000_000_000n },
      { kind: 'tokenMinDelta', account: 1, minDelta: 150_000_000n },
      { kind: 'tokenAuthorityUnchanged', account: 0 },
    ]);
  });

  test('inline-module compiles with both Pyth and Jupiter pinned callees', () => {
    const compiled = inlineModuleExample();
    expect(compiled.manifest.maxExpandedCpis).toBe(1);
    expect(compiled.manifest.capFlags & capabilityFlag.allProgramsPinned).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noSelfReentry).not.toBe(0);
  });

  test('all remaining guide template and Merkle helper snippets compile and run cleanly', () => {
    for (const compiled of [
      mentalModelTemplate(),
      namedInputTypesTemplate(),
      expressionsMathTemplate(),
      expressionsIfElseTemplate(),
      loopBreakIfTemplate(),
      guardSignerGroupTemplate(),
      signedDeltaTemplate(),
      assertPdaBumpTemplate(),
      merkleLeafPartsTemplate(),
    ]) {
      expect(compiled.bytes.length).toBeGreaterThan(0);
      expect(compiled.manifest.worstCaseVmCu).toBeGreaterThan(0);
    }

    const tree = buildMerkleTreeExample([key(60), key(61), key(62)]);
    expect(tree.root.length).toBe(32);
    expect(tree.proofFor(0).length).toBe(64);
  });
});
