/** Short, readable node-card expressions (wired inputs resolved into operands). */

import { type CompareOp, defaultNodeLabel, type MathOp, type StudioGraph, type StudioNode } from '../graph/types.js';
import { knownProgram } from '../nl/registry.js';
import { shortAddr } from './dom.js';

export const MATH_OPS: { value: MathOp; label: string; sym: string }[] = [
  { value: 'add', label: 'add  a + b', sym: '+' },
  { value: 'sub', label: 'sub  a − b', sym: '−' },
  { value: 'mul', label: 'mul  a × b', sym: '×' },
  { value: 'div', label: 'div  a ÷ b', sym: '÷' },
  { value: 'rem', label: 'rem  a mod b', sym: 'mod' },
  { value: 'min', label: 'min(a, b)', sym: 'min' },
  { value: 'max', label: 'max(a, b)', sym: 'max' },
  { value: 'shl', label: 'shl  a << b', sym: '<<' },
  { value: 'shr', label: 'shr  a >> b', sym: '>>' },
  { value: 'bitAnd', label: 'bitAnd  a & b', sym: '&' },
  { value: 'bitOr', label: 'bitOr  a | b', sym: '|' },
  { value: 'bitXor', label: 'bitXor  a ^ b', sym: '^' },
  { value: 'and', label: 'and  a && b', sym: 'and' },
  { value: 'or', label: 'or  a || b', sym: 'or' },
  { value: 'not', label: 'not  !a', sym: 'not' },
  { value: 'neg', label: 'neg  −a', sym: '−' },
  { value: 'abs', label: 'abs  |a|', sym: 'abs' },
  { value: 'cast', label: 'cast', sym: 'cast' },
  { value: 'mulDiv', label: 'mulDiv  a × b ÷ c', sym: '×÷' },
  { value: 'pow10', label: 'pow10  10^a', sym: '10^' },
  { value: 'signedDelta', label: 'signedDelta  after − before', sym: 'Δ' },
];

export const COMPARE_OPS: { value: CompareOp; label: string; sym: string }[] = [
  { value: 'eq', label: 'equal  =', sym: '=' },
  { value: 'ne', label: 'not equal  ≠', sym: '≠' },
  { value: 'lt', label: 'less than  <', sym: '<' },
  { value: 'lte', label: 'at most  ≤', sym: '≤' },
  { value: 'gt', label: 'greater than  >', sym: '>' },
  { value: 'gte', label: 'at least  ≥', sym: '≥' },
];

const BINARY_MATH = new Set<MathOp>(['add', 'sub', 'mul', 'div', 'rem', 'shl', 'shr', 'bitAnd', 'bitOr', 'bitXor', 'and', 'or']);
const MAX = 40;

export const truncate = (s: string, max = MAX): string => (s.length > max ? `${s.slice(0, max - 1)}…` : s);

/** Per-render index: which producer feeds each `(node, port)`. */
export interface SummaryCtx {
  graph: StudioGraph;
  byId: Map<string, StudioNode>;
  feeds: Map<string, string>;
}

export function buildSummaryCtx(graph: StudioGraph): SummaryCtx {
  const byId = new Map(graph.nodes.map((n) => [n.id, n]));
  const feeds = new Map<string, string>();
  for (const e of graph.edges) if (e.kind === 'data') feeds.set(`${e.toNode}:${e.toPort}`, e.fromNode);
  return { graph, byId, feeds };
}

export function accountDisplay(graph: StudioGraph, name: string | undefined): string {
  if (!name) return 'unset';
  const acct = graph.accounts.find((a) => a.name === name);
  if (acct?.address) {
    const known = knownProgram(acct.address);
    if (known) return known.short;
  }
  return name;
}

/** Thousands separators for integers; known-program names / short base58 for pubkeys. */
export function formatValue(type: string | undefined, value: string | undefined): string {
  const v = (value ?? '').trim();
  if (!v) return 'unset';
  if (type === 'pubkey') return knownProgram(v)?.short ?? shortAddr(v, 4, 4);
  if (type === 'bytes') {
    const hex = v.replace(/^0x/i, '');
    return hex.length > 16 ? `0x${hex.slice(0, 12)}…` : `0x${hex}`;
  }
  if (type === 'bool') return v === '1' || v === 'true' ? 'true' : 'false';
  if (/^-?\d+$/.test(v)) {
    try {
      return BigInt(v).toLocaleString('en-US');
    } catch {
      return v;
    }
  }
  return v;
}

const customLabel = (n: StudioNode) => n.label && n.label !== defaultNodeLabel(n.kind) && !/^Compare$|^Math$/.test(n.label);

function operand(ctx: SummaryCtx, n: StudioNode, port: string, depth: number): string | undefined {
  const src = ctx.feeds.get(`${n.id}:${port}`);
  if (!src) return undefined;
  return expr(ctx, src, depth);
}

function rhs(ctx: SummaryCtx, n: StudioNode, depth: number): string {
  return operand(ctx, n, 'b', depth) ?? n.config.rhsLabel ?? (n.config.rhsValue ? formatValue(undefined, n.config.rhsValue) : '?');
}

/** Inline expression for a node used as an operand (`depth` > 0) or as its own card (`depth` 0). */
function expr(ctx: SummaryCtx, id: string, depth: number): string {
  const n = ctx.byId.get(id);
  if (!n) return '?';
  const c = n.config;
  const deep = depth >= 1 && customLabel(n);
  switch (n.kind) {
    case 'loadInput':
      return c.input || 'input';
    case 'const':
      return c.displayValue || formatValue(c.valueType, c.value);
    case 'let':
      return c.name || 'var';
    case 'clock':
      return c.clockField === 'slot' ? 'slot' : c.clockField === 'epoch' ? 'epoch' : 'now';
    case 'accountMeta':
      if (deep) return n.label;
      return c.field === 'groupLen' ? `len(${c.group || 'group'})` : c.field === 'loopIndex' ? 'row index' : `${c.account || 'account'}.${c.field ?? 'lamports'}`;
    case 'readAccount':
      if (customLabel(n)) return n.label;
      return c.fieldLabel ? (c.fieldLabel.split('.').pop() ?? c.fieldLabel) : `${c.account || 'account'}@${c.offset ?? 0}`;
    case 'readBoundParam':
      if (customLabel(n)) return n.label;
      return c.fieldLabel ? (c.fieldLabel.split('.').pop() ?? c.fieldLabel) : `bound@${c.offset ?? 0}`;
    case 'readGrantState':
      if (customLabel(n)) return n.label;
      return c.fieldLabel ? (c.fieldLabel.split('.').pop() ?? c.fieldLabel) : `grant.state@${c.offset ?? 0}`;
    case 'grantMeta':
      return `grant.${c.grantField ?? 'caller'}`;
    case 'dutchBounty':
      if (deep) return n.label;
      return `bounty(${operand(ctx, n, 'min', depth + 1) ?? 'min'}→${operand(ctx, n, 'max', depth + 1) ?? 'max'})`;
    case 'bytesLen':
      return deep ? n.label : `len(${operand(ctx, n, 'bytes', depth + 1) ?? 'bytes'})`;
    case 'compare': {
      if (deep || depth >= 2) return customLabel(n) ? n.label : 'cmp';
      const sym = COMPARE_OPS.find((o) => o.value === c.op)?.sym ?? '?';
      const s = `${operand(ctx, n, 'a', depth + 1) ?? '?'} ${sym} ${rhs(ctx, n, depth + 1)}`;
      return depth > 0 ? `(${s})` : s;
    }
    case 'math': {
      if (deep || depth >= 2) return customLabel(n) ? n.label : 'math';
      const op = (c.op as MathOp | undefined) ?? 'add';
      const a = operand(ctx, n, 'a', depth + 1) ?? 'a';
      let s: string;
      if (BINARY_MATH.has(op)) s = `${a} ${MATH_OPS.find((m) => m.value === op)?.sym ?? op} ${rhs(ctx, n, depth + 1)}`;
      else if (op === 'min' || op === 'max') s = `${op}(${a}, ${rhs(ctx, n, depth + 1)})`;
      else if (op === 'not') s = `not ${a}`;
      else if (op === 'neg') s = `−${a}`;
      else if (op === 'abs') s = `|${a}|`;
      else if (op === 'cast') s = `${a} as ${c.castTo ?? 'u64'}`;
      else if (op === 'pow10') s = `10^${a}`;
      else if (op === 'mulDiv') s = `${a} × ${operand(ctx, n, 'b', depth + 1) ?? 'b'} ÷ ${operand(ctx, n, 'c', depth + 1) ?? 'c'}`;
      else s = `${a} − ${operand(ctx, n, 'b', depth + 1) ?? 'before'}`;
      return depth > 0 && BINARY_MATH.has(op) ? `(${s})` : s;
    }
    default:
      return n.label;
  }
}

function partsSummary(n: StudioNode, ctx: SummaryCtx): string {
  const p = n.config.parts ?? [];
  if (p.length === 0) return 'no data';
  const shown = p.slice(0, 3).map((x) => (x.kind === 'literal' ? (x.label ?? `0x${x.hex.slice(0, 8)}`) : (ctx.feeds.has(`${n.id}:${x.port}`) ? expr(ctx, ctx.feeds.get(`${n.id}:${x.port}`)!, 1) : (x.label ?? x.port))));
  return `${shown.join(', ')}${p.length > 3 ? `, +${p.length - 3}` : ''}`;
}

export function nodeSummary(n: StudioNode, graph: StudioGraph, ctx: SummaryCtx = buildSummaryCtx(graph)): string {
  const c = n.config;
  const cond = () => {
    const src = ctx.feeds.get(`${n.id}:cond`);
    return src ? expr(ctx, src, 0) : 'condition unwired';
  };
  let out: string;
  switch (n.kind) {
    case 'entry':
      out = `${graph.accounts.length} accounts · ${graph.inputs.length} inputs`;
      break;
    case 'loadInput': {
      const inp = graph.inputs.find((i) => i.name === c.input);
      if (!c.input) out = 'input unset';
      else if (!inp) out = `${c.input} (missing)`;
      else out = `${inp.name} (${inp.type === 'bytes' ? `bytes ≤ ${inp.maxLen ?? '?'}` : inp.type}${inp.kind === 'row' ? ' · per row' : ''})`;
      break;
    }
    case 'const': {
      const t = c.valueType ?? 'u64';
      const f = formatValue(t, c.value);
      out = c.displayValue ? `${c.displayValue} (${f} ${t})` : `${f} (${t})`;
      break;
    }
    case 'readAccount': {
      const t = c.readType === 'bytes' ? `bytes[${c.length ?? '?'}]` : (c.readType ?? 'u64');
      out = `${c.account || 'account unset'} @${c.offset ?? 0} → ${t}${c.fieldLabel ? ` · ${c.fieldLabel.split('.').pop()}` : ''}`;
      break;
    }
    case 'accountMeta':
      out = expr(ctx, n.id, 0);
      break;
    case 'revalidateAccount':
      out = `recheck ${c.account || 'account unset'}`;
      break;
    case 'readBytes':
      out = `${operand(ctx, n, 'bytes', 1) ?? 'bytes'} @${c.offset ?? 0} → ${c.readType ?? 'u64'}`;
      break;
    case 'sliceBytes':
      out = `${operand(ctx, n, 'bytes', 1) ?? 'bytes'}[${c.offset ?? 0}..+${c.length ?? 0}]`;
      break;
    case 'bytesLen':
    case 'compare':
    case 'math':
      out = expr(ctx, n.id, 0);
      break;
    case 'select':
      out = `${operand(ctx, n, 'cond', 1) ?? 'cond'} ? ${operand(ctx, n, 'a', 1) ?? 'a'} : ${operand(ctx, n, 'b', 1) ?? 'b'}`;
      break;
    case 'clock':
      out = `Clock.${c.clockField ?? 'unixTimestamp'}`;
      break;
    case 'sha256':
      out = `sha256(${partsSummary(n, ctx)})`;
      break;
    case 'verifyMerkle':
      out = `${operand(ctx, n, 'leaf', 1) ?? 'leaf'} in ${operand(ctx, n, 'root', 1) ?? 'root'} · ${c.merkleMode ?? 'sorted'}`;
      break;
    case 'derivePda':
      out = `PDA of ${accountDisplay(graph, c.program)} · ${(c.parts ?? []).length} seeds${c.withBump ? ' + bump' : ''}`;
      break;
    case 'ixIntrospect':
      out = `${c.op ?? 'count'} via ${c.sysvar || 'sysvar unset'}${c.op === 'read' ? ` @${c.offset ?? 0} → ${c.readType ?? 'u64'}` : ''}`;
      break;
    case 'let':
      out = `${c.name ?? 'var'} = ${operand(ctx, n, 'value', 1) ?? '?'}`;
      break;
    case 'assign': {
      const v = c.variable ? ctx.byId.get(c.variable) : undefined;
      out = `${v?.config.name ?? 'variable unset'} ← ${operand(ctx, n, 'value', 1) ?? '?'}`;
      break;
    }
    case 'require':
      out = cond();
      break;
    case 'breakIf':
      out = `Break if ${cond()}`;
      break;
    case 'ifElse':
      out = `If ${cond()}`;
      break;
    case 'forEach':
      out = `each row · ${graph.meta.batchMinIterations}–${graph.meta.batchMaxIterations} rows`;
      break;
    case 'repeat':
      out = `${operand(ctx, n, 'count', 1) ?? 'count'} times · max ${c.maxPasses ?? 1}`;
      break;
    case 'guardSignerGroup':
      out = `scan ${c.group || 'group unset'} for ${c.signer || 'signer unset'} · ${(c.allowed ?? []).length} allowed`;
      break;
    case 'invokeCpi': {
      const prog = c.program ? accountDisplay(graph, c.program) : 'program unset';
      out = `${prog}${c.instruction ? `.${c.instruction}` : ''} · ${(c.accounts ?? []).length} accts${c.group ? ` + ${c.group}` : ''}`;
      break;
    }
    case 'invokeVaultSigned': {
      const prog = c.program ? accountDisplay(graph, c.program) : 'program unset';
      out = `vault → ${prog}${c.instruction ? `.${c.instruction}` : ''} · ${(c.accounts ?? []).length} accts${c.group ? ` + ${c.group}` : ''}`;
      break;
    }
    case 'readBoundParam': {
      const t = c.readType === 'bytes' ? `bytes[${c.length ?? '?'}]` : (c.readType ?? 'u64');
      out = `bound @${c.offset ?? 0} → ${t}${c.fieldLabel ? ` · ${c.fieldLabel.split('.').pop()}` : ''}`;
      break;
    }
    case 'readGrantState': {
      out = `grant.state @${c.offset ?? 0} → ${c.readType ?? 'u64'}${c.fieldLabel ? ` · ${c.fieldLabel.split('.').pop()}` : ''}`;
      break;
    }
    case 'writeGrantState': {
      out = `grant.state @${c.offset ?? 0} ← ${operand(ctx, n, 'value', 1) ?? '?'}`;
      break;
    }
    case 'grantMeta': {
      out = `grant.${c.grantField ?? 'caller'}`;
      break;
    }
    case 'dutchBounty': {
      out = `${operand(ctx, n, 'min', 1) ?? 'min'} → ${operand(ctx, n, 'max', 1) ?? 'max'} / ${operand(ctx, n, 'duration', 1) ?? 'dur'} slots`;
      break;
    }
    case 'captureReturnData':
      out = `from ${c.expectedProgram ? accountDisplay(graph, c.expectedProgram) : 'last CPI'}`;
      break;
    case 'emit':
      out = `log(${partsSummary(n, ctx)})`;
      break;
    case 'setReturnData':
      out = `return(${partsSummary(n, ctx)})`;
      break;
  }
  return truncate(out, 44);
}

/** True when the card text marks a missing reference (rendered in the signal colour). */
export function summaryIsUnset(text: string): boolean {
  return /\bunset\b|\bunwired\b|\(missing\)/.test(text);
}
