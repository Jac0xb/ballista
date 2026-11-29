/** Shared graph indexing & literal-parsing helpers. */

import { decodeAddress, hexDecode } from '../bvm2/crypto.js';
import type { StudioEdge, StudioGraph, StudioNode, ValueType } from './types.js';
import { isStatementKind } from './types.js';

export interface GraphIndex {
  nodeById: Map<string, StudioNode>;
  /** consumer node -> input port -> incoming data edge */
  dataIn: Map<string, Map<string, StudioEdge>>;
  /** producer node -> outgoing data edges */
  dataOut: Map<string, StudioEdge[]>;
  /** node -> control out port -> edge */
  controlOut: Map<string, Map<string, StudioEdge>>;
  /** node -> incoming control edges */
  controlIn: Map<string, StudioEdge[]>;
}

export function indexGraph(graph: StudioGraph): GraphIndex {
  const nodeById = new Map(graph.nodes.map((n) => [n.id, n] as const));
  const dataIn = new Map<string, Map<string, StudioEdge>>();
  const dataOut = new Map<string, StudioEdge[]>();
  const controlOut = new Map<string, Map<string, StudioEdge>>();
  const controlIn = new Map<string, StudioEdge[]>();
  for (const e of graph.edges) {
    if (!nodeById.has(e.fromNode) || !nodeById.has(e.toNode)) continue;
    if (e.kind === 'data') {
      if (!dataIn.has(e.toNode)) dataIn.set(e.toNode, new Map());
      dataIn.get(e.toNode)!.set(e.toPort, e);
      if (!dataOut.has(e.fromNode)) dataOut.set(e.fromNode, []);
      dataOut.get(e.fromNode)!.push(e);
    } else {
      if (!controlOut.has(e.fromNode)) controlOut.set(e.fromNode, new Map());
      controlOut.get(e.fromNode)!.set(e.fromPort, e);
      if (!controlIn.has(e.toNode)) controlIn.set(e.toNode, []);
      controlIn.get(e.toNode)!.push(e);
    }
  }
  return { nodeById, dataIn, dataOut, controlOut, controlIn };
}

export function entryNode(graph: StudioGraph): StudioNode | undefined {
  return graph.nodes.find((n) => n.kind === 'entry');
}

/** Walks a control chain starting at `start` (following `next`), guarding against cycles. */
export function chainFrom(index: GraphIndex, start: string | undefined, seen = new Set<string>()): StudioNode[] {
  const out: StudioNode[] = [];
  let cur = start;
  while (cur && !seen.has(cur)) {
    seen.add(cur);
    const node = index.nodeById.get(cur);
    if (!node) break;
    out.push(node);
    cur = index.controlOut.get(cur)?.get('next')?.toNode;
  }
  return out;
}

/** All node ids that are part of the control flow reachable from the entry node. */
export function reachableChainNodes(graph: StudioGraph, index = indexGraph(graph)): Set<string> {
  const seen = new Set<string>();
  const visit = (start: string | undefined) => {
    for (const n of chainFrom(index, start, seen)) {
      const outs = index.controlOut.get(n.id);
      if (!outs) continue;
      for (const port of ['then', 'else', 'body']) {
        const e = outs.get(port);
        if (e) visit(e.toNode);
      }
    }
  };
  const entry = entryNode(graph);
  if (entry) visit(entry.id);
  return seen;
}

export function isStatement(node: StudioNode): boolean {
  return isStatementKind(node.kind);
}

const U64_MAX = (1n << 64n) - 1n;
const U128_MAX = (1n << 128n) - 1n;

/** Parses a decimal / `0x` hex / `_`-separated integer literal. */
export function parseBigInt(text: string): bigint {
  const t = text.trim().replace(/_/g, '');
  if (!/^-?(0x[0-9a-fA-F]+|\d+)$/.test(t)) throw new TypeError(`'${text}' is not an integer`);
  return t.startsWith('-') ? -BigInt(t.slice(1)) : BigInt(t);
}

export type ConstValue =
  | { type: 'bool'; value: boolean }
  | { type: 'u64' | 'i64' | 'u128' | 'i128'; value: bigint }
  | { type: 'pubkey'; value: Uint8Array }
  | { type: 'bytes'; value: Uint8Array };

export function integerRange(type: 'u64' | 'i64' | 'u128' | 'i128'): [bigint, bigint] {
  switch (type) {
    case 'u64':
      return [0n, U64_MAX];
    case 'i64':
      return [-(1n << 63n), (1n << 63n) - 1n];
    case 'u128':
      return [0n, U128_MAX];
    case 'i128':
      return [-(1n << 127n), (1n << 127n) - 1n];
  }
}

/** Parses a const node literal into a typed value (throws a descriptive error). */
export function parseConstValue(type: ValueType, text: string | undefined): ConstValue {
  const raw = (text ?? '').trim();
  switch (type) {
    case 'bool': {
      if (raw === 'true' || raw === '1') return { type, value: true };
      if (raw === 'false' || raw === '0' || raw === '') return { type, value: false };
      throw new TypeError(`'${raw}' is not a bool (use true / false)`);
    }
    case 'u64':
    case 'i64':
    case 'u128':
    case 'i128': {
      const v = parseBigInt(raw === '' ? '0' : raw);
      const [lo, hi] = integerRange(type);
      if (v < lo || v > hi) throw new RangeError(`${raw} is out of range for ${type}`);
      return { type, value: v };
    }
    case 'pubkey':
      return { type, value: decodeAddress(raw) };
    case 'bytes':
      return { type, value: raw === '' ? new Uint8Array(0) : hexDecode(raw) };
  }
}

export function fitsType(value: bigint, type: 'u64' | 'i64' | 'u128' | 'i128'): boolean {
  const [lo, hi] = integerRange(type);
  return value >= lo && value <= hi;
}

let idCounter = 0;
/** Deterministic-enough unique id (prefix + base36 counter + random suffix). */
export function uid(prefix = 'n'): string {
  idCounter += 1;
  return `${prefix}_${idCounter.toString(36)}${Math.floor(Math.random() * 1e6).toString(36)}`;
}

/** Makes `name` unique against `taken` by appending `_2`, `_3`, … */
export function uniqueName(name: string, taken: Iterable<string>): string {
  const set = new Set(taken);
  const base = name.replace(/[^A-Za-z0-9_]/g, '_').replace(/^(\d)/, '_$1') || 'item';
  if (!set.has(base)) return base;
  for (let i = 2; ; i += 1) if (!set.has(`${base}_${i}`)) return `${base}_${i}`;
}
