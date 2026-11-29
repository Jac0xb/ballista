import { describe, expect, it } from 'vitest';

import {
  CAP_IMMUTABLE,
  CAP_VAULT_ELIGIBLE,
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  EMPTY_BOUND_PARAMS_HASH,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  MAX_TEMPLATE_FEE_LAMPORTS,
} from '../src/bvm2/constants.js';
import { base64Encode, concatBytes, hexEncode, sha256, utf8Encode } from '../src/bvm2/crypto.js';
import { encodeFeeConfigAccount, encodeGrantAccount } from '../src/bvm2/wire.js';
import { decodePastedTemplate } from '../src/decode.js';
import { compileGraphToBvm2 } from '../src/graph/compiler.js';
import { autoLayout, computeStepNumbers, graphBounds, layoutHasNoOverlap } from '../src/graph/layout.js';
import { emptyGraph } from '../src/graph/types.js';
import { StudioEditor } from '../src/state/editor.js';
import { explainTemplate } from '../src/nl/explain.js';
import { libraryTemplate, TEMPLATE_LIBRARY } from '../src/templates/library.js';
import { checksSummary, partitionWalkthrough, partitionWarnings, reportMetaLine, reportVerdict } from '../src/ui/panels/report.js';
import { templateFromQuery, themeFromQuery, viewFromQuery } from '../src/ui/query.js';

function buildSimple(editor: StudioEditor) {
  editor.addAccount({ name: 'payer', signer: true, strictReadonly: true });
  editor.addInput({ name: 'amount', type: 'u64' });
  const req = editor.addNode('require', 300, 200);
  const cmp = editor.addNode('compare', 0, 200, { op: 'lte' });
  const amount = editor.addNode('loadInput', -300, 160, { input: 'amount' });
  const cap = editor.addNode('const', -300, 260, { valueType: 'u64', value: '1000' });
  expect(editor.connect('entry', 'next', req, 'in').ok).toBe(true);
  expect(editor.connect(cmp, 'out', req, 'cond').ok).toBe(true);
  expect(editor.connect(amount, 'out', cmp, 'a').ok).toBe(true);
  expect(editor.connect(cap, 'out', cmp, 'b').ok).toBe(true);
  return { req, cmp, amount, cap };
}

describe('StudioEditor state management', () => {
  it('builds a graph from scratch that compiles and verifies', () => {
    const editor = new StudioEditor(emptyGraph('Scratch'));
    buildSimple(editor);
    const r = editor.compile();
    expect(r.errors).toEqual([]);
    expect(r.ok).toBe(true);
    expect(r.disassembly).toContain('CMP_LTE_U64');
    expect(editor.compile()).toBe(r); // memoized by graph version
    expect(editor.report().ok).toBe(true);
  });

  it('undo / redo walks the full history and coalesces drags into one step', () => {
    const editor = new StudioEditor(emptyGraph());
    const id = editor.addNode('clock', 100, 100);
    expect(editor.graph.nodes).toHaveLength(2);
    editor.moveNode(id, 110, 100);
    editor.moveNode(id, 150, 120);
    editor.moveNode(id, 200, 140);
    editor.endCoalesce();
    expect(editor.node(id)).toMatchObject({ x: 200, y: 140 });
    expect(editor.undo()).toBe(true); // undoes the whole drag
    expect(editor.node(id)).toMatchObject({ x: 100, y: 100 });
    expect(editor.undo()).toBe(true); // undoes the add
    expect(editor.node(id)).toBeUndefined();
    expect(editor.canUndo).toBe(false);
    expect(editor.redo()).toBe(true);
    expect(editor.redo()).toBe(true);
    expect(editor.node(id)).toMatchObject({ x: 200, y: 140 });
    expect(editor.canRedo).toBe(false);
    editor.updateNode(id, { label: 'Tick' });
    expect(editor.canRedo).toBe(false);
    expect(editor.historyLabels.undo).toBe('Edit block');
  });

  it('validates connections (kinds, cycles) and replaces occupied single-use ports', () => {
    const editor = new StudioEditor(emptyGraph());
    const { req, cmp, amount, cap } = buildSimple(editor);
    expect(editor.connect(amount, 'out', req, 'in').ok).toBe(false); // data -> control
    expect(editor.connect('entry', 'next', cmp, 'a').ok).toBe(false); // control -> data
    expect(editor.connect(cmp, 'out', amount, 'in').ok).toBe(false); // data out -> control in
    expect(editor.connect(req, 'next', req, 'in').ok).toBe(false); // self
    const sum = editor.addNode('math', 0, 400, { op: 'add' });
    expect(editor.connect(sum, 'out', cmp, 'a').ok).toBe(true); // replaces amount -> cmp.a
    expect(editor.graph.edges.filter((e) => e.toNode === cmp && e.toPort === 'a')).toHaveLength(1);
    expect(editor.connect(cmp, 'out', sum, 'a').error).toMatch(/cycle/);
    const req2 = editor.addNode('require', 300, 400);
    expect(editor.connect(req, 'next', req2, 'in').ok).toBe(true);
    expect(editor.connect(req2, 'next', req, 'in').error).toMatch(/loop/);
    const edge = editor.graph.edges.find((e) => e.toNode === cmp && e.toPort === 'b')!;
    editor.deleteEdge(edge.id);
    expect(editor.graph.edges.some((e) => e.id === edge.id)).toBe(false);
    expect(editor.compile().ok).toBe(false);
    expect(editor.compile().errors.some((e) => e.nodeId === cmp)).toBe(true); // diagnostics point at the node
    void cap;
  });

  it('deleting a statement splices the chain; duplicate copies config and data inputs', () => {
    const editor = new StudioEditor(emptyGraph());
    const { req, cmp } = buildSimple(editor);
    const req2 = editor.addNode('require', 300, 400);
    editor.connect(req, 'next', req2, 'in');
    editor.connect(cmp, 'out', req2, 'cond');
    editor.deleteNodes([req]);
    expect(editor.graph.edges.some((e) => e.fromNode === 'entry' && e.toNode === req2)).toBe(true);
    expect(editor.compile().ok).toBe(true);
    const dup = editor.duplicateNode(cmp)!;
    expect(editor.node(dup)!.config.op).toBe('lte');
    expect(editor.graph.edges.filter((e) => e.toNode === dup)).toHaveLength(2);
    editor.deleteNodes(['entry']);
    expect(editor.node('entry')).toBeDefined(); // start block is protected
  });

  it('schema CRUD propagates renames and keeps the batch stride in sync', () => {
    const editor = new StudioEditor(TEMPLATE_LIBRARY.find((t) => t.id === 'token-sweep-swap')!.build());
    const owner = editor.graph.accounts.find((a) => a.name === 'owner')!;
    editor.updateAccount(owner.id, { name: 'wallet' });
    expect(editor.graph.nodes.some((n) => n.config.signer === 'wallet')).toBe(true);
    expect(editor.graph.nodes.some((n) => n.config.accounts?.some((a) => a.account === 'wallet'))).toBe(true);
    expect(editor.compile().ok).toBe(true);
    editor.updateAccount(owner.id, { writable: true });
    expect(editor.graph.accounts.find((a) => a.id === owner.id)).toMatchObject({ writable: true, strictReadonly: false });
    const rowId = editor.addAccount({ name: 'extraRow', kind: 'row', writable: true });
    expect(editor.graph.meta.batchStride).toBe(2);
    editor.removeAccount(rowId);
    expect(editor.graph.meta.batchStride).toBe(1);
    const inputId = editor.graph.inputs[0]!.id;
    editor.updateInput(inputId, { name: 'jupiterArgs' });
    expect(editor.graph.nodes.filter((n) => n.kind === 'loadInput').every((n) => n.config.input === 'jupiterArgs')).toBe(true);
    const groupId = editor.graph.accountGroups[0]!.id;
    editor.updateGroup(groupId, { name: 'routeExtras' });
    expect(editor.graph.nodes.some((n) => n.kind === 'invokeCpi' && n.config.group === 'routeExtras')).toBe(true);
    expect(editor.compile().ok).toBe(true);
  });

  it('auto-layout produces zero overlap for every library template', () => {
    for (const t of TEMPLATE_LIBRARY) {
      const g = autoLayout(t.build());
      expect(layoutHasNoOverlap(g), t.id).toBe(true);
      const entry = g.nodes.find((n) => n.kind === 'entry')!;
      const firstNext = g.edges.find((e) => e.fromNode === entry.id && e.fromPort === 'next')!;
      expect(g.nodes.find((n) => n.id === firstNext.toNode)!.y, t.id).toBeGreaterThan(entry.y);
    }
    const editor = new StudioEditor(TEMPLATE_LIBRARY[0]!.build());
    for (const n of editor.graph.nodes) editor.moveNode(n.id, 0, 0, false);
    expect(layoutHasNoOverlap(editor.graph)).toBe(false);
    editor.autoLayout();
    expect(layoutHasNoOverlap(editor.graph)).toBe(true);
  });

  it('trailer builder: add / edit / remove post-conditions updates trailer bytes and the NL report instantly', () => {
    const editor = new StudioEditor(TEMPLATE_LIBRARY.find((t) => t.id === 'jupiter-oracle-swap')!.build());
    expect(editor.compile().trailerBytes).toBeUndefined();
    // Guarded, pinned and immutable: READY without a trailer; post-conditions are an optional extra.
    expect(editor.report().squads.status).toBe('READY');
    expect(editor.report().counts.medium).toBe(0);
    const a = editor.addPostCondition('tokenMaxDebit', 'sourceAta');
    editor.updatePostCondition(a, { amount: '5000000' });
    const b = editor.addPostCondition('tokenMinDelta', 'destinationAta');
    editor.updatePostCondition(b, { amount: '1' });
    editor.addPostCondition('tokenAuthorityUnchanged', 'sourceAta');
    const c = editor.compile();
    expect(c.trailerBytes!.length).toBe(23);
    expect(c.trailerBytes![0]).toBe(3);
    expect(c.trailerBytes![1]).toBe(4); // PC_TOKEN_MAX_DEBIT
    expect(c.trailerBytes![2]).toBe(3); // sourceAta is fixed account #3
    const report = editor.report();
    expect(report.postConditions).toHaveLength(3);
    expect(report.postConditions[0]!.text).toContain('5,000,000');
    expect(report.squads.status).toBe('READY');
    const owner = editor.addPostCondition('accountOwnerIs', 'destinationAta');
    editor.updatePostCondition(owner, { owner: 'not-an-address' });
    expect(editor.compile().trailerError).toMatch(/not a valid address/);
    editor.removePostCondition(owner);
    expect(editor.compile().trailerError).toBeUndefined();
    expect(editor.compile().trailerBytes!.length).toBe(23);
  });

  it('accepts negative i64 minDelta post-conditions and explains the bounded decrease', () => {
    const editor = new StudioEditor(TEMPLATE_LIBRARY.find((t) => t.id === 'merkle-allowlist-inline')!.build());
    const sol = editor.addPostCondition('solMinDelta', 'caller');
    editor.updatePostCondition(sol, { amount: '-5000' });
    const tok = editor.addPostCondition('tokenMinDelta', 'recipient');
    editor.updatePostCondition(tok, { amount: '1' });
    const c = editor.compile();
    expect(c.ok).toBe(true);
    expect(c.trailerError).toBeUndefined();
    expect(c.postConditions![0]).toEqual({ kind: 'solMinDelta', account: 0, minDelta: -5000n });
    // i64 -5000 little-endian two's complement.
    expect([...c.trailerBytes!.subarray(1, 11)]).toEqual([1, 0, 0x78, 0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    const texts = editor.report().postConditions.map((p) => p.text);
    expect(texts[0]).toContain('may lose **at most 5,000 lamports**');
    expect(texts[1]).toContain('credited at least 1 base unit**'); // singular
    editor.updatePostCondition(tok, { amount: '-1' });
    expect(editor.report().postConditions[1]!.text).toContain('at most 1 base unit**');
  });

  it('never crashes on incomplete edits', () => {
    const editor = new StudioEditor(emptyGraph());
    for (const def of ['math', 'invokeCpi', 'readAccount', 'ifElse', 'forEach', 'sha256', 'ixIntrospect', 'guardSignerGroup', 'assign', 'let'] as const) {
      const id = editor.addNode(def, 0, 0);
      editor.connect('entry', 'next', id, 'in');
      const r = editor.compile();
      expect(r.ok).toBe(false);
      expect(r.errors.length).toBeGreaterThan(0);
      expect(editor.report().ok).toBe(false);
    }
  });
});

describe('Paste & Decode', () => {
  const merkle = compileGraphToBvm2(TEMPLATE_LIBRARY.find((t) => t.id === 'merkle-allowlist-inline')!.build());
  const squads = compileGraphToBvm2(TEMPLATE_LIBRARY.find((t) => t.id === 'squads-guarded-swap')!.build());

  it('decodes hex and base64 BVM2 bytecode', () => {
    const hex = decodePastedTemplate(hexEncode(merkle.bytes!));
    expect(hex).toMatchObject({ ok: true, encoding: 'hex', payloadKind: 'program' });
    // Bare bytecode: identical manifest except CAP_IMMUTABLE & CAP_VAULT_ELIGIBLE, which require CreateTemplate immutability.
    expect(hex.manifest).toEqual({ ...merkle.manifest!, capFlags: (merkle.manifest!.capFlags & ~(CAP_IMMUTABLE | CAP_VAULT_ELIGIBLE)) >>> 0 });
    expect(hex.report!.mutability).toBe('unknown');
    expect(hex.disassembly).toContain('VERIFY_MERKLE(sorted)');
    expect(hex.report!.ok).toBe(true);
    const b64 = decodePastedTemplate(base64Encode(merkle.bytes!));
    expect(b64).toMatchObject({ ok: true, encoding: 'base64' });
    expect(b64.program).toEqual(merkle.bytes);
  });

  it('decodes a full 128-byte TemplateAccount with header fields and an attached trailer', () => {
    const account = concatBytes([squads.headerBytes!, squads.bytes!]);
    const r = decodePastedTemplate(`0x${hexEncode(account)}`, base64Encode(squads.trailerBytes!));
    expect(r.ok).toBe(true);
    expect(r.payloadKind).toBe('templateAccount');
    expect(r.header).toMatchObject({ discriminator: 1, version: 3, state: 1, flags: 1, payloadLen: squads.bytes!.length });
    expect(r.headerIssues).toEqual([]);
    expect(r.postConditions).toHaveLength(3);
    expect(r.report!.squads.status).toBe('READY');
    const graph = r.toGraph();
    const editor = new StudioEditor();
    editor.load(graph);
    expect(editor.graph.postConditions).toHaveLength(3);
    expect(editor.compile().ok).toBe(true);
    expect(editor.compile().manifest!.capFlags).toBe(squads.manifest!.capFlags);
  });

  it('reports invalid input, corrupted bytecode and bad trailers clearly', () => {
    expect(decodePastedTemplate('').ok).toBe(false);
    expect(decodePastedTemplate('hello world!').error).toMatch(/hex|base64/);
    const bad = merkle.bytes!.slice();
    bad[4] = 9;
    expect(decodePastedTemplate(hexEncode(bad)).error).toMatch(/UnsupportedVersion/);
    const r = decodePastedTemplate(hexEncode(merkle.bytes!), '00');
    expect(r.ok).toBe(true);
    expect(r.trailerError).toMatch(/count/);
    const forged = concatBytes([squads.headerBytes!, squads.bytes!]);
    forged[60] = forged[60]! ^ 0xff;
    expect(decodePastedTemplate(hexEncode(forged)).headerIssues).toContain('HashMismatch');
  });
});

describe('Squads readiness surfaced in the editor', () => {
  it('every official library template opens READY (0 critical / high / medium); the red-flag demo opens UNSAFE', () => {
    for (const t of TEMPLATE_LIBRARY) {
      const report = new StudioEditor(t.build()).report();
      if (t.badge === 'RED FLAG') {
        expect(report.squads.status, t.id).toBe('UNSAFE');
        expect(report.counts.critical, t.id).toBe(4);
      } else {
        expect(report.squads.status, t.id).toBe('READY');
        expect(report.counts, t.id).toMatchObject({ critical: 0, high: 0, medium: 0 });
      }
    }
    expect(explainTemplate(libraryTemplate('squads-guarded-swap')!.build()).squads.status).toBe('READY');
  });
});

describe('starter diagrams open crisp', () => {
  it('starter graphs are compact enough to fit an ~860 px canvas at ≥ 75% zoom', () => {
    const pad = 36;
    for (const id of ['starter-sol-transfer', 'starter-top-up', 'starter-checked-transfer', 'starter-batch-payout']) {
      const b = graphBounds(libraryTemplate(id)!.build());
      expect((860 - pad * 2) / (b.maxX - b.minX), id).toBeGreaterThanOrEqual(0.75);
    }
  });

  it('starter node titles are short enough to render without truncation', () => {
    for (const id of ['starter-sol-transfer', 'starter-top-up', 'starter-checked-transfer', 'starter-batch-payout', 'merkle-allowlist-inline']) {
      for (const n of libraryTemplate(id)!.build().nodes) expect(n.label.length, `${id}: ${n.label}`).toBeLessThanOrEqual(20);
    }
    expect(libraryTemplate('starter-top-up')!.build().nodes.find((n) => n.kind === 'invokeCpi')!.label).toBe('Transfer deficit');
  });
});

describe('deep-link query parameters', () => {
  it('?template=<id> selects a library template', () => {
    expect(templateFromQuery('?template=jupiter-oracle-swap')).toBe('jupiter-oracle-swap');
    expect(templateFromQuery('?theme=dark&template=unsafe-red-flag-demo')).toBe('unsafe-red-flag-demo');
    expect(templateFromQuery('?template=')).toBeUndefined();
    expect(templateFromQuery('')).toBeUndefined();
    for (const id of ['jupiter-oracle-swap', 'unsafe-red-flag-demo', 'squads-guarded-swap']) expect(libraryTemplate(templateFromQuery(`?template=${id}`)!)).toBeDefined();
  });

  it('?theme=light|dark overrides the saved theme; anything else is ignored', () => {
    expect(themeFromQuery('?theme=light')).toBe('light');
    expect(themeFromQuery('?theme=DARK')).toBe('dark');
    expect(themeFromQuery('?theme=sepia')).toBeUndefined();
    expect(themeFromQuery(new URLSearchParams('template=starter-top-up'))).toBeUndefined();
  });

  it('?view=flow|stack selects the editor view mode', () => {
    expect(viewFromQuery('?view=flow')).toBe('flow');
    expect(viewFromQuery('?view=STACK')).toBe('stack');
    expect(viewFromQuery('?view=grid')).toBeUndefined();
  });
});

describe('Phase 2 editor state, Stack View helpers & GrantAccount decode', () => {
  it('enforces vaultSigner mutual exclusions with signer, executable, and row accounts', () => {
    const editor = new StudioEditor(emptyGraph());
    const id = editor.addAccount({ name: 'vault', signer: true });
    editor.updateAccount(id, { vaultSigner: true });
    expect(editor.graph.accounts.find((a) => a.id === id)).toMatchObject({ vaultSigner: true, signer: false, executable: false, kind: 'fixed' });
    editor.updateAccount(id, { executable: true });
    expect(editor.graph.accounts.find((a) => a.id === id)).toMatchObject({ vaultSigner: false, executable: true });
  });

  it('Stack View chain helpers insert, reorder, duplicate-in-chain and compute step numbers', () => {
    const editor = new StudioEditor(emptyGraph());
    const s1 = editor.insertNodeInChain('emit', 'entry', 'next')!;
    const s2 = editor.insertNodeInChain('require', s1, 'next')!;
    expect(computeStepNumbers(editor.graph).get(s1)).toBe('1');
    expect(computeStepNumbers(editor.graph).get(s2)).toBe('2');
    expect(editor.moveNodeInChain(s2, -1)).toBe(true);
    expect(computeStepNumbers(editor.graph).get(s2)).toBe('1');
    expect(computeStepNumbers(editor.graph).get(s1)).toBe('2');
    const dup = editor.duplicateNodeInChain(s2)!;
    expect(computeStepNumbers(editor.graph).get(dup)).toBe('2');
    expect(computeStepNumbers(editor.graph).get(s1)).toBe('3');
  });

  it('decodes Phase 2 GrantAccount hex & base64 in Paste & Decode', () => {
    const grantBytes = encodeGrantAccount(
      {
        owner: new Uint8Array(32).fill(1),
        policyTemplate: new Uint8Array(32).fill(2),
        templatePayloadHash: sha256(utf8Encode('policy')),
        delegate: new Uint8Array(32),
        boundParamsHash: EMPTY_BOUND_PARAMS_HASH,
        salt: 0,
        grantId: 1,
        bump: 254,
        vaultBump: 253,
        flags: GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        stateLen: 16,
        runsUsed: 0,
        maxRuns: 1,
        expiryTs: 0n,
        readySlot: 100n,
      },
      new Uint8Array(16),
    );
    const r = decodePastedTemplate(hexEncode(grantBytes));
    expect(r.ok).toBe(true);
    expect(r.payloadKind).toBe('grantAccount');
    expect(r.grantAccount!.header).toMatchObject({ grantId: 1, maxRuns: 1, stateLen: 16 });
    expect(r.grantAccount!.issues).toEqual([]);
    const b64 = decodePastedTemplate(base64Encode(grantBytes));
    expect(b64.ok).toBe(true);
    expect(b64.payloadKind).toBe('grantAccount');
  });

  it('decodes FeeConfig hex & base64 (mutable, frozen, and invalid cap) in Paste & Decode', () => {
    const authority = new Uint8Array(32).fill(3);
    const treasury = new Uint8Array(32).fill(4);
    const feeBytes = encodeFeeConfigAccount({
      bump: 254,
      authority,
      treasury,
      templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
      grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
    });
    const r = decodePastedTemplate(hexEncode(feeBytes));
    expect(r.ok).toBe(true);
    expect(r.payloadKind).toBe('feeConfig');
    expect(r.feeConfig!.frozen).toBe(false);
    expect(r.feeConfig!.issues).toEqual([]);
    expect(r.feeConfig!.header).toMatchObject({
      bump: 254,
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });
    expect(() => r.toGraph()).toThrow(/FeeConfig/);

    const frozenB64 = decodePastedTemplate(
      base64Encode(encodeFeeConfigAccount({ bump: 253, authority: new Uint8Array(32), treasury })),
    );
    expect(frozenB64.ok).toBe(true);
    expect(frozenB64.payloadKind).toBe('feeConfig');
    expect(frozenB64.feeConfig!.frozen).toBe(true);

    const overCap = decodePastedTemplate(
      hexEncode(
        encodeFeeConfigAccount({
          authority,
          treasury,
          templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS + 1n,
        }),
      ),
    );
    expect(overCap.ok).toBe(false);
    expect(overCap.payloadKind).toBe('feeConfig');
    expect(overCap.feeConfig!.issues).toContain('TemplateFeeExceedsCap(100000001 > 100000000)');
  });
});

describe('Signing report progressive-disclosure helpers', () => {
  it('computes calm verdict pills and compact single-line meta for clean, vault, bare, and unsafe templates', () => {
    const topUp = explainTemplate(libraryTemplate('starter-top-up')!.build());
    expect(reportVerdict(topUp)).toMatchObject({ label: 'READY', tone: 'ready' });
    expect(reportMetaLine(topUp).text).toBe('200 B · RunInline · max 2,440 CU · System Program');

    const vaultSwap = explainTemplate(libraryTemplate('vault-deferred-squads-swap')!.build());
    expect(reportVerdict(vaultSwap)).toMatchObject({ label: 'VAULT ELIGIBLE', tone: 'vault' });
    expect(reportMetaLine(vaultSwap).text).toContain('Jupiter v6');

    const unsafe = explainTemplate(libraryTemplate('unsafe-red-flag-demo')!.build());
    expect(reportVerdict(unsafe)).toMatchObject({ label: 'UNSAFE', tone: 'unsafe' });
    expect(reportMetaLine(unsafe).text).toContain('1 unpinned');
    expect(reportMetaLine(unsafe).text).toContain('Closable');

    const bareHex = hexEncode(compileGraphToBvm2(libraryTemplate('starter-top-up')!.build()).bytes!);
    const bare = explainTemplate(bareHex);
    expect(reportVerdict(bare)).toMatchObject({ label: 'CAUTION', tone: 'caution' });
    expect(reportMetaLine(bare).text).toContain('Bare bytecode');
  });

  it('separates real warnings from INFO notes and auto-expands checks ONLY on critical/high issues', () => {
    const topUp = explainTemplate(libraryTemplate('starter-top-up')!.build());
    const topUpWarn = partitionWarnings(topUp.warnings);
    expect(topUpWarn.actionable).toEqual([]);
    expect(topUpWarn.info.length).toBeGreaterThan(0);
    expect(topUpWarn.hasHighRisk).toBe(false);
    expect(checksSummary(topUp)).toEqual({ text: `${topUp.scorecard.length}/${topUp.scorecard.length} passed`, tone: 'ok', defaultOpen: false });

    const vaultSwap = explainTemplate(libraryTemplate('vault-deferred-squads-swap')!.build());
    expect(partitionWarnings(vaultSwap.warnings).actionable).toEqual([]);
    expect(checksSummary(vaultSwap)).toMatchObject({ tone: 'ok', defaultOpen: false });

    const unsafe = explainTemplate(libraryTemplate('unsafe-red-flag-demo')!.build());
    const unsafeWarn = partitionWarnings(unsafe.warnings);
    expect(unsafeWarn.actionable.length).toBeGreaterThanOrEqual(5);
    expect(unsafeWarn.hasHighRisk).toBe(true);
    expect(checksSummary(unsafe)).toMatchObject({ tone: 'bad', defaultOpen: true });
  });

  it('moves Accounts & Inputs out of execution steps and renumbers steps cleanly from 1', () => {
    const squads = explainTemplate(libraryTemplate('squads-guarded-swap')!.build());
    const { executionSteps, inputItems } = partitionWalkthrough(squads.walkthrough, { compactTrailer: true });
    expect(inputItems.length).toBeGreaterThan(0);
    expect(executionSteps.some((s) => s.kind === 'setup' || s.kind === 'input')).toBe(false);
    expect(executionSteps[0]!.number).toBe('1');
    const last = executionSteps[executionSteps.length - 1]!;
    expect(last.kind).toBe('trailer');
    expect(last.children).toBeUndefined();
    // Original report walkthrough remains intact for Markdown export & tests.
    expect(squads.walkthrough[0]!.kind).toBe('setup');
  });
});
