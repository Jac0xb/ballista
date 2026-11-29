import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

import { CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_PINNED, CAP_IMMUTABLE, CAP_SAFETY_MASK, CAP_STRICT_READONLY_COMPLETE, SINGLE_TX_CREATE_BYTES } from '../src/bvm2/constants.js';
import { compareBytes, concatBytes, hexEncode, sha256 } from '../src/bvm2/crypto.js';
import { verifyProgram } from '../src/bvm2/verify.js';
import { generateBallistaSdkCode } from '../src/graph/codegen.js';
import { compileGraphToBvm2 } from '../src/graph/compiler.js';
import { decompileBvm2ToGraph } from '../src/graph/decompiler.js';
import { explainTemplate, formatReportMarkdown } from '../src/nl/explain.js';
import { buildMerkleExample, DEFAULT_TEMPLATE_ID, LIBRARY_SECTIONS, libraryTemplate, MERKLE_EXAMPLE_MEMBERS, merkleAllowlistLeaf, TEMPLATE_LIBRARY } from '../src/templates/library.js';

const esbuild = new URL('../../node_modules/.pnpm/esbuild@0.28.2/node_modules/esbuild/bin/esbuild', import.meta.url).pathname;
const sdkEntry = new URL('../../clients/js/src/index.ts', import.meta.url).pathname;
const tscBin = new URL('../../clients/js/node_modules/.bin/tsc', import.meta.url).pathname;
const sdkTypes = new URL('../../clients/js/node_modules/@types', import.meta.url).pathname;
const studioRoot = new URL('..', import.meta.url).pathname;

const SAFE_IDS = TEMPLATE_LIBRARY.filter((t) => t.badge !== 'RED FLAG').map((t) => t.id);
const compiled = new Map(TEMPLATE_LIBRARY.map((t) => [t.id, { graph: t.build(), result: compileGraphToBvm2(t.build()) }] as const));

describe('library templates compile & verify', () => {
  it('ships the 16 templates in four sections, defaulting to the top-up starter', () => {
    expect(TEMPLATE_LIBRARY.map((t) => t.id)).toEqual([
      'starter-sol-transfer',
      'starter-top-up',
      'starter-checked-transfer',
      'starter-batch-payout',
      'merkle-allowlist-inline',
      'squads-guarded-swap',
      'vault-ai-payment-agent',
      'vault-deferred-squads-swap',
      'vault-pyth-stop-loss-intent',
      'jupiter-oracle-swap',
      'jupiter-kamino-deposit',
      'orca-compound-fees',
      'signed-quote-rfq',
      'token-sweep-swap',
      'pump-fun-buy-basket',
      'unsafe-red-flag-demo',
    ]);
    expect(LIBRARY_SECTIONS).toEqual(['Starter Examples', 'Policy Vaults & Intents', 'Advanced DeFi', 'Security Demo']);
    expect(TEMPLATE_LIBRARY.filter((t) => t.section === 'Starter Examples')).toHaveLength(6);
    expect(TEMPLATE_LIBRARY.filter((t) => t.section === 'Policy Vaults & Intents')).toHaveLength(3);
    expect(TEMPLATE_LIBRARY.filter((t) => t.section === 'Advanced DeFi')).toHaveLength(6);
    expect(TEMPLATE_LIBRARY.filter((t) => t.section === 'Security Demo').map((t) => t.id)).toEqual(['unsafe-red-flag-demo']);
    expect(DEFAULT_TEMPLATE_ID).toBe('starter-top-up');
    expect(libraryTemplate(DEFAULT_TEMPLATE_ID)).toBeDefined();
    expect(TEMPLATE_LIBRARY.find((t) => t.id === 'squads-guarded-swap')!.badge).toBe('TRAILER');
    expect(TEMPLATE_LIBRARY.find((t) => t.id === 'merkle-allowlist-inline')!.badge).toBe('INLINE');
    expect(TEMPLATE_LIBRARY.find((t) => t.id === 'vault-ai-payment-agent')!.badge).toBe('VAULT');
    expect(TEMPLATE_LIBRARY.find((t) => t.id === 'unsafe-red-flag-demo')!.badge).toBe('RED FLAG');
  });

  for (const t of TEMPLATE_LIBRARY) {
    it(`${t.id}: compiles to valid BVM2 that passes the verifier`, () => {
      const { result } = compiled.get(t.id)!;
      expect(result.errors).toEqual([]);
      expect(result.ok).toBe(true);
      const v = verifyProgram(result.bytes!, { templateFlags: result.templateFlags });
      expect(v.ok).toBe(true);
      expect(v.manifest).toEqual(result.manifest);
      expect(result.bytes!.length).toBeLessThanOrEqual(SINGLE_TX_CREATE_BYTES);
      expect(result.headerBytes!.length).toBe(128);
      expect(hexEncode(result.headerBytes!.subarray(48, 80))).toBe(hexEncode(sha256(result.bytes!)));
      expect(result.disassembly).toContain('CODE:');
      // Every compiled instruction maps back to a canvas node.
      for (const inst of result.parsed!.instructions) expect(result.pcNodeMap[inst.pc]).toBeDefined();
    });
  }

  it('reports the byte size of every template', () => {
    const sizes = Object.fromEntries(TEMPLATE_LIBRARY.map((t) => [t.id, compiled.get(t.id)!.result.bytes!.length]));
    console.log('Template sizes (bytes):', sizes);
    expect(sizes['merkle-allowlist-inline']).toBeLessThanOrEqual(250);
    expect(sizes['unsafe-red-flag-demo']).toBeLessThanOrEqual(250);
    expect(sizes['starter-sol-transfer']).toBeLessThanOrEqual(250);
    expect(sizes['starter-top-up']).toBeLessThanOrEqual(250);
  });
});

describe('4-way round trip: graph → BVM2 → graph → BVM2', () => {
  let identical = 0;
  for (const t of TEMPLATE_LIBRARY) {
    it(`${t.id}: decompiles and recompiles to verified, capability-identical bytecode (fixpoint)`, () => {
      const { result } = compiled.get(t.id)!;
      const g1 = decompileBvm2ToGraph(result.bytes!, { immutable: t.id !== 'unsafe-red-flag-demo' });
      const r1 = compileGraphToBvm2(g1);
      expect(r1.errors).toEqual([]);
      expect(r1.ok).toBe(true);
      expect(r1.manifest!.capFlags).toBe(result.manifest!.capFlags);
      expect(r1.manifest!.maxExpandedCpis).toBe(result.manifest!.maxExpandedCpis);
      expect(hexEncode(r1.manifest!.calleeSetHash)).toBe(hexEncode(result.manifest!.calleeSetHash));
      expect(Math.abs(r1.bytes!.length - result.bytes!.length)).toBeLessThanOrEqual(16);
      if (hexEncode(r1.bytes!) === hexEncode(result.bytes!)) identical += 1;
      // Second trip is an exact fixpoint.
      const r2 = compileGraphToBvm2(decompileBvm2ToGraph(r1.bytes!, { immutable: t.id !== 'unsafe-red-flag-demo' }));
      expect(hexEncode(r2.bytes!)).toBe(hexEncode(r1.bytes!));
      // Accounts keep their constraints.
      expect(g1.accounts.length).toBe(compiled.get(t.id)!.graph.accounts.length);
    });
  }
  it('most templates round-trip byte-identically', () => {
    expect(identical).toBeGreaterThanOrEqual(7);
  });

  it('decompiles a full 128-byte TemplateAccount and honors its immutability flag + trailer', () => {
    const { result } = compiled.get('squads-guarded-swap')!;
    const account = concatBytes([result.headerBytes!, result.bytes!]);
    const g = decompileBvm2ToGraph(account, { trailer: result.trailerBytes });
    expect(g.meta.immutable).toBe(true);
    expect(g.postConditions.map((p) => p.kind)).toEqual(['tokenMaxDebit', 'tokenMinDelta', 'tokenAuthorityUnchanged']);
    expect(g.accounts.map((a) => a.name)).toContain('jupiter');
    const r = compileGraphToBvm2(g);
    expect(r.ok).toBe(true);
    expect(hexEncode(r.trailerBytes!)).toBe(hexEncode(result.trailerBytes!));
    expect(r.manifest!.capFlags & CAP_IMMUTABLE).toBeTruthy();
  });

  it('names decompiled accounts from known program IDs and Anchor discriminators', () => {
    const names = decompileBvm2ToGraph(compiled.get('jupiter-oracle-swap')!.result.bytes!).accounts.map((a) => a.name);
    expect(names).toEqual(expect.arrayContaining(['jupiter', 'tokenProgram', 'priceUpdate', 'signer']));
    const pump = decompileBvm2ToGraph(compiled.get('pump-fun-buy-basket')!.result.bytes!);
    expect(pump.accounts.map((a) => a.name)).toEqual(expect.arrayContaining(['pumpProgram', 'systemProgram', 'rowBondingCurve']));
    expect(pump.nodes.some((n) => n.kind === 'forEach')).toBe(true);
    expect(pump.nodes.some((n) => n.kind === 'breakIf')).toBe(true);
    expect(pump.nodes.some((n) => n.kind === 'assign')).toBe(true);
    const sweep = decompileBvm2ToGraph(compiled.get('token-sweep-swap')!.result.bytes!);
    expect(sweep.nodes.find((n) => n.kind === 'invokeCpi' && n.config.instruction === 'route')).toBeDefined();
    expect(sweep.nodes.some((n) => n.kind === 'guardSignerGroup')).toBe(true);
  });
});

describe('TypeScript SDK code generation', () => {
  for (const t of TEMPLATE_LIBRARY) {
    it(`${t.id}: emits idiomatic, syntactically valid @jac0xb/ballista code`, () => {
      const { graph, result } = compiled.get(t.id)!;
      const code = generateBallistaSdkCode(graph, result);
      expect(code).toContain("from '@jac0xb/ballista'");
      expect(code).toContain('defineTemplate({');
      expect(code).toContain('compileTemplate(');
      expect(code).toContain(`hex('${result.payloadHashHex}')`);
      expect(code).toMatch(t.badge === 'VAULT' ? /buildRunAsGrantInstruction/ : result.bytes!.length <= 250 ? /buildRunInlineInstruction/ : /buildRunCheckedInstruction/);
      if (graph.postConditions.length) expect(code).toContain('postConditions.tokenMaxDebit(');
      // esbuild parses and strips the TypeScript without errors.
      const js = execFileSync(esbuild, ['--loader=ts', '--format=cjs', '--log-level=error'], { input: code, encoding: 'utf8' });
      expect(js.length).toBeGreaterThan(100);
    });
  }

  it('generated code for all 16 templates passes strict tsc --noEmit against the real SDK sources', () => {
    const dir = `${studioRoot}.sdk-typecheck-${Date.now().toString(36)}`;
    mkdirSync(dir, { recursive: true });
    try {
      for (const t of TEMPLATE_LIBRARY) {
        const { graph, result } = compiled.get(t.id)!;
        writeFileSync(`${dir}/${t.id}.ts`, generateBallistaSdkCode(graph, result));
      }
      writeFileSync(
        `${dir}/tsconfig.json`,
        JSON.stringify({
          compilerOptions: {
            lib: ['ES2024', 'ESNext.Disposable', 'DOM'],
            module: 'NodeNext',
            moduleResolution: 'NodeNext',
            target: 'ES2024',
            noEmit: true,
            strict: true,
            noUncheckedIndexedAccess: true,
            skipLibCheck: true,
            types: ['node'],
            typeRoots: [sdkTypes],
            paths: { '@jac0xb/ballista': [sdkEntry] },
          },
          include: ['*.ts'],
        }),
      );
      let output = '';
      try {
        output = execFileSync(tscBin, ['--noEmit', '-p', `${dir}/tsconfig.json`], { encoding: 'utf8' });
      } catch (e) {
        output = String((e as { stdout?: string }).stdout ?? e);
      }
      expect(output.trim()).toBe('');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 120_000);

  it('generated code compiles with the real SDK to verified, capability-equivalent bytecode', async () => {
    const sdk = (await import(/* @vite-ignore */ sdkEntry)) as { compileTemplate: (t: unknown, opts?: { templateFlags?: number }) => { bytes: Uint8Array } };
    for (const t of TEMPLATE_LIBRARY) {
      const { graph, result } = compiled.get(t.id)!;
      const code = generateBallistaSdkCode(graph, result);
      const js = execFileSync(esbuild, ['--loader=ts', '--format=cjs', '--log-level=error'], { input: code.slice(0, code.indexOf('export const compiled')), encoding: 'utf8' });
      const mod = { exports: {} as Record<string, unknown> };
      new Function('require', 'module', 'exports', js)(() => sdk, mod, mod.exports);
      const sdkBytes = sdk.compileTemplate(Object.values(mod.exports)[0], { templateFlags: result.templateFlags }).bytes;
      const v = verifyProgram(sdkBytes, { templateFlags: result.templateFlags });
      expect(v.ok, t.id).toBe(true);
      expect(v.manifest!.capFlags, t.id).toBe(result.manifest!.capFlags);
    }
  });
});

describe('natural-language signing reports', () => {
  const reports = new Map(TEMPLATE_LIBRARY.map((t) => [t.id, explainTemplate(compiled.get(t.id)!.graph)] as const));

  it('all 15 official templates are Squads v4 READY with zero CRITICAL / HIGH / MEDIUM warnings', () => {
    expect(SAFE_IDS).toHaveLength(15);
    for (const id of SAFE_IDS) {
      const r = reports.get(id)!;
      expect(r.ok, id).toBe(true);
      expect(r.squads.status, id).toBe('READY');
      expect(r.counts.critical, id).toBe(0);
      expect(r.counts.high, id).toBe(0);
      expect(r.counts.medium, id).toBe(0);
      expect(r.warnings.filter((w) => w.severity !== 'INFO'), id).toEqual([]);
    }
  });

  it('every official template is immutable, strict read-only complete, fully pinned and group-guarded', () => {
    for (const id of SAFE_IDS) {
      const { graph, result } = compiled.get(id)!;
      const caps = result.manifest!.capFlags;
      expect(graph.meta.immutable, id).toBe(true);
      expect(caps & CAP_STRICT_READONLY_COMPLETE, id).toBeTruthy();
      expect(caps & CAP_ALL_PROGRAMS_PINNED, id).toBeTruthy();
      expect(caps & CAP_ALL_READS_PINNED, id).toBeTruthy();
      expect(result.verify!.findings.unscannedInvokePcs, id).toEqual([]);
      expect(result.verify!.findings.unpinnedReadPcs, id).toEqual([]);
      // Every non-writable declared account is strict read-only.
      for (const a of graph.accounts) if (!a.writable && !a.dynamicWritable) expect(a.strictReadonly, `${id}.${a.name}`).toBe(true);
    }
    for (const id of ['starter-sol-transfer', 'starter-top-up', 'starter-batch-payout', 'merkle-allowlist-inline']) {
      expect(compiled.get(id)!.result.bytes!.length, id).toBeLessThanOrEqual(250);
      expect(reports.get(id)!.executionMode, id).toBe('inline');
    }
  });

  it('the clock-cloaked unsafe demo lights up every CRITICAL red flag mapped to canvas nodes', () => {
    const r = reports.get('unsafe-red-flag-demo')!;
    const graph = compiled.get('unsafe-red-flag-demo')!.graph;
    const critical = r.warnings.filter((w) => w.severity === 'CRITICAL').map((w) => w.title);
    expect(critical).toEqual(expect.arrayContaining(['Unpinned program', 'Clock-dependent branch', 'Unscanned account group']));
    expect(r.counts.critical).toBe(4);
    expect(r.counts.high).toBe(1);
    expect(critical.some((t) => /reentry/i.test(t))).toBe(true);
    expect(r.warnings.find((w) => w.severity === 'HIGH')?.title).toMatch(/Unpinned/);
    expect(r.warnings.some((w) => w.severity === 'MEDIUM' && /closable/i.test(w.title))).toBe(true);
    expect(r.squads.status).toBe('UNSAFE');
    expect(r.executiveSummary).toMatch(/do not sign/);
    const ids = new Set(graph.nodes.map((n) => n.id));
    for (const w of r.warnings.filter((x) => x.severity === 'CRITICAL' && x.id !== 'self-reentry')) {
      expect(w.nodeIds?.length, w.title).toBeGreaterThan(0);
      for (const n of w.nodeIds!) expect(ids.has(n)).toBe(true);
    }
    const clockNode = graph.nodes.find((n) => n.kind === 'ifElse')!;
    expect(r.warnings.find((w) => w.id === 'clock-branch')!.nodeIds).toContain(clockNode.id);
    expect(r.scorecard.find((c) => c.id === 'program-pinning')!.status).toBe('fail');
  });

  it('resolves known programs, Anchor instructions and protocol fields into English', () => {
    const oracle = reports.get('jupiter-oracle-swap')!;
    expect(oracle.pinnedPrograms.map((p) => p.name)).toEqual(['Jupiter Aggregator v6']);
    expect(oracle.accounts.find((a) => a.name === 'priceUpdate')!.knownAs).toBe('Pyth PriceUpdateV2');
    const md = formatReportMarkdown(oracle);
    expect(md).toContain('`route`');
    expect(md).toMatch(/publish time/);
    expect(md).toContain('## Trust & Capability Scorecard');
    const walk = JSON.stringify(reports.get('orca-compound-fees')!.walkthrough);
    expect(walk).toContain('collect_fees');
    expect(walk).toContain('increase_liquidity');
    expect(JSON.stringify(reports.get('pump-fun-buy-basket')!.walkthrough)).toContain('`buy`');
    expect(JSON.stringify(reports.get('jupiter-kamino-deposit')!.walkthrough)).toContain('deposit_reserve_liquidity');
    expect(JSON.stringify(reports.get('signed-quote-rfq')!.walkthrough)).toContain('Ed25519');
    expect(JSON.stringify(reports.get('token-sweep-swap')!.walkthrough)).toContain('the running value `total`');
  });

  it('Squads envelope is READY with the exact RunChecked mask, payload hash and 3 explained post-conditions', () => {
    const r = reports.get('squads-guarded-swap')!;
    const { result } = compiled.get('squads-guarded-swap')!;
    expect(r.squads.status).toBe('READY');
    expect(r.squads.requiredCapFlags).toBe((result.manifest!.capFlags & CAP_SAFETY_MASK) >>> 0);
    expect(r.squads.payloadHashHex).toBe(result.payloadHashHex);
    expect(r.postConditions.map((p) => p.wireKind)).toEqual(['PC_TOKEN_MAX_DEBIT', 'PC_TOKEN_MIN_DELTA', 'PC_TOKEN_AUTHORITY_UNCHANGED']);
    expect(r.trailerBytes).toBe(1 + 10 + 10 + 2);
    expect(r.postConditions[0]!.text).toContain('25,000,000,000');
    expect(r.walkthrough.some((s) => s.kind === 'trailer')).toBe(true);
  });

  it('reports execution modes and sizes', () => {
    expect(reports.get('unsafe-red-flag-demo')!.executionMode).toBe('inline');
    expect(reports.get('merkle-allowlist-inline')!.executionMode).toBe('inline');
    expect(reports.get('jupiter-oracle-swap')!.scorecard.find((c) => c.id === 'slots')!.detail).toBe('2 declared writable slots across fixed accounts (no batch rows).');
    expect(reports.get('token-sweep-swap')!.scorecard.find((c) => c.id === 'slots')!.detail).toMatch(/up to 8 batch iterations/);
    expect(reports.get('signed-quote-rfq')!.executionMode).toBe('single-tx');
    const cu = reports.get('token-sweep-swap')!.scorecard.find((c) => c.id === 'cu')!;
    expect(cu.value).toMatch(/\/ 400,000 CU/);
  });

  it('explains raw bytecode (hex string) without a graph', () => {
    const hex = hexEncode(compiled.get('merkle-allowlist-inline')!.result.bytes!);
    const r = explainTemplate(hex);
    expect(r.ok).toBe(true);
    expect(r.pinnedPrograms.map((p) => p.name)).toEqual(['System Program']);
    expect(JSON.stringify(r.walkthrough)).toContain('Merkle tree');
    expect(explainTemplate('zz-not-bytes').ok).toBe(false);
  });

  it('merkle-allowlist-inline is a genuine RunInline template gating a System Program transfer', () => {
    const { graph, result } = compiled.get('merkle-allowlist-inline')!;
    const r = reports.get('merkle-allowlist-inline')!;
    expect(result.bytes!.length).toBeLessThanOrEqual(250);
    expect(r.executionMode).toBe('inline');
    expect(r.counts.critical).toBe(0);
    expect(r.counts.high).toBe(0);
    expect(r.pinnedPrograms.map((p) => p.name)).toEqual(['System Program']);
    expect(JSON.stringify(r.walkthrough)).toContain('`transfer`');
    expect(result.disassembly).toContain('VERIFY_MERKLE(sorted)');
    // CPI data [tag, amount] is a prefix of the hashed [tag, amount, caller] run: 3 shared segments.
    expect(result.parsed!.segments).toHaveLength(3);
    const code = generateBallistaSdkCode(graph, result);
    expect(code).toContain('buildRunInlineInstruction');
    expect(code).not.toContain('buildRunCheckedInstruction');
  });

  it('the example Merkle proofs verify against the pinned root', () => {
    const { root, proofs } = buildMerkleExample();
    MERKLE_EXAMPLE_MEMBERS.forEach((m, i) => {
      let h = merkleAllowlistLeaf(m.caller, m.amount);
      const proof = proofs[i]!;
      for (let o = 0; o < proof.length; o += 32) {
        const sib = proof.subarray(o, o + 32);
        h = compareBytes(h, sib) <= 0 ? sha256(concatBytes([h, sib])) : sha256(concatBytes([sib, h]));
      }
      expect(hexEncode(h)).toBe(hexEncode(root));
    });
  });
});
