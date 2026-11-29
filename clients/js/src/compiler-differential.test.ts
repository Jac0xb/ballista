/**
 * Optional differential corpus writer for cross-checking TypeScript (`@jac0xb/ballista`) against
 * Rust (`ballista-sdk`) BVM2 compilation.
 *
 * Set `COMPILER_DIFF_OUT=/path/to/corpus.json` to emit a corpus; without it, this suite is skipped.
 */
import { writeFileSync } from 'node:fs';

import { describe, expect, test } from 'vitest';

import { compileTemplate, type TemplateInput } from './index.js';

const OUT = process.env.COMPILER_DIFF_OUT;
const SEED_START = Number(process.env.COMPILER_DIFF_SEED_START ?? 1);
const SEEDS = Number(process.env.COMPILER_DIFF_SEEDS ?? 200);

const fuzz = OUT ? await import('./compiler-fuzz.test.js') : undefined;

export interface DifferentialEntry {
  name: string;
  document: TemplateInput;
  bytes?: string;
  error?: string;
}

const hex = (bytes: Uint8Array) => Buffer.from(bytes).toString('hex');

export function documentJson(value: unknown): string {
  return JSON.stringify(value, (_key, current: unknown) => {
    if (typeof current === 'bigint') return { $bigint: current.toString() };
    if (current instanceof Uint8Array) return { $bytes: hex(current) };
    return current;
  });
}

function entry(name: string, document: TemplateInput): DifferentialEntry {
  try {
    const compiled = compileTemplate(document);
    return { name, document, bytes: hex(compiled.bytes) };
  } catch (error) {
    return { name, document, error: error instanceof Error ? error.message : String(error) };
  }
}

describe.runIf(OUT)('BVM2 compiler differential', () => {
  test('writes the differential corpus', () => {
    const entries: DifferentialEntry[] = [entry('carriedAlias', fuzz!.carriedAliasDocument())];
    for (let seed = SEED_START; seed < SEED_START + SEEDS; seed += 1) {
      entries.push(entry(`seed ${seed}`, fuzz!.generateBvm2Template(seed)));
    }
    writeFileSync(OUT!, `[\n${entries.map((current) => documentJson(current)).join(',\n')}\n]\n`);
    expect(entries.filter((e) => e.bytes !== undefined).length).toBeGreaterThan(0);
  });
});
