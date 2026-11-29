/**
 * Typed-bank linear-scan register allocation and two-zone loop partitioning (`carry_limit_*`).
 *
 * In `BVM2`, registers are split across 4 untagged typed banks (`w64`, `w128`, `pk`, `bytes`),
 * linear-scan reuse runs unconditionally, and loops partition each bank into Zone 0
 * (`0 .. carryLimit[B]`, carried or live across loops) and Zone 1 (`carryLimit[B] .. regs[B]`,
 * loop-local scratch). These tests decode the compiled `BVM2` bytecode directly via `parseProgram`.
 */
import { describe, expect, test } from 'vitest';

import {
  account,
  compileTemplate,
  data,
  defineTemplate,
  expression,
  inspectTemplate,
  opcode,
  parseProgram,
  step,
  unpackB4,
  unpackR3,
  type CompiledTemplate,
  type Step,
  type TemplateInput,
} from './index.js';

const lamports = (name: string) => expression.accountField(account.fixed(name), 'lamports');

function balanceChecks(count: number, prefix = 'check'): Step[] {
  return Array.from({ length: count }, (_, index) =>
    step.require(expression.lessThanOrEqual(lamports('left'), lamports('right')), `${prefix}${index}`),
  );
}

const accounts = { left: {}, right: {} } as const;

function compile(template: TemplateInput): CompiledTemplate {
  const compiled = compileTemplate(defineTemplate(template));
  expect(inspectTemplate(compiled.bytes)).toEqual(compiled.stats);
  return compiled;
}

describe('BVM2 typed-bank register allocator', () => {
  test('reuses w64 registers unconditionally via linear scan across many sequential checks', () => {
    // 22 checks of 3 w64 values each (66 virtual w64 values), only 2-3 live at once.
    const compiled = compile({ accounts, steps: balanceChecks(22) });
    expect(compiled.stats.banks.w64).toBeLessThanOrEqual(3);
    expect(compiled.stats.banks.w128).toBe(0);
    expect(compiled.stats.banks.pk).toBe(0);
    expect(compiled.stats.banks.bytes).toBe(0);
    expect(compiled.stats.carryLimits).toEqual({ w64: 0, w128: 0, pk: 0, bytes: 0 });

    const parsed = parseProgram(compiled.bytes);
    expect(parsed.header.regsW64).toBe(compiled.stats.banks.w64);
    // Every check reads left & right lamports, compares them, and requires the bool.
    const ops = parsed.instructions.slice(0, 8).map((inst) => inst.words[0]! & 0xff);
    expect(ops).toEqual([
      opcode.accountMeta,
      opcode.accountMeta,
      opcode.cmp64,
      opcode.require,
      opcode.accountMeta,
      opcode.accountMeta,
      opcode.cmp64,
      opcode.require,
    ]);
  });

  test('allocates independent register indices per bank (w64, w128, pk, bytes)', () => {
    const compiled = compile({
      inputs: {
        num: { type: 'u64' },
        big: { type: 'u128' },
        who: { type: 'pubkey' },
        blob: { type: 'bytes', maxLength: 32 },
      },
      accounts,
      steps: [
        step.setReturnData([
          data.encode('u64', expression.input('num')),
          data.encode('u128', expression.input('big')),
          data.encode('pubkey', expression.input('who')),
          data.encode('bytes', expression.input('blob')),
        ]),
      ],
    });
    expect(compiled.stats.banks).toEqual({ w64: 1, w128: 1, pk: 1, bytes: 1 });
    const parsed = parseProgram(compiled.bytes);
    // Each bank starts at register 0 independently.
    expect(parsed.segments.map((s) => s.register)).toEqual([0, 0, 0, 0]);
  });

  test('partitions loops into Zone 0 (carried / cross-loop) and Zone 1 (loop-local scratch)', () => {
    const compiled = compile({
      inputs: { passes: { type: 'u64' }, stride: { type: 'u64' } },
      accounts,
      steps: [
        ...balanceChecks(10, 'before'),
        step.let('total', expression.u64(0)),
        step.let('rounds', expression.u64(0)),
        step.let('kept', expression.u64(0)),
        step.repeat(
          expression.input('passes'),
          [
            step.let('term', expression.multiply(expression.loopIndex(), expression.input('stride'))),
            step.assign('total', expression.add(expression.variable('total'), expression.variable('term'))),
            step.assign('rounds', expression.add(expression.variable('rounds'), expression.u64(1))),
            ...balanceChecks(2, 'during'),
          ],
          { max: 8, carry: ['total', 'rounds', 'kept'] },
        ),
        ...balanceChecks(2, 'after'),
        step.setReturnData([data.encode('u64', expression.variable('total'))]),
      ],
    });

    const parsed = parseProgram(compiled.bytes);
    // `stride`, `total`, `rounds`, `kept` are all Zone 0 (live across or carried in the loop).
    expect(parsed.header.carryLimitW64).toBeGreaterThanOrEqual(4);
    expect(parsed.header.regsW64).toBeGreaterThan(parsed.header.carryLimitW64);

    // Every write inside the loop to a Zone 0 register must be a MOVE (carried assignment)
    // and never a scratch temporary (`balanceChecks`).
    const repeatInst = parsed.instructions.find((i) => (i.words[0]! & 0xff) === opcode.repeat)!;
    const bodyStartPc = repeatInst.pc + repeatInst.words.length;
    const bodyEndPc = bodyStartPc + (repeatInst.words[1]! & 0xffff);
    const bodyInsts = parsed.instructions.filter((i) => i.pc >= bodyStartPc && i.pc < bodyEndPc);

    for (const inst of bodyInsts) {
      const w0 = inst.words[0]!;
      const [op, , f2] = unpackB4(w0);
      if (op === opcode.accountMeta) {
        // Loop-local balance checks and loopIndex MUST be allocated in Zone 1 (>= carryLimitW64).
        expect(f2).toBeGreaterThanOrEqual(parsed.header.carryLimitW64);
      }
      if (op === opcode.alu64) {
        const { dst } = unpackR3(w0);
        expect(dst).toBeGreaterThanOrEqual(parsed.header.carryLimitW64);
      }
    }

    // `total` in setReturnData must live in Zone 0 (< carryLimitW64).
    const retInst = parsed.instructions.find((i) => (i.words[0]! & 0xff) === opcode.setReturnData)!;
    const segStart = retInst.words[1]! & 0xffff;
    expect(parsed.segments[segStart]!.register).toBeLessThan(parsed.header.carryLimitW64);
  });

  test('preserves outer assigned variables across if/else branches without aliasing', () => {
    const compiled = compile({
      inputs: { flag: { type: 'bool' } },
      accounts,
      steps: [
        step.let('result', expression.u64(0)),
        step.if(
          expression.input('flag'),
          [
            ...balanceChecks(5, 'thenCheck'),
            step.assign('result', expression.add(lamports('left'), expression.u64(10))),
          ],
          [
            ...balanceChecks(5, 'elseCheck'),
            step.assign('result', expression.add(lamports('right'), expression.u64(20))),
          ],
        ),
        step.setReturnData([data.encode('u64', expression.variable('result'))]),
      ],
    });
    expect(compiled.stats.banks.w64).toBeLessThanOrEqual(5);
    const parsed = parseProgram(compiled.bytes);
    expect(parsed.instructions.some((i) => (i.words[0]! & 0xff) === opcode.if)).toBe(true);
    expect(parsed.instructions.some((i) => (i.words[0]! & 0xff) === opcode.else)).toBe(true);
    expect(parsed.instructions.some((i) => (i.words[0]! & 0xff) === opcode.endif)).toBe(true);
  });

  test("an invoke's data keeps its register past the values its guard computes", () => {
    const compiled = compile({
      accounts: { program: { executable: true, address: new Uint8Array(32).fill(9) }, ...accounts },
      steps: [
        ...balanceChecks(21),
        step.invoke({
          program: account.fixed('program'),
          accounts: [],
          data: [data.encode('u64', expression.subtract(lamports('left'), expression.u64(5)))],
          when: expression.lessThan(lamports('right'), lamports('left')),
          label: 'pay',
        }),
      ],
    });
    const parsed = parseProgram(compiled.bytes);
    const invokeInst = parsed.instructions.find((i) => (i.words[0]! & 0xff) === opcode.invoke)!;
    const [, cpiIdx, guardReg] = unpackB4(invokeInst.words[0]!);
    const amountReg = parsed.segments[parsed.cpis[cpiIdx!]!.segmentStart]!.register;
    expect(amountReg).not.toBe(guardReg);
  });

  test('fails with a clear bank overflow message when more than 64 w64 values are live at once', () => {
    const template = () =>
      compileTemplate(
        defineTemplate({
          accounts: { program: { executable: true, address: new Uint8Array(32).fill(9) }, ...accounts },
          steps: [
            step.let('extra', expression.u64(999)),
            step.invoke({
              program: account.fixed('program'),
              accounts: [],
              data: Array.from({ length: 64 }, (_, index) => data.encode('u64', expression.u64(index))),
              label: 'payAll',
            }),
            step.require(expression.equal(expression.variable('extra'), expression.u64(999)), 'afterPayAll'),
          ],
        }),
      );
    expect(template).toThrow(/more than 64 w64 registers: 65 values are live at once at steps\[1\] \(payAll\)/);
  });

  test('fails when exceeding the 512 VM instruction limit', () => {
    const template = () => compileTemplate(defineTemplate({ accounts, steps: balanceChecks(130) }));
    expect(template).toThrow(/maximum is 512/);
  });
});
