import { describe, expect, it } from 'vitest';

import { CAP_FORWARDS_UNSCANNED_GROUP, CAP_IMMUTABLE, CAP_NO_UNSCANNED_GROUPS } from '../src/bvm2/constants.js';
import { concatBytes, hexEncode } from '../src/bvm2/crypto.js';
import { verifyProgram } from '../src/bvm2/verify.js';
import { generateBallistaSdkCode } from '../src/graph/codegen.js';
import { compileGraphToBvm2 } from '../src/graph/compiler.js';
import { decompileBvm2ToGraph } from '../src/graph/decompiler.js';
import { emptyGraph } from '../src/graph/types.js';
import { explainTemplate, formatReportMarkdown, LIGHTHOUSE_OPTIONAL } from '../src/nl/explain.js';
import { StudioEditor } from '../src/state/editor.js';
import { libraryTemplate, TEMPLATE_LIBRARY } from '../src/templates/library.js';

const build = (id: string) => libraryTemplate(id)!.build();
const compile = (id: string) => compileGraphToBvm2(build(id));

describe('account-group guards (#42: allowSignerWritable on Jupiter routes)', () => {
  it('Jupiter routes guarded with allowSignerWritable: on-chain bit clear, INFO finding, READY, 0 CRITICAL/HIGH/MEDIUM', () => {
    for (const id of ['jupiter-oracle-swap', 'jupiter-kamino-deposit', 'token-sweep-swap']) {
      const r = compile(id);
      const caps = r.manifest!.capFlags;
      expect(caps & CAP_NO_UNSCANNED_GROUPS, id).toBe(0); // identical to verify.rs / wire.ts
      expect(caps & CAP_FORWARDS_UNSCANNED_GROUP, id).toBeTruthy();
      expect(r.verify!.findings.unscannedInvokePcs, id).toEqual([]);
      expect(r.verify!.findings.allowSignerWritableInvokePcs.length, id).toBe(1);
      const report = explainTemplate(build(id));
      expect(report.counts, id).toMatchObject({ critical: 0, high: 0, medium: 0 });
      expect(report.squads.status, id).toBe('READY');
      const w = report.warnings.find((x) => x.id === 'signer-writable-group')!;
      expect(w.severity).toBe('INFO');
      expect(w.detail).toBe('Route group scans all signer token accounts and mints; signer SOL account may appear writable for fees/WSOL — add PC_SOL_MAX_DEBIT to cap SOL spend.');
      expect(w.remediation).toContain('PC_SOL_MAX_DEBIT');
      expect(w.nodeIds?.length).toBeGreaterThan(0);
      expect(report.warnings.find((x) => x.id === 'dynamic-writable')!.severity, id).toBe('INFO');
      expect(report.scorecard.find((c) => c.id === 'anti-drain'), id).toMatchObject({ status: 'pass', value: 'Scanned (SOL fee-payer allowed)' });
    }
    expect(compile('jupiter-oracle-swap').disassembly).toContain('flags=allow_signer_writable');
  });

  it('Squads envelope stays strict: CAP_NO_UNSCANNED_GROUPS set and READY', () => {
    const r = compile('squads-guarded-swap');
    expect(r.manifest!.capFlags & CAP_NO_UNSCANNED_GROUPS).toBeTruthy();
    expect(r.verify!.findings.allowSignerWritableInvokePcs).toEqual([]);
    const report = explainTemplate(build('squads-guarded-swap'));
    expect(report.squads.status).toBe('READY');
    expect(report.warnings).toEqual([]);
  });

  it('a truly unguarded group with a delegated signer stays CRITICAL', () => {
    const r = compile('unsafe-red-flag-demo');
    expect(r.verify!.findings.unscannedInvokePcs.length).toBe(1);
    expect(r.verify!.findings.allowSignerWritableInvokePcs).toEqual([]);
    const report = explainTemplate(build('unsafe-red-flag-demo'));
    const w = report.warnings.find((x) => x.id === 'unscanned-group')!;
    expect(w.severity).toBe('CRITICAL');
    expect(w.title).toBe('Unscanned account group');
    expect(report.squads.status).toBe('UNSAFE');
    expect(report.scorecard.find((c) => c.id === 'anti-drain')).toMatchObject({ status: 'fail', value: 'Unscanned' });
    // Unguarded group: dynamic-writable and signer delegation stay MEDIUM (never softened to INFO).
    expect(report.warnings.find((x) => x.id === 'dynamic-writable')!.severity).toBe('MEDIUM');
    expect(report.warnings.find((x) => x.id === 'signer-delegation')!.severity).toBe('MEDIUM');
  });
});

describe('Squads v4 readiness of the official library', () => {
  const official = TEMPLATE_LIBRARY.filter((t) => t.badge !== 'RED FLAG');

  it('all 12 official templates are READY with 0 CRITICAL / HIGH / MEDIUM warnings', () => {
    expect(official).toHaveLength(12);
    for (const t of official) {
      const r = explainTemplate(t.build());
      expect(r.squads.status, t.id).toBe('READY');
      expect(r.counts, t.id).toMatchObject({ critical: 0, high: 0, medium: 0 });
      expect(r.warnings.filter((w) => w.severity !== 'INFO'), t.id).toEqual([]);
      expect(r.scorecard.find((c) => c.id === 'squads'), t.id).toMatchObject({ status: 'pass', value: 'READY' });
      expect(r.scorecard.find((c) => c.id === 'anti-drain')!.status, t.id).toBe('pass');
    }
  });

  it('missing Lighthouse post-conditions are an optional INFO note, never a downgrade', () => {
    const r = explainTemplate(build('starter-sol-transfer'));
    expect(r.postConditions).toEqual([]);
    expect(r.squads.status).toBe('READY');
    expect(r.squads.reasons).toContain(LIGHTHOUSE_OPTIONAL);
    const d = r.warnings.find((w) => w.id === 'signer-delegation')!;
    expect(d.severity).toBe('INFO');
    expect(d.remediation).toBe(LIGHTHOUSE_OPTIONAL);
    expect(LIGHTHOUSE_OPTIONAL).toContain('PC_SOL_MAX_DEBIT / PC_TOKEN_MIN_DELTA');
  });

  it('the red-flag demo stays UNSAFE with 4 CRITICAL + 1 HIGH', () => {
    const r = explainTemplate(build('unsafe-red-flag-demo'));
    expect(r.squads.status).toBe('UNSAFE');
    expect(r.counts.critical).toBe(4);
    expect(r.counts.high).toBe(1);
  });

  it('bare bytecode of a clean template is CAUTION until CAP_IMMUTABLE is checked on-chain', () => {
    const r = explainTemplate(hexEncode(compile('starter-top-up').bytes!));
    expect(r.counts).toMatchObject({ critical: 0, high: 0, medium: 0 });
    expect(r.squads.status).toBe('CAUTION');
    expect(r.squads.reasons).toEqual(['Bare bytecode — verify CAP_IMMUTABLE on-chain via RunChecked.']);
  });
});

describe('executive summary: pre-checks vs post-checks', () => {
  it('counts requires before and after the first CPI and phrases them accurately', () => {
    const kamino = explainTemplate(build('jupiter-kamino-deposit'));
    expect([kamino.preChecks, kamino.postChecks]).toEqual([2, 2]);
    expect(kamino.executiveSummary).toContain('checks 2 conditions before and 2 after calling Jupiter Aggregator v6 and Kamino Lending');
    const checked = explainTemplate(build('starter-checked-transfer'));
    expect([checked.preChecks, checked.postChecks]).toEqual([0, 1]);
    expect(checked.executiveSummary).toContain('It calls SPL Token, then checks 1 condition.');
    const sweep = explainTemplate(build('token-sweep-swap'));
    expect([sweep.preChecks, sweep.postChecks]).toEqual([1, 4]);
    const oracle = explainTemplate(build('jupiter-oracle-swap'));
    expect([oracle.preChecks, oracle.postChecks]).toEqual([6, 0]);
    expect(oracle.executiveSummary).toContain('It checks 6 conditions before calling Jupiter Aggregator v6.');
    expect(oracle.executiveSummary).not.toMatch(/before acting/);
    const topUp = explainTemplate(build('starter-top-up'));
    expect(topUp.executiveSummary).toContain('It calls System Program conditionally, with no require checks.');
  });

  it('keeps every summary to a few short sentences and every report free of emoji', () => {
    const emoji = /[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}\u{2B50}\u{23F0}-\u{23FF}\u{2690}-\u{269F}]/u;
    for (const t of TEMPLATE_LIBRARY) {
      const r = explainTemplate(t.build());
      expect(emoji.test(JSON.stringify(r)), t.id).toBe(false);
      expect(emoji.test(formatReportMarkdown(r)), t.id).toBe(false);
      expect(r.executiveSummary.split(/(?<=\.)\s+/).length, t.id).toBeLessThanOrEqual(5);
      expect(r.executiveSummary.length, t.id).toBeLessThan(330);
    }
  });
});

describe('mutability is never fabricated for bare bytecode', () => {
  const r = compile('merkle-allowlist-inline');

  it('bare bytecode: unknown mutability, no CAP_IMMUTABLE, no closable warning, RunChecked note', () => {
    const report = explainTemplate(hexEncode(r.bytes!));
    expect(report.mutability).toBe('unknown');
    expect(report.immutable).toBe(false);
    expect(report.manifest!.capFlags & CAP_IMMUTABLE).toBe(0);
    expect(report.executiveSummary).toContain('Mutability is not encoded in bare bytecode (depends on CreateTemplate flags).');
    expect(report.executiveSummary).not.toMatch(/immutable|closable/);
    const card = report.scorecard.find((c) => c.id === 'immutability')!;
    expect(card).toMatchObject({ status: 'info', value: 'Unknown (bare bytecode)' });
    expect(report.warnings.some((w) => w.id === 'mutable')).toBe(false);
    expect(report.squads.reasons).toContain('Bare bytecode — verify CAP_IMMUTABLE on-chain via RunChecked.');
    expect(report.squads.requiredCapFlags & CAP_IMMUTABLE).toBeTruthy();
  });

  it('a 128-byte header decides: immutable vs closable', () => {
    const immutable = explainTemplate(concatBytes([r.headerBytes!, r.bytes!]));
    expect(immutable.mutability).toBe('immutable');
    expect(immutable.executiveSummary).toContain('this immutable template');
    const unsafe = compile('unsafe-red-flag-demo');
    const closable = explainTemplate(concatBytes([unsafe.headerBytes!, unsafe.bytes!]));
    expect(closable.mutability).toBe('closable');
    expect(closable.warnings.find((w) => w.id === 'mutable')!.severity).toBe('MEDIUM');
  });

  it('graphs report the mutability chosen in Template Settings', () => {
    expect(explainTemplate(build('starter-top-up')).mutability).toBe('immutable');
    expect(explainTemplate(build('unsafe-red-flag-demo')).mutability).toBe('closable');
  });
});

describe('inline immediates (rhsValue) on compare & math', () => {
  it('library graphs carry no standalone Const cards for trivial numbers', () => {
    const trivial = new Set(['0', '1', '2', '19', '23', '50', '60']);
    for (const t of TEMPLATE_LIBRARY) {
      const g = t.build();
      const consts = g.nodes.filter((n) => n.kind === 'const');
      for (const c of consts) {
        if (c.config.value === '0' && t.id === 'token-sweep-swap') continue; // the `total = 0` initializer
        expect(trivial.has(c.config.value ?? ''), `${t.id}: ${c.label}`).toBe(false);
        expect(c.label, t.id).not.toMatch(/^(Const|Constant)$/);
        expect(c.config.displayValue, `${t.id}: ${c.label}`).toBeTruthy();
      }
    }
    const oracle = build('jupiter-oracle-swap');
    expect(oracle.nodes.length).toBeLessThanOrEqual(26);
    expect(oracle.nodes.filter((n) => n.kind === 'const')).toHaveLength(0);
    expect(oracle.nodes.find((n) => n.kind === 'compare' && n.config.rhsValue === '60')!.config.rhsLabel).toBe('60 sec');
  });

  it('compiles rhsValue to IMM_RHS and lifts it back into rhsValue on decompile', () => {
    const r = compile('jupiter-oracle-swap');
    expect(r.disassembly).toContain('CMP_LTE_I64');
    expect(r.disassembly).toMatch(/CMP_LTE_I64 w\d+, w\d+, 60/);
    expect(r.disassembly).toMatch(/SUB_U64 w\d+, w\d+, 1\n/);
    const g = decompileBvm2ToGraph(r.bytes!);
    const cmps = g.nodes.filter((n) => n.kind === 'compare' && n.config.rhsValue !== undefined);
    expect(cmps.map((n) => n.config.rhsValue)).toEqual(expect.arrayContaining(['1', '60', '23', '50']));
    expect(g.nodes.filter((n) => n.kind === 'const').every((n) => !['1', '23', '50', '60'].includes(n.config.value ?? ''))).toBe(true);
    const again = compileGraphToBvm2(g);
    expect(again.ok).toBe(true);
    expect(again.manifest!.capFlags).toBe(r.manifest!.capFlags);
  });

  it('emits typed literals in generated SDK code', () => {
    const code = generateBallistaSdkCode(build('jupiter-oracle-swap'));
    expect(code).toContain('expression.lessThanOrEqual(expression.subtract(expression.clockUnixTimestamp(), expression.accountData(account.fixed(\'priceUpdate\'), 93, \'i64\')), expression.i64(60n))');
    expect(code).toContain("expression.u64(23n)");
    expect(code).toContain("expression.pubkey(addressBytes('");
  });

  it('works from the editor: signed and oversized right-hand values, wired b wins, bad values point at the node', () => {
    const editor = new StudioEditor(emptyGraph());
    editor.addInput({ name: 'delta', type: 'i64' });
    const req = editor.addNode('require', 0, 0);
    const cmp = editor.addNode('compare', 0, 0, { op: 'gte', rhsValue: '-5', rhsLabel: '−5 units' });
    const load = editor.addNode('loadInput', 0, 0);
    expect(editor.node(load)!.config.input).toBe('delta'); // smart default
    editor.connect('entry', 'next', req, 'in');
    editor.connect(cmp, 'out', req, 'cond');
    editor.connect(load, 'out', cmp, 'a');
    let r = editor.compile();
    expect(r.ok).toBe(true);
    expect(r.disassembly).toContain('CMP_GTE_I64 w0, w0, -5');
    editor.updateNode(cmp, { config: { rhsValue: '9000000000000' } });
    r = editor.compile();
    expect(r.ok).toBe(true);
    expect(r.parsed!.constsU64).toEqual([9000000000000n]);
    editor.updateNode(cmp, { config: { rhsValue: 'abc' } });
    r = editor.compile();
    expect(r.ok).toBe(false);
    expect(r.errors[0]!.nodeId).toBe(cmp);
    const k = editor.addNode('const', 0, 0, { valueType: 'i64', value: '7' });
    editor.connect(k, 'out', cmp, 'b');
    r = editor.compile();
    expect(r.ok).toBe(true);
    expect(r.disassembly).toContain(', 7');
  });
});

describe('starter examples', () => {
  it('are small, readable and correct', () => {
    const sol = build('starter-sol-transfer');
    expect(sol.nodes).toHaveLength(3);
    const top = build('starter-top-up');
    expect(top.nodes.length).toBeLessThanOrEqual(7);
    expect(top.nodes.find((n) => n.kind === 'const')).toMatchObject({ label: 'Target Balance', config: { displayValue: '0.5 SOL', value: '500000000' } });
    expect(top.nodes.find((n) => n.kind === 'ifElse')!.label).toBe('If balance < 0.5 SOL');
    expect(compile('starter-top-up').disassembly).toContain('ACCOUNT_LAMPORTS');
    const checked = compile('starter-checked-transfer');
    expect(checked.disassembly).toContain('SIGNED_DELTA_U64_I64');
    const batch = build('starter-batch-payout');
    expect(batch.nodes.map((n) => n.kind).sort()).toEqual(['entry', 'forEach', 'invokeCpi', 'loadInput']);
    for (const id of ['starter-sol-transfer', 'starter-top-up', 'starter-batch-payout']) {
      const r = compile(id);
      expect(r.bytes!.length, id).toBeLessThanOrEqual(250);
      expect(generateBallistaSdkCode(build(id), r), id).toContain('buildRunInlineInstruction');
      expect(verifyProgram(r.bytes!).ok).toBe(true);
    }
  });
});

describe('StudioEditor.addNode smart defaults', () => {
  it('fills references from the current graph so new blocks are never stuck on "choose …"', () => {
    const editor = new StudioEditor(build('signed-quote-rfq'));
    expect(editor.node(editor.addNode('loadInput', 0, 0))!.config.input).toBe('amount');
    expect(editor.node(editor.addNode('ixIntrospect', 0, 0))!.config.sysvar).toBe('instructionsSysvar');
    expect(editor.node(editor.addNode('invokeCpi', 0, 0))!.config.program).toBe('tokenProgram');
    const read = editor.node(editor.addNode('readAccount', 0, 0))!.config.account;
    expect(editor.graph.accounts.find((a) => a.name === read)!.executable).toBe(false);
    const assign = editor.node(editor.addNode('assign', 0, 0))!;
    expect(editor.node(assign.config.variable!)!.kind).toBe('let');
    const sweep = new StudioEditor(build('token-sweep-swap'));
    const guard = sweep.node(sweep.addNode('guardSignerGroup', 0, 0))!;
    expect(guard.config).toMatchObject({ group: 'routeAccounts', signer: 'owner' });
    // Explicit config always wins; an empty graph leaves fields empty (the inspector offers "+ Add").
    expect(sweep.node(sweep.addNode('loadInput', 0, 0, { input: 'routeArgs' }))!.config.input).toBe('routeArgs');
    const empty = new StudioEditor(emptyGraph());
    expect(empty.node(empty.addNode('loadInput', 0, 0))!.config.input ?? '').toBe('');
  });
});
