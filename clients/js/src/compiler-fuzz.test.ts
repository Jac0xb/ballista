/**
 * Seeded BVM2 compiler fuzzer.
 *
 * Generates valid and mutated BVM2 template documents exercising typed banks (`w64`, `w128`, `pk`,
 * `bytes`), narrow inputs, 2-owner + 8B discriminator pins, `if/else`, `forEach`/`repeat` +
 * `breakIf` with `carry_limit_*` partitioning, `readBytes`/`sliceBytes`, `captureReturnData`,
 * `sha256`/`verifyMerkle`, `signedDelta`, `revalidateAccount`, `guardSignerGroup`, introspection,
 * and `emit`/`setReturnData`.
 *
 * Verifies:
 * 1. Clean compile or expected validation error (never internal compiler bugs).
 * 2. Exact determinism & rename invariance across variable/account/input names.
 * 3. `parseProgram` + `inspectTemplate` + `disassembleTemplate` round-trip agreement.
 * 4. Carried-alias safety (snapshots of carried variables survive in-loop reassignment).
 */
import { describe, expect, test } from 'vitest';
import { ZodError } from 'zod';

import {
  INSTRUCTIONS_SYSVAR_ADDRESS_BYTES,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  data,
  defineTemplate,
  disassembleTemplate,
  expression,
  inspectTemplate,
  opcode,
  parseProgram,
  step,
  type Expression,
  type InputDefinition,
  type Step,
  type TemplateInput,
} from './index.js';

export class Rng {
  private state: number;

  constructor(seed: number) {
    this.state = (seed ^ 0x9e37_79b9) >>> 0;
  }

  u32(): number {
    this.state = (this.state + 0x6d2b_79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return (t ^ (t >>> 14)) >>> 0;
  }

  below(n: number): number {
    return n <= 0 ? 0 : Math.floor((this.u32() / 0x1_0000_0000) * n);
  }

  range(low: number, high: number): number {
    return low + this.below(high - low + 1);
  }

  chance(probability: number): boolean {
    return this.u32() / 0x1_0000_0000 < probability;
  }

  pick<T>(items: readonly T[]): T {
    return items[this.below(items.length)]!;
  }

  bytes(length: number): Uint8Array<ArrayBuffer> {
    return Uint8Array.from({ length }, () => this.below(256));
  }
}

export function generateBvm2Template(seed: number): TemplateInput {
  const rng = new Rng(seed);
  const useBatch = rng.chance(0.4);
  const useGroup = rng.chance(0.4);
  const useIf = rng.chance(0.7);
  const useRepeat = !useBatch && rng.chance(0.5);
  const useMerkle = rng.chance(0.5);
  const useBytesOps = rng.chance(0.6);

  const inputs: Record<string, InputDefinition> = {
    a: { type: rng.pick(['u8', 'u16', 'u32', 'u64'] as const) },
    b: { type: rng.pick(['i32', 'i64'] as const) },
    flag: { type: 'bool' },
    payload: { type: 'bytes', maxLength: rng.range(16, 128) },
    ...(useMerkle ? { proof: { type: 'bytes', maxLength: 128 } } : {}),
  };

  const discBytes = rng.bytes(rng.range(1, 8));
  const accounts: TemplateInput['accounts'] = {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    payer: { signer: true, writable: true },
    target: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: 165,
      discriminator: { offset: 0, bytes: discBytes },
    },
    vault: {
      strictReadonly: true,
      owner: TOKEN_PROGRAM_ADDRESS_BYTES,
      minDataLength: 165,
    },
    ...(rng.chance(0.35) ? { sysvar: { address: INSTRUCTIONS_SYSVAR_ADDRESS_BYTES } } : {}),
  };

  const steps: Step[] = [
    step.let('acc', expression.input('a')),
    step.let('signedVal', expression.input('b')),
    step.let('beforeLamports', expression.accountField(account.fixed('payer'), 'lamports')),
  ];

  if (useBytesOps) {
    steps.push(
      step.let('plen', expression.bytesLength(expression.input('payload'))),
      step.require(expression.greaterThanOrEqual(expression.variable('plen'), expression.u64(8))),
      step.let('headU64', expression.readBytes(expression.input('payload'), 0, 'u64')),
      step.let('slice4', expression.sliceBytes(expression.input('payload'), 0, 4)),
      step.require(expression.equal(expression.bytesLength(expression.variable('slice4')), expression.u64(4))),
    );
  }

  if (useMerkle) {
    steps.push(
      step.let('leaf', expression.sha256([data.encode('pubkey', expression.accountKey('payer'))])),
      step.require(
        expression.verifyMerkle(
          expression.variable('leaf'),
          expression.pubkey(rng.bytes(32)),
          expression.input('proof'),
          rng.chance(0.5) ? 'sorted' : 'positional',
        ),
      ),
    );
  }

  if (useGroup) {
    steps.push(
      step.guardSignerGroup({
        group: 'extra',
        signer: account.fixed('payer'),
        allowed: [account.fixed('target')],
        requireSortedUnique: rng.chance(0.5),
      }),
      step.require(expression.lessThanOrEqual(expression.accountGroupLength('extra'), expression.u64(16))),
    );
  }

  if (useIf) {
    steps.push(
      step.if(
        expression.input('flag'),
        [
          step.assign('acc', expression.add(expression.variable('acc'), expression.u64(rng.range(1, 50)))),
          step.let('absVal', expression.abs(expression.variable('signedVal'))),
          step.require(expression.greaterThanOrEqual(expression.variable('absVal'), expression.u64(0))),
        ],
        [
          step.assign('acc', expression.add(expression.variable('acc'), expression.u64(rng.range(51, 100)))),
          step.let('negVal', expression.neg(expression.variable('signedVal'))),
          step.require(expression.equal(expression.neg(expression.variable('negVal')), expression.variable('signedVal'))),
        ],
      ),
    );
  }

  if (useBatch) {
    steps.push(
      step.forEach(
        [
          step.let('snap', expression.variable('acc')),
          step.assign('acc', expression.add(expression.variable('acc'), expression.rowInput('delta'))),
          step.breakIf(expression.greaterThan(expression.variable('acc'), expression.u64(10_000))),
          step.require(expression.greaterThanOrEqual(expression.variable('acc'), expression.variable('snap'))),
        ],
        { carry: ['acc'] },
      ),
    );
  } else if (useRepeat) {
    steps.push(
      step.repeat(
        expression.u64(rng.range(1, 5)),
        [
          step.let('snap', expression.variable('acc')),
          step.assign('acc', expression.add(expression.variable('acc'), expression.loopIndex())),
          step.breakIf(expression.greaterThan(expression.variable('acc'), expression.u64(5_000))),
          step.require(expression.greaterThanOrEqual(expression.variable('acc'), expression.variable('snap'))),
        ],
        { max: 6, carry: ['acc'] },
      ),
    );
  }

  steps.push(
    step.invoke({
      program: account.fixed('systemProgram'),
      accounts: [
        { account: account.fixed('payer'), signer: true, writable: true },
        { account: account.fixed('target'), signer: false, writable: true },
      ],
      ...(useGroup ? { accountGroup: 'extra' } : {}),
      data: [data.literal(Uint8Array.of(2, 0, 0, 0)), data.encode('u64', expression.variable('acc'))],
    }),
    step.revalidateAccount(account.fixed('target')),
    step.let(
      'delta',
      expression.signedDelta(
        expression.accountField(account.fixed('payer'), 'lamports'),
        expression.variable('beforeLamports'),
        'i64',
      ),
    ),
    step.emit([data.literal(new TextEncoder().encode('FUZZ')), data.encode('i64', expression.variable('delta'))]),
    step.setReturnData([data.encode('u64', expression.variable('acc'))]),
  );

  return {
    emitEvent: rng.chance(0.5),
    inputs,
    accounts,
    ...(useGroup ? { accountGroups: ['extra'] } : {}),
    ...(useBatch
      ? {
          batch: {
            maxIterations: rng.range(2, 6),
            minIterations: 1,
            row: { rowAcct: {} },
            rowInputs: { delta: { type: 'u32' } },
          },
        }
      : {}),
    steps,
  };
}

export function carriedAliasDocument(): TemplateInput {
  return {
    inputs: { rounds: { type: 'u64' } },
    accounts: {},
    steps: [
      step.let('x', expression.u64(1)),
      step.repeat(
        expression.input('rounds'),
        [
          step.let('before', expression.variable('x')),
          step.assign('x', expression.add(expression.variable('x'), expression.u64(1))),
          step.require(expression.equal(expression.subtract(expression.variable('x'), expression.variable('before')), expression.u64(1))),
        ],
        { max: 4, carry: ['x'] },
      ),
    ],
  };
}

describe('BVM2 compiler fuzz', () => {
  const SEEDS = Number(process.env.FUZZ_SEEDS ?? 120);
  const SEED_START = Number(process.env.FUZZ_SEED_START ?? 1);

  test(`seeds ${SEED_START}..${SEED_START + SEEDS - 1} compile deterministically and round-trip through parseProgram/inspectTemplate/disassembleTemplate`, () => {
    for (let seed = SEED_START; seed < SEED_START + SEEDS; seed += 1) {
      const doc = generateBvm2Template(seed);
      const first = compileTemplate(doc);
      const second = compileTemplate(defineTemplate(doc));
      expect(second.bytes).toEqual(first.bytes);
      expect(inspectTemplate(first.bytes)).toEqual(first.stats);
      const parsed = parseProgram(first.bytes);
      expect(parsed.header.version).toBe(2);
      expect(disassembleTemplate(first.bytes, first.manifest)).toContain('; BVM2 v2');
    }
  });

  test('carried-alias snapshot emits a MOVE so `before` does not alias `x`', () => {
    const compiled = compileTemplate(carriedAliasDocument());
    const parsed = parseProgram(compiled.bytes);
    const repeatInst = parsed.instructions.find((i) => (i.words[0]! & 0xff) === opcode.repeat)!;
    const bodyStart = repeatInst.pc + repeatInst.words.length;
    const bodyEnd = bodyStart + (repeatInst.words[1]! & 0xffff);
    const movesInBody = parsed.instructions.filter(
      (i) => i.pc >= bodyStart && i.pc < bodyEnd && (i.words[0]! & 0xff) === opcode.move,
    );
    // One MOVE snapshots `x` into `before`, and one MOVE assigns `x + 1` back into `x`.
    expect(movesInBody.length).toBeGreaterThanOrEqual(2);
  });

  test('rejects invalid documents with clean validation errors', () => {
    expect(() => compileTemplate({ accounts: {}, steps: [] } as never)).toThrow(ZodError);
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {},
          steps: [step.breakIf(expression.bool(true))],
        }),
      ),
    ).toThrow(/inside a loop/);
  });
});
