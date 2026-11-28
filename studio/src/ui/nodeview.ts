/** DOM construction for a single flowchart node card. */

import { estimateNodeSize } from '../graph/layout.js';
import { blockDefinition, type NodeKind, nodePorts, type PortSpec, type StudioGraph, type StudioNode, VALUE_KINDS } from '../graph/types.js';
import { h } from './dom.js';
import { KIND_GLYPH } from './icons.js';
import { accountDisplay, nodeSummary, type SummaryCtx, summaryIsUnset } from './summary.js';

export const CONTROL_OUT_X: Record<string, number> = { next: 24, then: 104, else: 184, body: 104 };
export const CONTROL_IN_X = 24;

export interface BuiltNode {
  ports: Map<string, HTMLElement>;
  badges: HTMLElement;
}

export const portKey = (dir: 'in' | 'out', name: string): string => `${dir}:${name}`;

function opcodeChip(kind: NodeKind): string {
  if (kind === 'entry') return 'ENTRY';
  const op = blockDefinition(kind)?.opcode ?? kind;
  return op.split(' / ')[0]!;
}

/** Signature used to decide whether the node DOM must be rebuilt. */
export function nodeSignature(n: StudioNode, graph: StudioGraph, ctx: SummaryCtx, stepNum?: string): { sig: string; summary: string } {
  const summary = nodeSummary(n, graph, ctx);
  return { sig: JSON.stringify([n.kind, n.label, n.comment ?? '', n.config, summary, stepNum ?? '']), summary };
}

export function buildNode(el: HTMLElement, n: StudioNode, graph: StudioGraph, summary: string, stepNum?: string): BuiltNode {
  const size = estimateNodeSize(n);
  el.className = `node cat-${n.category} kind-${n.kind}${VALUE_KINDS.has(n.kind) ? ' is-value' : ' is-stmt'}${stepNum ? ' is-step' : ''}`;
  el.style.width = `${size.width}px`;
  el.style.minHeight = `${size.height}px`;
  el.dataset.nodeId = n.id;
  el.replaceChildren();
  const ports = new Map<string, HTMLElement>();
  const specs = nodePorts(n);
  const portEl = (p: PortSpec, cls: string, extra?: Record<string, string>) => {
    const dot = h('span', {
      class: `port ${cls}${p.optional ? ' optional' : ''}`,
      title: p.kind === 'data' ? `${p.label || p.name}${p.optional ? ' (optional)' : ''}` : p.direction === 'in' ? 'Flow in' : `Flow out: ${p.label || p.name}`,
      dataset: { port: p.name, dir: p.direction, pkind: p.kind, node: n.id, ...(p.edgeKind ? { ekind: p.edgeKind } : {}), ...(extra ?? {}) },
    });
    ports.set(portKey(p.direction, p.name), dot);
    return dot;
  };

  const cin = specs.find((p) => p.kind === 'control' && p.direction === 'in');
  if (cin) el.append(portEl(cin, 'port-cin'));

  const badges = h('span', { class: 'node-badges' });
  const label = h('span', { class: 'node-label', title: `${n.label}. Double-click to rename.` }, n.label);
  el.append(
    h(
      'div',
      { class: 'node-header' },
      stepNum ? h('span', { class: 'step-num mono', title: `Execution step ${stepNum}` }, stepNum) : null,
      h('span', { class: 'node-glyph', 'aria-hidden': 'true' }, KIND_GLYPH[n.kind]),
      label,
      h('span', { class: 'node-op', title: blockDefinition(n.kind)?.opcode ?? 'Template entry point' }, opcodeChip(n.kind)),
      badges,
    ),
  );
  const body = h('div', { class: 'node-body' });
  body.append(h('div', { class: ['node-summary', summaryIsUnset(summary) && 'unset'], title: summary }, summary));
  if (n.comment) body.append(h('div', { class: 'node-comment', title: n.comment }, n.comment));
  if (n.kind === 'invokeCpi' || n.kind === 'invokeVaultSigned') {
    const accts = n.config.accounts ?? [];
    const list = h('div', { class: 'node-cpi-accounts' });
    for (const a of accts.slice(0, 6)) {
      list.append(
        h(
          'div',
          { class: 'cpi-acct' },
          a.vaultSigner
            ? h('span', { class: 'cpi-flag on vs', title: 'PolicyVault PDA signer' }, 'VS')
            : h('span', { class: ['cpi-flag', a.signer && 'on s'] }, 'S'),
          h('span', { class: ['cpi-flag', (a.writable || a.dynamicWritable) && 'on w'] }, a.dynamicWritable ? 'D' : 'W'),
          h('span', { class: 'cpi-name' }, accountDisplay(graph, a.account)),
        ),
      );
    }
    if (accts.length > 6) list.append(h('div', { class: 'cpi-acct more' }, `+${accts.length - 6} more`));
    if (accts.length === 0) list.append(h('div', { class: 'cpi-acct more' }, 'no accounts'));
    body.append(list);
  }
  el.append(body);

  const dataIns = specs.filter((p) => p.kind === 'data' && p.direction === 'in');
  if (dataIns.length) {
    const rows = h('div', { class: 'node-inputs' });
    for (const p of dataIns) rows.append(h('div', { class: 'port-row' }, portEl(p, 'port-din'), h('span', { class: 'port-label' }, p.label || p.name)));
    el.append(rows);
  }
  const out = specs.find((p) => p.kind === 'data' && p.direction === 'out');
  if (out) el.append(h('div', { class: 'port-out-wrap' }, h('span', { class: 'port-out-label' }, 'value'), portEl(out, 'port-dout')));

  const couts = specs.filter((p) => p.kind === 'control' && p.direction === 'out');
  if (couts.length) {
    const bar = h('div', { class: 'node-couts' });
    for (const p of couts) {
      const x = CONTROL_OUT_X[p.name] ?? 24;
      const dot = portEl(p, `port-cout ek-${p.edgeKind ?? 'control'}`);
      dot.style.left = `${x - 7}px`;
      bar.append(dot);
      if (p.name !== 'next') {
        const tag = h('span', { class: `cout-label ek-${p.edgeKind}` }, p.label);
        tag.style.left = `${x + 9}px`;
        bar.append(tag);
      }
    }
    el.append(bar);
  }
  return { ports, badges };
}

/** Center of `el` relative to `ancestor` (layout coordinates, unaffected by CSS transforms). */
export function offsetWithin(el: HTMLElement, ancestor: HTMLElement): { x: number; y: number } {
  let x = el.offsetWidth / 2;
  let y = el.offsetHeight / 2;
  let cur: HTMLElement | null = el;
  while (cur && cur !== ancestor) {
    x += cur.offsetLeft;
    y += cur.offsetTop;
    const parent: Element | null = cur.offsetParent;
    cur = parent instanceof HTMLElement ? parent : null;
    if (cur && cur !== ancestor) {
      x += cur.clientLeft;
      y += cur.clientTop;
    }
  }
  return { x: x + ancestor.clientLeft, y: y + ancestor.clientTop };
}
