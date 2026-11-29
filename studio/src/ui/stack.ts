/**
 * Structured Block Stack View (Scratch / Apple-Shortcuts style, wire-free vertical flow).
 *
 * Reads and edits the exact same `StudioGraph` as `FlowCanvas`: every step card shows its
 * execution number (`1`, `2`, `2a`, ...), human sentence with color-coded inline reporter pills
 * (clicking any pill inspects that producer block), indented `THEN` / `ELSE` / `LOOP` rails,
 * hover reorder/duplicate/delete buttons, and drag-and-drop insertion bars from the left palette
 * or between steps.
 */

import { computeStepNumbers } from '../graph/layout.js';
import { type CompareOp, defaultNodeLabel, type MathOp, type NodeKind, type StudioGraph, type StudioNode, VALUE_KINDS } from '../graph/types.js';
import { indexGraph, type GraphIndex } from '../graph/util.js';
import type { StudioEditor } from '../state/editor.js';
import { BLOCK_MIME } from './canvas.js';
import type { Derived } from './context.js';
import { type Child, h, rafThrottle } from './dom.js';
import { icon, KIND_GLYPH } from './icons.js';
import { accountDisplay, COMPARE_OPS, formatValue, MATH_OPS, nodeSummary, buildSummaryCtx, type SummaryCtx } from './summary.js';

export const STEP_MIME = 'application/x-ballista-step';

type PillTone = 'acct' | 'input' | 'var' | 'const' | 'vault' | 'expr';

export class StackView {
  readonly root: HTMLElement;
  private scroller: HTMLElement;
  private derived: Derived | undefined;
  private cardById = new Map<string, HTMLElement>();
  private scheduleRender: () => void;

  constructor(private editor: StudioEditor) {
    this.scroller = h('div', { class: 'stack-scroller', dataset: { scrollKey: 'stack' } });
    this.root = h('div', { class: 'stack-view hidden' }, this.scroller);
    this.scheduleRender = rafThrottle(() => this.render());
    editor.subscribe((ev) => {
      if (ev.type === 'selection') this.syncSelection();
      else this.scheduleRender();
    });
  }

  setDerived(d: Derived): void {
    this.derived = d;
    this.scheduleRender();
  }

  setVisible(visible: boolean): void {
    this.root.classList.toggle('hidden', !visible);
    if (visible) this.render();
  }

  focusNodes(ids: string[], options: { select?: boolean } = {}): void {
    if (ids.length === 0) return;
    if (options.select !== false) this.editor.select(ids);
    const first = this.cardById.get(ids[0]!);
    if (first) {
      first.scrollIntoView({ block: 'center', behavior: 'smooth' });
      first.classList.remove('flash');
      void first.offsetWidth;
      first.classList.add('flash');
      setTimeout(() => first.classList.remove('flash'), 1400);
    }
  }

  private syncSelection(): void {
    const sel = new Set(this.editor.selection.nodeIds);
    for (const [id, el] of this.cardById) el.classList.toggle('selected', sel.has(id));
  }

  render(): void {
    const g = this.editor.graph;
    const idx = indexGraph(g);
    const sctx = buildSummaryCtx(g);
    const stepNums = computeStepNumbers(g);
    this.cardById.clear();

    const entry = g.nodes.find((n) => n.kind === 'entry');
    const visited = new Set<string>();
    const markExprTree = (id: string) => {
      if (visited.has(id)) return;
      visited.add(id);
      const ins = idx.dataIn.get(id);
      if (ins) for (const e of ins.values()) markExprTree(e.fromNode);
    };
    const markChain = (start: string | undefined) => {
      let cur = start;
      const seen = new Set<string>();
      while (cur && !seen.has(cur)) {
        seen.add(cur);
        markExprTree(cur);
        const outs = idx.controlOut.get(cur);
        if (outs) {
          for (const p of ['then', 'else', 'body']) markChain(outs.get(p)?.toNode);
          cur = outs.get('next')?.toNode;
        } else break;
      }
    };
    if (entry) {
      visited.add(entry.id);
      markChain(idx.controlOut.get(entry.id)?.get('next')?.toNode);
    }

    const sheet = h('div', { class: 'stack-sheet' });
    // Entry header card
    if (entry) {
      const entryEl = h(
        'div',
        {
          class: ['stack-entry', this.editor.selection.nodeIds.includes(entry.id) && 'selected'],
          onClick: () => this.editor.select([entry.id]),
        },
        h('span', { class: 'stack-entry-tag mono' }, 'WHEN RUN'),
        h('span', { class: 'stack-entry-title' }, g.meta.name || 'Untitled Template'),
        h('span', { class: 'stack-entry-meta mono' }, `${g.accounts.length} accts · ${g.inputs.length} inputs${g.meta.batchStride ? ` · batch ≤${g.meta.batchMaxIterations}` : ''}`),
      );
      this.cardById.set(entry.id, entryEl);
      sheet.append(entryEl);
      sheet.append(this.renderChain(entry.id, 'next', g, idx, sctx, stepNums, 'Drop a block from the left palette to add the first step'));
    }

    // Any detached / unattached nodes (rare, e.g. newly dropped value blocks on canvas)
    const unattached = g.nodes.filter((n) => !visited.has(n.id));
    if (unattached.length > 0) {
      const detList = h('div', { class: 'stack-detached-list' });
      for (const n of unattached) {
        const card = this.renderSimpleCard(n, g, idx, sctx, undefined);
        detList.append(card);
      }
      sheet.append(
        h(
          'section',
          { class: 'stack-detached' },
          h('div', { class: 'stack-detached-head mono' }, `UNATTACHED BLOCKS (${unattached.length})`),
          detList,
        ),
      );
    }

    this.scroller.replaceChildren(sheet);
  }

  private renderDropZone(parentId: string, parentPort: string, emptyPlaceholder?: string): HTMLElement {
    const zone = h(
      'div',
      { class: ['stack-drop', emptyPlaceholder && 'is-empty'], dataset: { parentId, parentPort } },
      emptyPlaceholder ? h('span', { class: 'stack-drop-hint' }, emptyPlaceholder) : h('span', { class: 'stack-drop-line' }),
    );
    zone.addEventListener('dragover', (e) => {
      const types = e.dataTransfer ? Array.from(e.dataTransfer.types) : [];
      if (types.includes(BLOCK_MIME) || types.includes(STEP_MIME)) {
        e.preventDefault();
        if (e.dataTransfer) e.dataTransfer.dropEffect = types.includes(STEP_MIME) ? 'move' : 'copy';
        zone.classList.add('active');
      }
    });
    zone.addEventListener('dragleave', () => zone.classList.remove('active'));
    zone.addEventListener('drop', (e) => {
      zone.classList.remove('active');
      const blockKind = e.dataTransfer?.getData(BLOCK_MIME);
      const stepId = e.dataTransfer?.getData(STEP_MIME);
      if (blockKind) {
        e.preventDefault();
        this.editor.insertNodeInChain(blockKind as NodeKind, parentId, parentPort);
      } else if (stepId) {
        e.preventDefault();
        this.editor.moveNodeToSlot(stepId, parentId, parentPort);
      }
    });
    return zone;
  }

  private renderChain(
    parentId: string,
    parentPort: string,
    g: StudioGraph,
    idx: GraphIndex,
    sctx: SummaryCtx,
    stepNums: Map<string, string>,
    emptyHint?: string,
  ): HTMLElement {
    const listEl = h('div', { class: 'stack-list' });
    let cur = idx.controlOut.get(parentId)?.get(parentPort)?.toNode;
    if (!cur) {
      listEl.append(this.renderDropZone(parentId, parentPort, emptyHint ?? 'Drop a block here'));
      return listEl;
    }
    listEl.append(this.renderDropZone(parentId, parentPort));
    const seen = new Set<string>();
    while (cur && !seen.has(cur)) {
      seen.add(cur);
      const node = idx.nodeById.get(cur);
      if (!node) break;
      const stepNum = stepNums.get(node.id);
      const nextId = idx.controlOut.get(node.id)?.get('next')?.toNode;
      listEl.append(this.renderStepCard(node, g, idx, sctx, stepNums, stepNum, parentId, parentPort, !!nextId));
      listEl.append(this.renderDropZone(node.id, 'next'));
      cur = nextId;
    }
    return listEl;
  }

  private renderStepCard(
    n: StudioNode,
    g: StudioGraph,
    idx: GraphIndex,
    sctx: SummaryCtx,
    stepNums: Map<string, string>,
    stepNum: string | undefined,
    parentId: string,
    parentPort: string,
    hasNext: boolean,
  ): HTMLElement {
    const canMoveUp = parentPort === 'next' && idx.nodeById.get(parentId)?.kind !== 'entry';
    const d = this.derived;
    const isCritical = d?.criticalNodes.has(n.id) ?? false;
    const isErr = (d?.errorNodes.get(n.id)?.length ?? 0) > 0;
    const isWarn = !isCritical && ((d?.warnNodes.get(n.id)?.length ?? 0) > 0 || (d?.compileWarnNodes.get(n.id)?.length ?? 0) > 0);
    const isSel = this.editor.selection.nodeIds.includes(n.id);

    const actions = h(
      'div',
      { class: 'stack-actions' },
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn',
          title: 'Move step up',
          disabled: !canMoveUp,
          onClick: (e: MouseEvent) => {
            e.stopPropagation();
            this.editor.moveNodeInChain(n.id, -1);
          },
        },
        icon('arrowUp', 13),
      ),
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn',
          title: 'Move step down',
          disabled: !hasNext,
          onClick: (e: MouseEvent) => {
            e.stopPropagation();
            this.editor.moveNodeInChain(n.id, 1);
          },
        },
        icon('arrowDown', 13),
      ),
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn',
          title: 'Duplicate step',
          onClick: (e: MouseEvent) => {
            e.stopPropagation();
            this.editor.duplicateNodeInChain(n.id);
          },
        },
        icon('duplicate', 13),
      ),
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn danger',
          title: 'Delete step',
          onClick: (e: MouseEvent) => {
            e.stopPropagation();
            this.editor.deleteNodes([n.id]);
          },
        },
        icon('trash', 13),
      ),
    );

    const head = h(
      'div',
      {
        class: 'stack-card-head',
        draggable: true,
      },
      h('span', { class: 'stack-grip', title: 'Drag to reorder step' }, icon('grip', 13)),
      stepNum ? h('span', { class: 'stack-num mono' }, stepNum) : null,
      h('span', { class: 'stack-glyph mono' }, KIND_GLYPH[n.kind]),
      h('div', { class: 'stack-sentence' }, ...this.renderSentence(n, g, idx, sctx)),
      isCritical ? h('span', { class: 'nbadge nbadge-critical', title: 'Critical warning' }, '▲') : null,
      isErr ? h('span', { class: 'nbadge nbadge-error', title: 'Compile error' }, '!') : null,
      isWarn ? h('span', { class: 'nbadge nbadge-warn', title: 'Warning' }, '△') : null,
      actions,
    );

    head.addEventListener('dragstart', (e) => {
      if (!e.dataTransfer) return;
      e.dataTransfer.setData(STEP_MIME, n.id);
      e.dataTransfer.effectAllowed = 'move';
      card.classList.add('dragging');
    });
    head.addEventListener('dragend', () => card.classList.remove('dragging'));

    const children: (HTMLElement | null)[] = [head];
    if (n.kind === 'ifElse') {
      children.push(
        h(
          'div',
          { class: 'stack-rail rail-then' },
          h('div', { class: 'stack-rail-label mono' }, 'THEN'),
          this.renderChain(n.id, 'then', g, idx, sctx, stepNums, 'Drop steps to run when true'),
        ),
      );
      const hasElse = !!idx.controlOut.get(n.id)?.get('else')?.toNode;
      children.push(
        h(
          'div',
          { class: ['stack-rail rail-else', !hasElse && 'rail-empty'] },
          h('div', { class: 'stack-rail-label mono' }, 'ELSE'),
          this.renderChain(n.id, 'else', g, idx, sctx, stepNums, 'Otherwise do nothing (drop block to add else)'),
        ),
      );
    } else if (n.kind === 'forEach' || n.kind === 'repeat') {
      children.push(
        h(
          'div',
          { class: 'stack-rail rail-body' },
          h('div', { class: 'stack-rail-label mono' }, n.kind === 'forEach' ? 'EACH ROW' : 'REPEAT BODY'),
          this.renderChain(n.id, 'body', g, idx, sctx, stepNums, 'Drop steps to run inside loop'),
        ),
      );
    }

    const card = h(
      'div',
      {
        class: [
          'stack-card',
          `cat-${n.category}`,
          isSel && 'selected',
          isCritical && 'critical',
          isErr && 'has-error',
          isWarn && 'warned',
        ],
        dataset: { nodeId: n.id },
        onClick: (e: MouseEvent) => {
          e.stopPropagation();
          this.editor.select([n.id]);
        },
      },
      ...children,
    );
    this.cardById.set(n.id, card);
    return card;
  }

  private renderSimpleCard(n: StudioNode, g: StudioGraph, idx: GraphIndex, sctx: SummaryCtx, stepNum: string | undefined): HTMLElement {
    const isSel = this.editor.selection.nodeIds.includes(n.id);
    const card = h(
      'div',
      {
        class: ['stack-card stack-card-detached', `cat-${n.category}`, isSel && 'selected'],
        dataset: { nodeId: n.id },
        onClick: (e: MouseEvent) => {
          e.stopPropagation();
          this.editor.select([n.id]);
        },
      },
      h(
        'div',
        { class: 'stack-card-head' },
        stepNum ? h('span', { class: 'stack-num mono' }, stepNum) : null,
        h('span', { class: 'stack-glyph mono' }, KIND_GLYPH[n.kind]),
        h('div', { class: 'stack-sentence' }, h('strong', null, n.label), ' ', h('span', { class: 'muted mono small' }, nodeSummary(n, g, sctx))),
        h(
          'div',
          { class: 'stack-actions' },
          h(
            'button',
            {
              type: 'button',
              class: 'icon-btn danger',
              title: 'Delete block',
              onClick: (e: MouseEvent) => {
                e.stopPropagation();
                this.editor.deleteNodes([n.id]);
              },
            },
            icon('trash', 13),
          ),
        ),
      ),
    );
    this.cardById.set(n.id, card);
    return card;
  }

  private pill(label: string, tone: PillTone, targetNodeId?: string, title?: string): HTMLElement {
    return h(
      'button',
      {
        type: 'button',
        class: `spill spill-${tone}`,
        title: title ?? (targetNodeId ? `Click to inspect ${label}` : label),
        onClick: (e: MouseEvent) => {
          e.stopPropagation();
          if (targetNodeId) this.editor.select([targetNodeId]);
        },
      },
      label,
    );
  }

  private srcNode(idx: GraphIndex, nodeId: string, port: string): StudioNode | undefined {
    const e = idx.dataIn.get(nodeId)?.get(port);
    return e ? idx.nodeById.get(e.fromNode) : undefined;
  }

  private renderExpr(n: StudioNode | undefined, g: StudioGraph, idx: GraphIndex, depth = 0): Child {
    if (!n) return h('span', { class: 'spill spill-unset' }, 'unset');
    const c = n.config;
    const customLbl = n.label && n.label !== defaultNodeLabel(n.kind) && !/^Compare$|^Math$/i.test(n.label);
    switch (n.kind) {
      case 'loadInput':
        return this.pill(c.input || 'input', 'input', n.id, `Caller input: ${c.input}`);
      case 'const':
        return this.pill(c.displayValue || formatValue(c.valueType, c.value), 'const', n.id, `${n.label}: ${formatValue(c.valueType, c.value)}`);
      case 'let':
        return this.pill(c.name || 'var', 'var', n.id, `Variable ${c.name}`);
      case 'readAccount': {
        const lbl = c.fieldLabel ? c.fieldLabel.split('.').pop()! : customLbl ? n.label : `@${c.offset ?? 0}`;
        return this.pill(`${c.account || '?'}.${lbl}`, 'acct', n.id, `Read ${c.account} @${c.offset ?? 0}`);
      }
      case 'accountMeta': {
        const lbl = c.field === 'groupLen' ? `len(${c.group})` : c.field === 'loopIndex' ? 'rowIndex' : `${c.account || '?'}.${c.field ?? 'lamports'}`;
        return this.pill(lbl, 'acct', n.id);
      }
      case 'readBoundParam':
        return this.pill(c.fieldLabel ? c.fieldLabel.split('.').pop()! : customLbl ? n.label : `bound@${c.offset ?? 0}`, 'vault', n.id, `Bound param @${c.offset ?? 0} (${c.readType ?? 'u64'})`);
      case 'readGrantState':
        return this.pill(c.fieldLabel ? c.fieldLabel.split('.').pop()! : customLbl ? n.label : `grant.state@${c.offset ?? 0}`, 'vault', n.id, `Grant state @${c.offset ?? 0}`);
      case 'grantMeta':
        return this.pill(`grant.${c.grantField ?? 'caller'}`, 'vault', n.id);
      case 'dutchBounty':
        return this.pill(customLbl ? n.label : 'dutchBounty', 'vault', n.id, 'OP_DUTCH_BOUNTY');
      case 'clock':
        return this.pill(`Clock.${c.clockField ?? 'unixTimestamp'}`, 'expr', n.id);
      case 'compare': {
        if (depth >= 2) return this.pill(customLbl ? n.label : 'cmp', 'expr', n.id);
        const sym = COMPARE_OPS.find((o) => o.value === c.op)?.sym ?? '=';
        const a = this.renderExpr(this.srcNode(idx, n.id, 'a'), g, idx, depth + 1);
        const bNode = this.srcNode(idx, n.id, 'b');
        const b: Child = bNode
          ? this.renderExpr(bNode, g, idx, depth + 1)
          : this.pill(c.rhsLabel || formatValue(undefined, c.rhsValue), 'const', n.id, `Inline immediate: ${c.rhsValue}`);
        return h('span', { class: 'stack-expr' }, a, h('span', { class: 'stack-op mono' }, sym), b);
      }
      case 'math': {
        if (depth >= 2) return this.pill(customLbl ? n.label : 'math', 'expr', n.id);
        const op = (c.op as MathOp | undefined) ?? 'add';
        const sym = MATH_OPS.find((m) => m.value === op)?.sym ?? op;
        const a = this.renderExpr(this.srcNode(idx, n.id, 'a'), g, idx, depth + 1);
        if (op === 'not' || op === 'neg' || op === 'abs') return h('span', { class: 'stack-expr' }, h('span', { class: 'stack-op mono' }, sym), a);
        if (op === 'cast') return h('span', { class: 'stack-expr' }, a, h('span', { class: 'stack-op mono' }, `as ${c.castTo ?? 'u64'}`));
        if (op === 'signedDelta') return h('span', { class: 'stack-expr' }, h('span', { class: 'stack-op mono' }, 'Δ('), a, h('span', { class: 'stack-op mono' }, '−'), this.renderExpr(this.srcNode(idx, n.id, 'b'), g, idx, depth + 1), h('span', { class: 'stack-op mono' }, ')'));
        if (op === 'mulDiv') return this.pill(customLbl ? n.label : 'mulDiv', 'expr', n.id);
        const bNode = this.srcNode(idx, n.id, 'b');
        const b: Child = bNode
          ? this.renderExpr(bNode, g, idx, depth + 1)
          : this.pill(c.rhsLabel || formatValue(undefined, c.rhsValue), 'const', n.id);
        return h('span', { class: 'stack-expr' }, a, h('span', { class: 'stack-op mono' }, sym), b);
      }
      case 'select':
        if (depth === 0) {
          return h(
            'span',
            { class: 'stack-expr' },
            this.renderExpr(this.srcNode(idx, n.id, 'cond'), g, idx, depth + 1),
            h('span', { class: 'stack-op mono' }, '?'),
            this.renderExpr(this.srcNode(idx, n.id, 'a'), g, idx, depth + 1),
            h('span', { class: 'stack-op mono' }, ':'),
            this.renderExpr(this.srcNode(idx, n.id, 'b'), g, idx, depth + 1),
          );
        }
        return this.pill(customLbl ? n.label : 'select', 'expr', n.id, 'Branchless OP_SELECT');
      default:
        return this.pill(n.label, VALUE_KINDS.has(n.kind) ? 'expr' : 'var', n.id);
    }
  }

  private renderSentence(n: StudioNode, g: StudioGraph, idx: GraphIndex, sctx: SummaryCtx): Child[] {
    const c = n.config;
    switch (n.kind) {
      case 'require':
        return [
          h('strong', { class: 'stack-verb' }, 'Require'),
          this.renderExpr(this.srcNode(idx, n.id, 'cond'), g, idx, 0),
          c.message ? h('span', { class: 'stack-note' }, `— ${c.message}`) : null,
        ].filter((x): x is Child => x !== null);
      case 'ifElse':
        return [h('strong', { class: 'stack-verb' }, 'If'), this.renderExpr(this.srcNode(idx, n.id, 'cond'), g, idx, 0)];
      case 'forEach':
        return [
          h('strong', { class: 'stack-verb' }, 'For each row'),
          h('span', { class: 'spill spill-const' }, `${g.meta.batchMinIterations}–${g.meta.batchMaxIterations} rows`),
          ...g.accounts.filter((a) => a.kind === 'row').map((a) => this.pill(a.name, 'acct')),
        ];
      case 'repeat':
        return [
          h('strong', { class: 'stack-verb' }, 'Repeat'),
          this.renderExpr(this.srcNode(idx, n.id, 'count'), g, idx, 0),
          h('span', { class: 'stack-note' }, `times (max ${c.maxPasses ?? 1})`),
        ];
      case 'breakIf':
        return [h('strong', { class: 'stack-verb' }, 'Break if'), this.renderExpr(this.srcNode(idx, n.id, 'cond'), g, idx, 0)];
      case 'let':
        return [
          h('strong', { class: 'stack-verb' }, 'Let'),
          this.pill(c.name || 'var', 'var', n.id),
          h('span', { class: 'stack-op mono' }, '='),
          this.renderExpr(this.srcNode(idx, n.id, 'value'), g, idx, 0),
        ];
      case 'assign': {
        const v = c.variable ? idx.nodeById.get(c.variable) : undefined;
        return [
          h('strong', { class: 'stack-verb' }, 'Set'),
          this.pill(v?.config.name || 'var', 'var', v?.id),
          h('span', { class: 'stack-op mono' }, '←'),
          this.renderExpr(this.srcNode(idx, n.id, 'value'), g, idx, 0),
        ];
      }
      case 'readAccount':
        return [
          h('strong', { class: 'stack-verb' }, 'Snapshot'),
          this.renderExpr(n, g, idx, 0),
        ];
      case 'readGrantState':
        return [
          h('strong', { class: 'stack-verb' }, 'Snapshot'),
          this.renderExpr(n, g, idx, 0),
        ];
      case 'writeGrantState':
        return [
          h('strong', { class: 'stack-verb' }, 'Write Grant State'),
          this.pill(c.fieldLabel ? c.fieldLabel.split('.').pop()! : `state@${c.offset ?? 0}`, 'vault', n.id),
          h('span', { class: 'stack-op mono' }, '←'),
          this.renderExpr(this.srcNode(idx, n.id, 'value'), g, idx, 0),
        ];
      case 'guardSignerGroup':
        return [
          h('strong', { class: 'stack-verb' }, c.allowSignerWritable ? 'Guard group' : 'Strictly guard group'),
          this.pill(c.group || 'group', 'acct'),
          h('span', { class: 'stack-note' }, 'for'),
          this.pill(c.signer || 'signer', 'vault'),
          (c.allowed?.length ?? 0) > 0 ? h('span', { class: 'stack-note' }, `(allow ${c.allowed!.join(', ')})`) : null,
        ].filter((x): x is HTMLElement => x !== null);
      case 'invokeCpi':
      case 'invokeVaultSigned': {
        const isVault = n.kind === 'invokeVaultSigned';
        const prog = accountDisplay(g, c.program);
        const encParts = (c.parts ?? []).filter((p): p is { kind: 'encoded'; encoding: never; port: string; label?: string } => p.kind === 'encoded');
        const accts = (c.accounts ?? []).slice(0, 4).map((a) => {
          const fl = [a.vaultSigner ? 'VS' : a.signer ? 'S' : '', a.writable ? 'W' : a.dynamicWritable ? 'D' : ''].filter(Boolean).join(',');
          return this.pill(`${a.account}${fl ? ` (${fl})` : ''}`, a.vaultSigner ? 'vault' : 'acct');
        });
        return [
          h('strong', { class: 'stack-verb' }, isVault ? 'Vault Call' : 'Call'),
          h('span', { class: 'stack-prog mono' }, `${prog}${c.instruction ? ` · ${c.instruction}` : ''}`),
          ...encParts.slice(0, 2).map((p) => this.renderExpr(this.srcNode(idx, n.id, p.port), g, idx, 0)),
          ...accts,
          (c.accounts?.length ?? 0) > 4 ? h('span', { class: 'stack-note mono' }, `+${c.accounts!.length - 4}`) : null,
          c.group ? this.pill(`+${c.group}`, 'acct') : null,
        ].filter((x): x is Exclude<Child, null | undefined | false> => x !== null && x !== undefined && x !== false);
      }
      case 'revalidateAccount':
        return [h('strong', { class: 'stack-verb' }, 'Revalidate'), this.pill(c.account || 'account', 'acct')];
      case 'emit':
        return [h('strong', { class: 'stack-verb' }, 'Emit log'), h('span', { class: 'stack-note mono' }, nodeSummary(n, g, sctx))];
      case 'setReturnData':
        return [h('strong', { class: 'stack-verb' }, 'Return data'), h('span', { class: 'stack-note mono' }, nodeSummary(n, g, sctx))];
      default:
        return [h('strong', { class: 'stack-verb' }, n.label), h('span', { class: 'stack-note mono' }, nodeSummary(n, g, sctx))];
    }
  }
}
