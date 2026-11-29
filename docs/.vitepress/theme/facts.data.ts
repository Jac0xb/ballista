import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
// Type-only: VitePress bundles this file as CommonJS, which cannot require the ESM-only package.
import type { LoaderModule } from 'vitepress';

/** Live repository facts loaded at docs build time from fixtures/. */
export interface Facts {
  /** Number of benchmarked cookbook examples in fixtures/benchmarks.json. */
  examples: number;
  /** Number of protocol templates in fixtures/protocol-examples.json. */
  protocolExamples: number;
  /** Smallest and largest protocol template payload sizes in bytes. */
  protocolMinBytes: number;
  protocolMaxBytes: number;
  /** Byte length of each protocol template by fixture key. */
  protocolSizes: Record<string, number>;
  /** Byte length of each flagship Policy Vault template from fixtures/manifest.json. */
  vaultSizes: {
    aiAgentPaymentVault: number;
    deferredSquadsSwap: number;
    pythStopLossIntent: number;
  };
  /** Static worst-case VM CU of each flagship Policy Vault template. */
  vaultWorstCaseCu: {
    aiAgentPaymentVault: number;
    deferredSquadsSwap: number;
    pythStopLossIntent: number;
  };
  /** Named Mollusk CU ceilings from fixtures/cu-ceilings.json (camelCase keys safe for markdown templates). */
  cu: {
    emptyRun: number;
    singleTransfer: number;
    singleTransferTrailer: number;
    inlineEmpty: number;
    inlineTransfer: number;
    payrollBatch: number;
    createGrantAiAgent: number;
    runAsGrantAiAgent: number;
    runAsGrantDutchBounty: number;
    vaultOwnerInvoke: number;
    revokeGrant: number;
    closeGrant: number;
  };
  /** SHA-256 of the built ballista.so from fixtures/program-sha256.txt. */
  programSha256: string;
  /** Error counts from fixtures/{runtime,verifier}-error-names.txt. */
  runtimeErrorCount: number;
  verifierErrorCount: number;
  totalErrorCount: number;
}

declare const data: Facts;
export { data };

const BENCHMARKS_PATH = '../../../fixtures/benchmarks.json';
const PROTOCOL_EXAMPLES_PATH = '../../../fixtures/protocol-examples.json';
const MANIFEST_PATH = '../../../fixtures/manifest.json';
const CU_CEILINGS_PATH = '../../../fixtures/cu-ceilings.json';
const PROGRAM_SHA_PATH = '../../../fixtures/program-sha256.txt';
const RUNTIME_ERRORS_PATH = '../../../fixtures/runtime-error-names.txt';
const VERIFIER_ERRORS_PATH = '../../../fixtures/verifier-error-names.txt';

function readText(relPath: string): string {
  return readFileSync(fileURLToPath(new URL(relPath, import.meta.url)), 'utf8');
}

function readJson<T>(relPath: string): T {
  return JSON.parse(readText(relPath)) as T;
}

function countNonEmptyLines(relPath: string): number {
  return readText(relPath)
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith('#')).length;
}

function requireCu(map: Record<string, number>, key: string): number {
  const val = map[key];
  if (typeof val !== 'number') {
    throw new Error(`Missing CU benchmark key in fixtures/cu-ceilings.json: ${key}`);
  }
  return val;
}

const loader: LoaderModule = {
  watch: [
    BENCHMARKS_PATH,
    PROTOCOL_EXAMPLES_PATH,
    MANIFEST_PATH,
    CU_CEILINGS_PATH,
    PROGRAM_SHA_PATH,
    RUNTIME_ERRORS_PATH,
    VERIFIER_ERRORS_PATH,
  ],
  load(): Facts {
    const benchmarks = readJson<Record<string, unknown>>(BENCHMARKS_PATH);
    const protocols = readJson<Record<string, { payload: string }>>(PROTOCOL_EXAMPLES_PATH);
    const manifest = readJson<Record<string, { stats: { payloadBytes: number; worstCaseVmCu: number } }>>(MANIFEST_PATH);
    const rawCu = readJson<Record<string, number>>(CU_CEILINGS_PATH);

    const protocolSizes: Record<string, number> = {};
    for (const [name, entry] of Object.entries(protocols)) {
      protocolSizes[name] = entry.payload.length / 2;
    }
    const sizeValues = Object.values(protocolSizes);

    const shaLine = readText(PROGRAM_SHA_PATH)
      .split('\n')
      .map((line) => line.trim())
      .find((line) => line.length > 0 && !line.startsWith('#'));
    const programSha256 = shaLine ? shaLine.split(/\s+/)[0] ?? '' : '';

    const runtimeErrorCount = countNonEmptyLines(RUNTIME_ERRORS_PATH);
    const verifierErrorCount = countNonEmptyLines(VERIFIER_ERRORS_PATH);

    return {
      examples: Object.keys(benchmarks).length,
      protocolExamples: sizeValues.length,
      protocolMinBytes: Math.min(...sizeValues),
      protocolMaxBytes: Math.max(...sizeValues),
      protocolSizes,
      vaultSizes: {
        aiAgentPaymentVault: manifest['ai-agent-payment-vault']?.stats.payloadBytes ?? 0,
        deferredSquadsSwap: manifest['deferred-squads-swap']?.stats.payloadBytes ?? 0,
        pythStopLossIntent: manifest['pyth-stop-loss-intent']?.stats.payloadBytes ?? 0,
      },
      vaultWorstCaseCu: {
        aiAgentPaymentVault: manifest['ai-agent-payment-vault']?.stats.worstCaseVmCu ?? 0,
        deferredSquadsSwap: manifest['deferred-squads-swap']?.stats.worstCaseVmCu ?? 0,
        pythStopLossIntent: manifest['pyth-stop-loss-intent']?.stats.worstCaseVmCu ?? 0,
      },
      cu: {
        emptyRun: requireCu(rawCu, 'run, empty template'),
        singleTransfer: requireCu(rawCu, 'run, one system transfer'),
        singleTransferTrailer: requireCu(rawCu, 'run, one system transfer with post-condition'),
        inlineEmpty: requireCu(rawCu, 'run, inline empty template'),
        inlineTransfer: requireCu(rawCu, 'run, inline one system transfer'),
        payrollBatch: requireCu(rawCu, 'run, payroll 30 rows'),
        createGrantAiAgent: requireCu(rawCu, 'create grant, ai agent vault'),
        runAsGrantAiAgent: requireCu(rawCu, 'run as grant, ai agent payment vault'),
        runAsGrantDutchBounty: requireCu(rawCu, 'run as grant, dutch bounty, no cpi'),
        vaultOwnerInvoke: requireCu(rawCu, 'vault owner invoke, system transfer'),
        revokeGrant: requireCu(rawCu, 'revoke grant'),
        closeGrant: requireCu(rawCu, 'close grant, owner'),
      },
      programSha256,
      runtimeErrorCount,
      verifierErrorCount,
      totalErrorCount: runtimeErrorCount + verifierErrorCount,
    };
  },
};

export default loader;
