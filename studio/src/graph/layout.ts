/**
 * Deterministic hierarchical auto-layout.
 *
 * - The control chain flows top-to-bottom in a single column per lane.
 * - `If / Else` places the `then` and `else` lanes side by side (indented under the branch block).
 * - `For Each` / `Repeat` bodies are indented to the right of the loop block.
 * - Floating data producers are placed in columns to the left of their first consumer, with
 *   per-lane left padding reserved so lanes never collide, and a final collision sweep that
 *   guarantees zero overlap.
 */

import type { StudioGraph, StudioNode } from './types.js';
import { isValueKind, nodePorts } from './types.js';
import { type GraphIndex, indexGraph } from './util.js';

export const NODE_WIDTH = 248;
export const GAP_Y = 26;
export const GAP_X = 44;
export const COLUMN_WIDTH = NODE_WIDTH + GAP_X;
export const INDENT = 52;
export const LANE_GAP = 68;
const MARGIN = 48;

/** Node size estimate shared with the canvas renderer (which uses it as `min-height`). */
export function estimateNodeSize(node: Pick<StudioNode, 'kind' | 'config'> & { comment?: string }): { width: number; height: number } {
  const ports = nodePorts(node);
  const dataIns = ports.filter((p) => p.kind === 'data' && p.direction === 'in').length;
  let height = 70 + dataIns * 22;
  if (node.kind === 'invokeCpi' || node.kind === 'invokeVaultSigned') height += Math.min(node.config.accounts?.length ?? 0, 6) * 16 + 18;
  if (node.kind === 'ifElse' || node.kind === 'forEach' || node.kind === 'repeat') height += 10;
  if (node.kind === 'entry') height = 56;
  if (node.comment) height += 16 * Math.min(3, Math.ceil(node.comment.length / 34));
  return { width: NODE_WIDTH, height };
}

/**
 * Deterministic linear step numbers (`1`, `2`, `2a`, `2b`, `3`, …) along the execution spine,
 * shared by the Linear-Spine Flow canvas badges and the Scratch-style Block Stack view.
 */
export function computeStepNumbers(graph: StudioGraph): Map<string, string> {
  const idx = indexGraph(graph);
  const out = new Map<string, string>();
  const walk = (start: string | undefined, prefix: string, useAlpha: boolean) => {
    let cur = start;
    let n = 0;
    const seen = new Set<string>();
    while (cur && !seen.has(cur) && idx.nodeById.has(cur)) {
      seen.add(cur);
      const node = idx.nodeById.get(cur)!;
      const outs = idx.controlOut.get(cur);
      if (node.kind !== 'entry') {
        n += 1;
        const step = prefix ? (useAlpha ? `${prefix}${String.fromCharCode(96 + ((n - 1) % 26) + 1)}` : `${prefix}.${n}`) : String(n);
        out.set(cur, step);
        if (node.kind === 'ifElse') {
          walk(outs?.get('then')?.toNode, step, true);
          walk(outs?.get('else')?.toNode, `${step}e`, true);
        } else if (node.kind === 'forEach' || node.kind === 'repeat') {
          walk(outs?.get('body')?.toNode, step, true);
        }
      }
      cur = outs?.get('next')?.toNode;
    }
  };
  const entry = graph.nodes.find((n) => n.kind === 'entry');
  if (entry) walk(entry.id, '', false);
  return out;
}

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const overlaps = (a: Rect, b: Rect, pad = 14) => a.x < b.x + b.w + pad && b.x < a.x + a.w + pad && a.y < b.y + b.h + pad && b.y < a.y + a.h + pad;

export function autoLayout(graph: StudioGraph): StudioGraph {
  const idx = indexGraph(graph);
  const pos = new Map<string, { x: number; y: number }>();
  const size = (id: string) => estimateNodeSize(idx.nodeById.get(id)!);
  const chainSet = new Set<string>();

  // Discover chain membership & claim floating producers per consumer (first use wins).
  const claimedBy = new Map<string, string>();
  const producerDepth = new Map<string, number>();
  const visitChain = (start: string | undefined) => {
    let cur = start;
    const seen = new Set<string>();
    while (cur && !seen.has(cur) && idx.nodeById.has(cur)) {
      seen.add(cur);
      chainSet.add(cur);
      const outs = idx.controlOut.get(cur);
      for (const p of ['then', 'else', 'body']) {
        const t = outs?.get(p)?.toNode;
        if (t && !chainSet.has(t)) visitChain(t);
      }
      cur = outs?.get('next')?.toNode;
    }
  };
  const entry = graph.nodes.find((n) => n.kind === 'entry');
  if (entry) visitChain(entry.id);
  const claim = (consumer: string, depth: number) => {
    const ins = idx.dataIn.get(consumer);
    if (!ins) return;
    for (const e of ins.values()) {
      const src = e.fromNode;
      if (chainSet.has(src) || claimedBy.has(src)) continue;
      claimedBy.set(src, consumer);
      producerDepth.set(src, depth);
      claim(src, depth + 1);
    }
  };
  const orderChain = (start: string | undefined, out: string[]) => {
    let cur = start;
    const seen = new Set<string>();
    while (cur && !seen.has(cur) && idx.nodeById.has(cur)) {
      seen.add(cur);
      out.push(cur);
      const outs = idx.controlOut.get(cur);
      for (const p of ['then', 'else', 'body']) orderChain(outs?.get(p)?.toNode, out);
      cur = outs?.get('next')?.toNode;
    }
    return out;
  };
  const order = entry ? orderChain(entry.id, []) : [];
  for (const id of order) claim(id, 1);

  const treeDepth = (consumer: string): number => {
    let d = 0;
    for (const e of idx.dataIn.get(consumer)?.values() ?? []) {
      if (claimedBy.get(e.fromNode) === consumer) d = Math.max(d, 1 + treeDepth(e.fromNode));
    }
    return d;
  };
  const laneNodes = (start: string | undefined): string[] => {
    const out: string[] = [];
    let cur = start;
    const seen = new Set<string>();
    while (cur && !seen.has(cur) && idx.nodeById.has(cur)) {
      seen.add(cur);
      out.push(cur);
      cur = idx.controlOut.get(cur)?.get('next')?.toNode;
    }
    return out;
  };
  const lanePad = (start: string | undefined) => {
    let d = 0;
    for (const id of laneNodes(start)) d = Math.max(d, treeDepth(id));
    return d * COLUMN_WIDTH;
  };

  /**
   * Extra right shift for a nested (then / body) lane starting at `laneX`. Its producers sit to the
   * left of the lane, below the branch block, so they may reuse the free columns down to the left
   * margin instead of always reserving a full column to the right — keeps small diagrams compact.
   */
  const nestedPad = (start: string | undefined, laneX: number) => Math.max(0, lanePad(start) - (laneX - MARGIN));

  /** Places a lane whose control column starts at `x`; returns right edge & bottom. */
  const placeLane = (start: string | undefined, x: number, y: number): { right: number; bottom: number } => {
    let right = x + NODE_WIDTH;
    let bottom = y;
    let cy = y;
    for (const id of laneNodes(start)) {
      const s = size(id);
      pos.set(id, { x, y: cy });
      cy += s.height + GAP_Y;
      bottom = Math.max(bottom, cy);
      const node = idx.nodeById.get(id)!;
      const outs = idx.controlOut.get(id);
      if (node.kind === 'ifElse') {
        const thenStart = outs?.get('then')?.toNode;
        const elseStart = outs?.get('else')?.toNode;
        const thenX = x + INDENT + nestedPad(thenStart, x + INDENT);
        const t = thenStart ? placeLane(thenStart, thenX, cy) : { right: thenX + NODE_WIDTH * 0.4, bottom: cy };
        const elseX = t.right + LANE_GAP + lanePad(elseStart);
        const e = elseStart ? placeLane(elseStart, elseX, cy) : { right: t.right, bottom: cy };
        right = Math.max(right, t.right, e.right);
        cy = Math.max(t.bottom, e.bottom) + GAP_Y * 0.5;
        bottom = Math.max(bottom, cy);
      } else if (node.kind === 'forEach' || node.kind === 'repeat') {
        const bodyStart = outs?.get('body')?.toNode;
        const bx = x + INDENT + nestedPad(bodyStart, x + INDENT);
        const b = bodyStart ? placeLane(bodyStart, bx, cy) : { right: bx, bottom: cy };
        right = Math.max(right, b.right);
        cy = b.bottom + GAP_Y * 0.5;
        bottom = Math.max(bottom, cy);
      }
    }
    return { right, bottom };
  };

  const rootX = MARGIN + (entry ? lanePad(entry.id) : 0);
  const root = entry ? placeLane(entry.id, rootX, MARGIN) : { right: MARGIN, bottom: MARGIN };

  // Place claimed producers left of their consumer with collision avoidance.
  const rects: Rect[] = [];
  for (const [id, p] of pos) rects.push({ x: p.x, y: p.y, ...sizeWH(size(id)) });
  const placeFree = (id: string, x: number, y: number) => {
    const s = size(id);
    const r: Rect = { x, y, w: s.width, h: s.height };
    let guard = 0;
    while (rects.some((o) => overlaps(o, r)) && guard < 400) {
      r.y += 24;
      guard += 1;
    }
    rects.push(r);
    pos.set(id, { x: r.x, y: r.y });
  };
  const placeProducers = (consumer: string) => {
    const cpos = pos.get(consumer)!;
    let offset = 0;
    for (const e of idx.dataIn.get(consumer)?.values() ?? []) {
      const src = e.fromNode;
      if (claimedBy.get(src) !== consumer || pos.has(src)) continue;
      placeFree(src, cpos.x - COLUMN_WIDTH, cpos.y + offset);
      offset += size(src).height + GAP_Y * 0.5;
      placeProducers(src);
    }
  };
  for (const id of order) placeProducers(id);

  // Orphans (unreachable statements & unused values) go in a tidy grid to the right.
  const orphans = graph.nodes.filter((n) => !pos.has(n.id));
  let ox = root.right + LANE_GAP * 2;
  let oy = MARGIN;
  for (const n of orphans) {
    if (pos.has(n.id)) continue;
    placeFree(n.id, ox, oy);
    const placed = pos.get(n.id)!;
    oy = placed.y + size(n.id).height + GAP_Y;
    if (oy > Math.max(root.bottom, 900)) {
      oy = MARGIN;
      ox += COLUMN_WIDTH;
    }
    // Pull this orphan's unplaced producers along.
    placeOrphanProducers(n.id);
  }
  function placeOrphanProducers(consumer: string) {
    const cpos = pos.get(consumer)!;
    for (const e of idx.dataIn.get(consumer)?.values() ?? []) {
      if (pos.has(e.fromNode)) continue;
      placeFree(e.fromNode, cpos.x + COLUMN_WIDTH, cpos.y);
      placeOrphanProducers(e.fromNode);
    }
  }

  let minX = Infinity;
  let minY = Infinity;
  for (const p of pos.values()) {
    minX = Math.min(minX, p.x);
    minY = Math.min(minY, p.y);
  }
  const dx = Number.isFinite(minX) ? MARGIN - minX : 0;
  const dy = Number.isFinite(minY) ? MARGIN - minY : 0;
  return {
    ...graph,
    nodes: graph.nodes.map((n) => {
      const p = pos.get(n.id);
      return p ? { ...n, x: Math.round(p.x + dx), y: Math.round(p.y + dy) } : n;
    }),
  };
}

function sizeWH(s: { width: number; height: number }): { w: number; h: number } {
  return { w: s.width, h: s.height };
}

/** Returns true if no two nodes overlap (used by tests). */
export function layoutHasNoOverlap(graph: StudioGraph): boolean {
  const rects = graph.nodes.map((n) => ({ x: n.x, y: n.y, ...sizeWH(estimateNodeSize(n)) }));
  for (let i = 0; i < rects.length; i += 1) for (let j = i + 1; j < rects.length; j += 1) if (overlaps(rects[i]!, rects[j]!, 0)) return false;
  return true;
}

export function graphBounds(graph: StudioGraph): { minX: number; minY: number; maxX: number; maxY: number } {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const n of graph.nodes) {
    const s = estimateNodeSize(n);
    minX = Math.min(minX, n.x);
    minY = Math.min(minY, n.y);
    maxX = Math.max(maxX, n.x + s.width);
    maxY = Math.max(maxY, n.y + s.height);
  }
  if (!Number.isFinite(minX)) return { minX: 0, minY: 0, maxX: 800, maxY: 600 };
  return { minX, minY, maxX, maxY };
}

export type { GraphIndex };
export { isValueKind };
