/**
 * DOM-free editor state for Ballista Studio: the current graph, selection, an undo/redo history of
 * graph snapshots (with drag coalescing), validated connect/disconnect, schema & trailer CRUD, and
 * memoized compile / explain results.
 */

import { INSTRUCTIONS_SYSVAR_ID } from '../bvm2/constants.js';
import { compileGraphToBvm2, type CompileResult } from '../graph/compiler.js';
import { autoLayout } from '../graph/layout.js';
import {
  blockDefinition,
  cloneGraph,
  CONTROL_IN,
  defaultNodeLabel,
  type EdgeKind,
  emptyGraph,
  findPort,
  type NodeConfig,
  type NodeKind,
  nodeCategory,
  type StudioAccount,
  type StudioAccountGroup,
  type StudioEdge,
  type StudioGraph,
  type StudioInput,
  type StudioNode,
  type StudioPostCondition,
  type StudioPostConditionKind,
  type StudioTemplateMeta,
} from '../graph/types.js';
import { uid, uniqueName } from '../graph/util.js';
import { explainTemplate } from '../nl/explain.js';
import type { NaturalLanguageReport } from '../nl/types.js';

export interface Selection {
  nodeIds: string[];
  edgeId?: string;
}

export type EditorEvent = { type: 'graph' | 'selection' | 'history' | 'load'; label?: string };
export type Listener = (event: EditorEvent) => void;

export interface ConnectResult {
  ok: boolean;
  edgeId?: string;
  error?: string;
}

const HISTORY_LIMIT = 200;

export class StudioEditor {
  private graphState: StudioGraph;
  private undoStack: { snapshot: string; label: string }[] = [];
  private redoStack: { snapshot: string; label: string }[] = [];
  private lastCoalesceKey: string | undefined;
  private listeners = new Set<Listener>();
  private version = 0;
  private compileCache: { version: number; result: CompileResult } | undefined;
  private reportCache: { version: number; report: NaturalLanguageReport } | undefined;
  selection: Selection = { nodeIds: [] };

  constructor(graph: StudioGraph = emptyGraph()) {
    this.graphState = cloneGraph(graph);
  }

  get graph(): StudioGraph {
    return this.graphState;
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0;
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0;
  }

  get historyLabels(): { undo?: string; redo?: string } {
    return { undo: this.undoStack[this.undoStack.length - 1]?.label, redo: this.redoStack[this.redoStack.length - 1]?.label };
  }

  get graphVersion(): number {
    return this.version;
  }

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(event: EditorEvent): void {
    for (const fn of this.listeners) fn(event);
  }

  /** Replaces the whole graph (e.g. loading a library template). */
  load(graph: StudioGraph, options: { resetHistory?: boolean; label?: string } = {}): void {
    if (options.resetHistory === false) this.pushUndo(options.label ?? 'Load');
    else {
      this.undoStack = [];
      this.redoStack = [];
    }
    this.graphState = cloneGraph(graph);
    this.selection = { nodeIds: [] };
    this.lastCoalesceKey = undefined;
    this.bump();
    this.emit({ type: 'load', label: options.label });
  }

  private pushUndo(label: string): void {
    this.undoStack.push({ snapshot: JSON.stringify(this.graphState), label });
    if (this.undoStack.length > HISTORY_LIMIT) this.undoStack.shift();
    this.redoStack = [];
  }

  private bump(): void {
    this.version += 1;
  }

  /** Applies a mutation as one undoable step. Consecutive calls sharing `coalesceKey` merge. */
  transact(label: string, mutate: (g: StudioGraph) => void, coalesceKey?: string): void {
    if (!coalesceKey || coalesceKey !== this.lastCoalesceKey) this.pushUndo(label);
    this.lastCoalesceKey = coalesceKey;
    mutate(this.graphState);
    this.syncBatch();
    this.bump();
    this.emit({ type: 'graph', label });
  }

  /** Ends the current coalescing window (call on pointer-up). */
  endCoalesce(): void {
    this.lastCoalesceKey = undefined;
  }

  undo(): boolean {
    const entry = this.undoStack.pop();
    if (!entry) return false;
    this.redoStack.push({ snapshot: JSON.stringify(this.graphState), label: entry.label });
    this.graphState = JSON.parse(entry.snapshot) as StudioGraph;
    this.lastCoalesceKey = undefined;
    this.pruneSelection();
    this.bump();
    this.emit({ type: 'history', label: `Undo ${entry.label}` });
    return true;
  }

  redo(): boolean {
    const entry = this.redoStack.pop();
    if (!entry) return false;
    this.undoStack.push({ snapshot: JSON.stringify(this.graphState), label: entry.label });
    this.graphState = JSON.parse(entry.snapshot) as StudioGraph;
    this.lastCoalesceKey = undefined;
    this.pruneSelection();
    this.bump();
    this.emit({ type: 'history', label: `Redo ${entry.label}` });
    return true;
  }

  private pruneSelection(): void {
    const ids = new Set(this.graphState.nodes.map((n) => n.id));
    this.selection = {
      nodeIds: this.selection.nodeIds.filter((id) => ids.has(id)),
      edgeId: this.graphState.edges.some((e) => e.id === this.selection.edgeId) ? this.selection.edgeId : undefined,
    };
  }

  private syncBatch(): void {
    const rows = this.graphState.accounts.filter((a) => a.kind === 'row').length;
    const meta = this.graphState.meta;
    meta.batchStride = rows;
    if (rows > 0 && meta.batchMaxIterations < 1) meta.batchMaxIterations = 4;
    if (rows === 0) {
      meta.batchMinIterations = 0;
      meta.batchMaxIterations = 0;
    }
    if (meta.batchMinIterations > meta.batchMaxIterations) meta.batchMinIterations = meta.batchMaxIterations;
  }

  // --- selection ---

  select(nodeIds: string[], additive = false): void {
    this.selection = { nodeIds: additive ? [...new Set([...this.selection.nodeIds, ...nodeIds])] : [...nodeIds] };
    this.emit({ type: 'selection' });
  }

  selectEdge(edgeId: string | undefined): void {
    this.selection = { nodeIds: [], edgeId };
    this.emit({ type: 'selection' });
  }

  clearSelection(): void {
    this.selection = { nodeIds: [] };
    this.emit({ type: 'selection' });
  }

  node(id: string): StudioNode | undefined {
    return this.graphState.nodes.find((n) => n.id === id);
  }

  // --- nodes ---

  addNode(kind: NodeKind, x: number, y: number, config?: NodeConfig, label?: string): string {
    const id = uid(kind);
    const def = blockDefinition(kind);
    const node: StudioNode = {
      id,
      kind,
      label: label ?? defaultNodeLabel(kind),
      x: Math.round(x),
      y: Math.round(y),
      config: { ...(def?.defaults() ?? {}), ...(config ?? {}) },
      category: nodeCategory(kind),
    };
    if (kind === 'let') node.config.name = uniqueName(node.config.name ?? 'value', this.graphState.nodes.filter((n) => n.kind === 'let').map((n) => n.config.name ?? ''));
    this.applySmartDefaults(node, config ?? {});
    this.transact(`Add ${node.label}`, (g) => {
      g.nodes.push(node);
    });
    this.select([id]);
    return id;
  }

  /**
   * Fills empty references with sensible picks from the current graph so a freshly dropped block
   * is never stuck on "choose …": first input, first data account, first signer, first program,
   * the Instructions-sysvar account, first group, first variable.
   */
  private applySmartDefaults(node: StudioNode, explicit: NodeConfig): void {
    const g = this.graphState;
    const c = node.config;
    const unset = (key: keyof NodeConfig) => explicit[key] === undefined && (c[key] === undefined || c[key] === '');
    const fixed = g.accounts.filter((a) => a.kind !== 'row');
    const dataAccount = fixed.find((a) => !a.executable && !a.signer && !a.vaultSigner) ?? fixed.find((a) => !a.executable) ?? g.accounts[0];
    const signerAccount = g.accounts.find((a) => a.signer);
    const vaultSignerAccount = g.accounts.find((a) => a.vaultSigner);
    const programAccount = g.accounts.find((a) => a.executable && a.address !== INSTRUCTIONS_SYSVAR_ID);
    const sysvar = g.accounts.find((a) => a.address === INSTRUCTIONS_SYSVAR_ID);
    switch (node.kind) {
      case 'loadInput':
        if (unset('input') && g.inputs[0]) c.input = g.inputs[0].name;
        break;
      case 'readAccount':
      case 'revalidateAccount':
        if (unset('account') && dataAccount) c.account = dataAccount.name;
        break;
      case 'accountMeta':
        if (unset('account') && (dataAccount ?? signerAccount ?? vaultSignerAccount)) c.account = (dataAccount ?? signerAccount ?? vaultSignerAccount)!.name;
        break;
      case 'guardSignerGroup':
        if (unset('group') && g.accountGroups[0]) c.group = g.accountGroups[0].name;
        if (unset('signer') && (signerAccount ?? vaultSignerAccount)) c.signer = (signerAccount ?? vaultSignerAccount)!.name;
        break;
      case 'invokeCpi':
        if (unset('program') && programAccount) c.program = programAccount.name;
        break;
      case 'invokeVaultSigned':
        if (unset('program') && programAccount) c.program = programAccount.name;
        if (explicit.accounts === undefined && (!c.accounts || c.accounts.length === 0) && vaultSignerAccount) {
          c.accounts = [{ account: vaultSignerAccount.name, signer: false, vaultSigner: true, writable: !!vaultSignerAccount.writable, dynamicWritable: false }];
        }
        break;
      case 'derivePda':
        if (unset('program') && programAccount) c.program = programAccount.name;
        break;
      case 'ixIntrospect':
        if (unset('sysvar') && sysvar) c.sysvar = sysvar.name;
        break;
      case 'assign': {
        const v = g.nodes.find((n) => n.kind === 'let');
        if (unset('variable') && v) c.variable = v.id;
        break;
      }
      default:
        break;
    }
  }

  moveNode(id: string, x: number, y: number, coalesce = true): void {
    this.transact(
      'Move block',
      (g) => {
        const n = g.nodes.find((m) => m.id === id);
        if (n) {
          n.x = Math.round(x);
          n.y = Math.round(y);
        }
      },
      coalesce ? `move:${id}` : undefined,
    );
  }

  moveNodes(ids: string[], dx: number, dy: number, coalesceKey = `move:${ids.join(',')}`): void {
    const set = new Set(ids);
    this.transact(
      'Move blocks',
      (g) => {
        for (const n of g.nodes) {
          if (set.has(n.id)) {
            n.x = Math.round(n.x + dx);
            n.y = Math.round(n.y + dy);
          }
        }
      },
      coalesceKey,
    );
  }

  updateNode(id: string, patch: { label?: string; comment?: string; config?: Partial<NodeConfig> }, coalesceKey?: string): void {
    this.transact(
      'Edit block',
      (g) => {
        const n = g.nodes.find((m) => m.id === id);
        if (!n) return;
        if (patch.label !== undefined) n.label = patch.label;
        if (patch.comment !== undefined) n.comment = patch.comment;
        if (patch.config) n.config = { ...n.config, ...patch.config };
        // Drop data edges into ports that no longer exist after a config change.
        g.edges = g.edges.filter((e) => e.toNode !== id || e.kind !== 'data' || !!findPort(n, e.toPort, 'in'));
      },
      coalesceKey,
    );
  }

  deleteNodes(ids: string[]): void {
    const set = new Set(ids.filter((id) => this.node(id)?.kind !== 'entry'));
    if (set.size === 0) return;
    this.transact(`Delete ${set.size} block${set.size > 1 ? 's' : ''}`, (g) => {
      // Splice deleted statements out of their chain: connect predecessor -> successor.
      for (const id of set) {
        const incoming = g.edges.find((e) => e.toNode === id && e.kind !== 'data');
        const outgoing = g.edges.find((e) => e.fromNode === id && e.fromPort === 'next');
        if (incoming && outgoing && !set.has(outgoing.toNode) && !set.has(incoming.fromNode)) {
          g.edges.push({ id: uid('e'), fromNode: incoming.fromNode, fromPort: incoming.fromPort, toNode: outgoing.toNode, toPort: CONTROL_IN, kind: incoming.kind });
        }
        g.edges = g.edges.filter((e) => e.fromNode !== id && e.toNode !== id);
      }
      g.nodes = g.nodes.filter((n) => !set.has(n.id));
      for (const n of g.nodes) if (n.kind === 'assign' && n.config.variable && set.has(n.config.variable)) n.config.variable = '';
    });
    this.selection = { nodeIds: [] };
    this.emit({ type: 'selection' });
  }

  duplicateNode(id: string): string | undefined {
    const n = this.node(id);
    if (!n || n.kind === 'entry') return undefined;
    const copy: StudioNode = { ...JSON.parse(JSON.stringify(n)), id: uid(n.kind), x: n.x + 36, y: n.y + 36, label: `${n.label} copy` };
    if (copy.kind === 'let') copy.config.name = uniqueName(copy.config.name ?? 'value', this.graphState.nodes.filter((m) => m.kind === 'let').map((m) => m.config.name ?? ''));
    this.transact(`Duplicate ${n.label}`, (g) => {
      g.nodes.push(copy);
      // Keep the duplicate's data inputs wired to the same producers.
      for (const e of g.edges.filter((x) => x.toNode === id && x.kind === 'data')) g.edges.push({ ...e, id: uid('e'), toNode: copy.id });
    });
    this.select([copy.id]);
    return copy.id;
  }

  /** Duplicates a statement block and splices the duplicate immediately after it in the control chain. */
  duplicateNodeInChain(id: string): string | undefined {
    const n = this.node(id);
    if (!n || n.kind === 'entry') return undefined;
    const copy: StudioNode = { ...JSON.parse(JSON.stringify(n)), id: uid(n.kind), x: n.x, y: n.y + 40, label: `${n.label} copy` };
    if (copy.kind === 'let') copy.config.name = uniqueName(copy.config.name ?? 'value', this.graphState.nodes.filter((m) => m.kind === 'let').map((m) => m.config.name ?? ''));
    this.transact(`Duplicate ${n.label}`, (g) => {
      g.nodes.push(copy);
      for (const e of g.edges.filter((x) => x.toNode === id && x.kind === 'data')) g.edges.push({ ...e, id: uid('e'), toNode: copy.id });
      const hasNext = !!findPort(n, 'next', 'out') && !!findPort(copy, 'next', 'out');
      if (hasNext) {
        const oldOut = g.edges.find((e) => e.fromNode === id && e.fromPort === 'next' && e.kind !== 'data');
        g.edges = g.edges.filter((e) => !(e.fromNode === id && e.fromPort === 'next' && e.kind !== 'data'));
        g.edges.push({ id: uid('e'), fromNode: id, fromPort: 'next', toNode: copy.id, toPort: CONTROL_IN, kind: 'control' });
        if (oldOut) g.edges.push({ id: uid('e'), fromNode: copy.id, fromPort: 'next', toNode: oldOut.toNode, toPort: CONTROL_IN, kind: 'control' });
      }
      g.nodes = autoLayout(g).nodes;
    });
    this.select([copy.id]);
    return copy.id;
  }

  /** Creates a block and splices it into the control chain right after `(parentId, parentPort)`. */
  insertNodeInChain(kind: NodeKind, parentId: string, parentPort: string, config?: NodeConfig, label?: string): string | undefined {
    const parent = this.node(parentId);
    if (!parent) return undefined;
    const outPort = findPort(parent, parentPort, 'out');
    if (!outPort || outPort.kind !== 'control') return undefined;
    const id = uid(kind);
    const def = blockDefinition(kind);
    const node: StudioNode = {
      id,
      kind,
      label: label ?? defaultNodeLabel(kind),
      x: parent.x,
      y: parent.y + 80,
      config: { ...(def?.defaults() ?? {}), ...(config ?? {}) },
      category: nodeCategory(kind),
    };
    if (kind === 'let') node.config.name = uniqueName(node.config.name ?? 'value', this.graphState.nodes.filter((n) => n.kind === 'let').map((n) => n.config.name ?? ''));
    this.applySmartDefaults(node, config ?? {});
    const canChain = !!findPort(node, CONTROL_IN, 'in') && !!findPort(node, 'next', 'out');
    const edgeKind: EdgeKind = outPort.edgeKind ?? 'control';
    this.transact(`Insert ${node.label}`, (g) => {
      g.nodes.push(node);
      if (canChain) {
        const existing = g.edges.find((e) => e.fromNode === parentId && e.fromPort === parentPort && e.kind !== 'data');
        g.edges = g.edges.filter((e) => !(e.fromNode === parentId && e.fromPort === parentPort && e.kind !== 'data'));
        g.edges.push({ id: uid('e'), fromNode: parentId, fromPort: parentPort, toNode: id, toPort: CONTROL_IN, kind: edgeKind });
        if (existing) g.edges.push({ id: uid('e'), fromNode: id, fromPort: 'next', toNode: existing.toNode, toPort: CONTROL_IN, kind: 'control' });
      }
      g.nodes = autoLayout(g).nodes;
    });
    this.select([id]);
    return id;
  }

  /** Moves a statement node up (-1) or down (+1) by one position within its linear control chain. */
  moveNodeInChain(nodeId: string, delta: -1 | 1): boolean {
    const n = this.node(nodeId);
    if (!n || n.kind === 'entry') return false;
    const edges = this.graphState.edges;
    const inc = edges.find((e) => e.toNode === nodeId && e.kind !== 'data');
    if (!inc) return false;
    if (delta === -1) {
      // Swap with predecessor only when inc is a straight 'next' edge from a non-entry statement.
      const prev = this.node(inc.fromNode);
      if (!prev || prev.kind === 'entry' || inc.fromPort !== 'next') return false;
      const prevInc = edges.find((e) => e.toNode === prev.id && e.kind !== 'data');
      if (!prevInc) return false;
      return this.moveNodeToSlot(nodeId, prevInc.fromNode, prevInc.fromPort);
    }
    const out = edges.find((e) => e.fromNode === nodeId && e.fromPort === 'next' && e.kind !== 'data');
    if (!out) return false;
    return this.moveNodeToSlot(nodeId, out.toNode, 'next');
  }

  /** Splices `nodeId` out of its current chain and inserts it right after `(targetParentId, targetPort)`. */
  moveNodeToSlot(nodeId: string, targetParentId: string, targetPort: string): boolean {
    if (nodeId === targetParentId) return false;
    const node = this.node(nodeId);
    const targetParent = this.node(targetParentId);
    if (!node || !targetParent || node.kind === 'entry') return false;
    if (!findPort(node, CONTROL_IN, 'in') || !findPort(node, 'next', 'out')) return false;
    const outPort = findPort(targetParent, targetPort, 'out');
    if (!outPort || outPort.kind !== 'control') return false;
    // Prevent moving a branch/loop container inside one of its own child bodies.
    const isDescendant = (root: string, needle: string): boolean => {
      const stack: string[] = [];
      const seen = new Set<string>();
      for (const e of this.graphState.edges) {
        if (e.fromNode === root && e.kind !== 'data' && e.fromPort !== 'next') stack.push(e.toNode);
      }
      while (stack.length) {
        const cur = stack.pop()!;
        if (cur === needle) return true;
        if (seen.has(cur)) continue;
        seen.add(cur);
        for (const e of this.graphState.edges) if (e.fromNode === cur && e.kind !== 'data') stack.push(e.toNode);
      }
      return false;
    };
    if (isDescendant(nodeId, targetParentId)) return false;
    const currentInc = this.graphState.edges.find((e) => e.toNode === nodeId && e.kind !== 'data');
    if (currentInc && currentInc.fromNode === targetParentId && currentInc.fromPort === targetPort) return false;

    const targetEdgeKind: EdgeKind = outPort.edgeKind ?? 'control';
    this.transact(`Move ${node.label}`, (g) => {
      const oldInc = g.edges.find((e) => e.toNode === nodeId && e.kind !== 'data');
      const oldOut = g.edges.find((e) => e.fromNode === nodeId && e.fromPort === 'next' && e.kind !== 'data');
      // 1. Detach nodeId and heal its old gap.
      g.edges = g.edges.filter((e) => !(e.kind !== 'data' && (e.toNode === nodeId || (e.fromNode === nodeId && e.fromPort === 'next'))));
      if (oldInc && oldOut) {
        g.edges.push({ id: uid('e'), fromNode: oldInc.fromNode, fromPort: oldInc.fromPort, toNode: oldOut.toNode, toPort: CONTROL_IN, kind: oldInc.kind });
      }
      // 2. Insert nodeId at (targetParentId, targetPort).
      const prevAtTarget = g.edges.find((e) => e.fromNode === targetParentId && e.fromPort === targetPort && e.kind !== 'data');
      g.edges = g.edges.filter((e) => !(e.fromNode === targetParentId && e.fromPort === targetPort && e.kind !== 'data'));
      g.edges.push({ id: uid('e'), fromNode: targetParentId, fromPort: targetPort, toNode: nodeId, toPort: CONTROL_IN, kind: targetEdgeKind });
      if (prevAtTarget && prevAtTarget.toNode !== nodeId) {
        g.edges.push({ id: uid('e'), fromNode: nodeId, fromPort: 'next', toNode: prevAtTarget.toNode, toPort: CONTROL_IN, kind: 'control' });
      }
      g.nodes = autoLayout(g).nodes;
    });
    this.select([nodeId]);
    return true;
  }

  // --- edges ---

  /** Validates and creates an edge (replacing any edge occupying the same single-use port). */
  connect(fromNode: string, fromPort: string, toNode: string, toPort: string): ConnectResult {
    const a = this.node(fromNode);
    const b = this.node(toNode);
    if (!a || !b) return { ok: false, error: 'Unknown block' };
    if (fromNode === toNode) return { ok: false, error: 'A block cannot connect to itself' };
    const out = findPort(a, fromPort, 'out');
    const inp = findPort(b, toPort, 'in');
    if (!out || !inp) return { ok: false, error: 'Those ports do not exist' };
    if (out.kind !== inp.kind) return { ok: false, error: out.kind === 'control' ? 'Flow connections must end on a block’s top notch' : 'Value outputs connect to value inputs' };
    const kind: EdgeKind = out.kind === 'data' ? 'data' : (out.edgeKind ?? 'control');
    if (kind === 'data' && this.createsDataCycle(fromNode, toNode)) return { ok: false, error: 'That connection would create a dataflow cycle' };
    if (kind !== 'data' && this.createsControlCycle(fromNode, toNode)) return { ok: false, error: 'That connection would create a control-flow loop (use For Each / Repeat)' };
    const id = uid('e');
    this.transact('Connect', (g) => {
      g.edges = g.edges.filter((e) => {
        if (kind === 'data') return !(e.kind === 'data' && e.toNode === toNode && e.toPort === toPort);
        // A control out-port has one successor; a block has one predecessor.
        return !(e.kind !== 'data' && ((e.fromNode === fromNode && e.fromPort === fromPort) || e.toNode === toNode));
      });
      g.edges.push({ id, fromNode, fromPort, toNode, toPort, kind });
    });
    return { ok: true, edgeId: id };
  }

  private createsDataCycle(from: string, to: string): boolean {
    // Adding from->to creates a cycle iff `from` is reachable downstream of `to` via data edges.
    const stack = [to];
    const seen = new Set<string>();
    while (stack.length) {
      const cur = stack.pop()!;
      if (cur === from) return true;
      if (seen.has(cur)) continue;
      seen.add(cur);
      for (const e of this.graphState.edges) if (e.kind === 'data' && e.fromNode === cur) stack.push(e.toNode);
    }
    return false;
  }

  private createsControlCycle(from: string, to: string): boolean {
    const stack = [to];
    const seen = new Set<string>();
    while (stack.length) {
      const cur = stack.pop()!;
      if (cur === from) return true;
      if (seen.has(cur)) continue;
      seen.add(cur);
      for (const e of this.graphState.edges) if (e.kind !== 'data' && e.fromNode === cur) stack.push(e.toNode);
    }
    return false;
  }

  deleteEdge(id: string): void {
    if (!this.graphState.edges.some((e) => e.id === id)) return;
    this.transact('Disconnect', (g) => {
      g.edges = g.edges.filter((e) => e.id !== id);
    });
    if (this.selection.edgeId === id) this.selectEdge(undefined);
  }

  edge(id: string): StudioEdge | undefined {
    return this.graphState.edges.find((e) => e.id === id);
  }

  // --- layout & meta ---

  autoLayout(): void {
    const laid = autoLayout(this.graphState);
    this.transact('Auto-layout', (g) => {
      g.nodes = laid.nodes;
    });
  }

  setMeta(patch: Partial<StudioTemplateMeta>, coalesceKey?: string): void {
    this.transact('Template settings', (g) => Object.assign(g.meta, patch), coalesceKey);
  }

  // --- accounts / inputs / groups ---

  addAccount(partial: Partial<StudioAccount> & { name?: string; kind?: 'fixed' | 'row' } = {}): string {
    const name = uniqueName(partial.name ?? 'account', this.graphState.accounts.map((a) => a.name));
    const acct: StudioAccount = {
      id: uid('acct'),
      kind: 'fixed',
      signer: false,
      vaultSigner: false,
      writable: false,
      executable: false,
      dynamicWritable: false,
      strictReadonly: false,
      minDataLen: 0,
      discOffset: 0,
      discHex: '',
      ...partial,
      name,
    };
    this.transact(`Add account ${name}`, (g) => {
      g.accounts.push(acct);
    });
    return acct.id;
  }

  updateAccount(id: string, patch: Partial<StudioAccount>, coalesceKey?: string): void {
    const old = this.graphState.accounts.find((a) => a.id === id);
    if (!old) return;
    const rename = patch.name !== undefined && patch.name !== old.name ? { from: old.name, to: patch.name } : undefined;
    this.transact(
      'Edit account',
      (g) => {
        const a = g.accounts.find((x) => x.id === id);
        if (!a) return;
        Object.assign(a, patch);
        // Mutability modes are exclusive.
        if (patch.writable) {
          a.dynamicWritable = false;
          a.strictReadonly = false;
        }
        if (patch.dynamicWritable) {
          a.writable = false;
          a.strictReadonly = false;
        }
        if (patch.strictReadonly) {
          a.writable = false;
          a.dynamicWritable = false;
        }
        // Vault signer is mutually exclusive with external signer, executable, and row accounts.
        if (patch.vaultSigner) {
          a.signer = false;
          a.executable = false;
          a.kind = 'fixed';
        }
        if (patch.signer || patch.executable || patch.kind === 'row') {
          a.vaultSigner = false;
        }
        if (rename) renameAccountRefs(g, rename.from, rename.to);
      },
      coalesceKey,
    );
  }

  removeAccount(id: string): void {
    const a = this.graphState.accounts.find((x) => x.id === id);
    if (!a) return;
    this.transact(`Remove account ${a.name}`, (g) => {
      g.accounts = g.accounts.filter((x) => x.id !== id);
    });
  }

  moveAccount(id: string, delta: -1 | 1): void {
    this.transact('Reorder accounts', (g) => {
      const i = g.accounts.findIndex((a) => a.id === id);
      const j = i + delta;
      if (i < 0 || j < 0 || j >= g.accounts.length) return;
      [g.accounts[i], g.accounts[j]] = [g.accounts[j]!, g.accounts[i]!];
    });
  }

  moveInput(id: string, delta: -1 | 1): void {
    this.transact('Reorder inputs', (g) => reorder(g.inputs, id, delta));
  }

  moveGroup(id: string, delta: -1 | 1): void {
    this.transact('Reorder groups', (g) => reorder(g.accountGroups, id, delta));
  }

  addInput(partial: Partial<StudioInput> = {}): string {
    const name = uniqueName(partial.name ?? 'input', this.graphState.inputs.map((i) => i.name));
    const inp: StudioInput = { id: uid('in'), kind: 'fixed', type: 'u64', ...partial, name };
    if (inp.type === 'bytes' && !inp.maxLen) inp.maxLen = 64;
    this.transact(`Add input ${name}`, (g) => {
      g.inputs.push(inp);
    });
    return inp.id;
  }

  updateInput(id: string, patch: Partial<StudioInput>, coalesceKey?: string): void {
    const old = this.graphState.inputs.find((i) => i.id === id);
    if (!old) return;
    const oldName = old.name;
    this.transact(
      'Edit input',
      (g) => {
        const inp = g.inputs.find((x) => x.id === id);
        if (!inp) return;
        Object.assign(inp, patch);
        if (inp.type === 'bytes' && !inp.maxLen) inp.maxLen = 64;
        if (patch.name !== undefined && patch.name !== oldName) {
          for (const n of g.nodes) if (n.kind === 'loadInput' && n.config.input === oldName) n.config.input = patch.name;
        }
      },
      coalesceKey,
    );
  }

  removeInput(id: string): void {
    this.transact('Remove input', (g) => {
      g.inputs = g.inputs.filter((x) => x.id !== id);
    });
  }

  addGroup(name = 'group'): string {
    const g0: StudioAccountGroup = { id: uid('grp'), name: uniqueName(name, this.graphState.accountGroups.map((g) => g.name)) };
    this.transact(`Add group ${g0.name}`, (g) => {
      g.accountGroups.push(g0);
    });
    return g0.id;
  }

  updateGroup(id: string, patch: Partial<StudioAccountGroup>, coalesceKey?: string): void {
    const old = this.graphState.accountGroups.find((g) => g.id === id);
    if (!old) return;
    const oldName = old.name;
    this.transact(
      'Edit group',
      (g) => {
        const grp = g.accountGroups.find((x) => x.id === id);
        if (!grp) return;
        Object.assign(grp, patch);
        if (patch.name !== undefined && patch.name !== oldName) {
          for (const n of g.nodes) if (n.config.group === oldName) n.config.group = patch.name;
        }
      },
      coalesceKey,
    );
  }

  removeGroup(id: string): void {
    this.transact('Remove group', (g) => {
      g.accountGroups = g.accountGroups.filter((x) => x.id !== id);
    });
  }

  // --- post-conditions (Lighthouse trailer builder) ---

  addPostCondition(kind: StudioPostConditionKind, account?: string | number): string {
    const id = uid('pc');
    const first = this.graphState.accounts.find((a) => a.kind === 'fixed')?.name ?? 0;
    const pc: StudioPostCondition = { id, kind, account: account ?? first };
    if (kind === 'solMinDelta' || kind === 'tokenMinDelta') pc.amount = '0';
    if (kind === 'solMaxDebit' || kind === 'tokenMaxDebit') pc.amount = '1000000';
    if (kind === 'accountOwnerIs') pc.owner = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA';
    if (kind === 'accountDataEq') {
      pc.offset = 0;
      pc.expectedHex = '00';
    }
    this.transact('Add post-condition', (g) => {
      g.postConditions.push(pc);
    });
    return id;
  }

  updatePostCondition(id: string, patch: Partial<StudioPostCondition>, coalesceKey?: string): void {
    this.transact(
      'Edit post-condition',
      (g) => {
        const pc = g.postConditions.find((p) => p.id === id);
        if (pc) Object.assign(pc, patch);
      },
      coalesceKey,
    );
  }

  removePostCondition(id: string): void {
    this.transact('Remove post-condition', (g) => {
      g.postConditions = g.postConditions.filter((p) => p.id !== id);
    });
  }

  // --- derived results ---

  compile(): CompileResult {
    if (!this.compileCache || this.compileCache.version !== this.version) {
      this.compileCache = { version: this.version, result: compileGraphToBvm2(this.graphState) };
    }
    return this.compileCache.result;
  }

  report(): NaturalLanguageReport {
    if (!this.reportCache || this.reportCache.version !== this.version) {
      this.reportCache = { version: this.version, report: explainTemplate({ graph: this.graphState, compile: this.compile() }) };
    }
    return this.reportCache.report;
  }
}

function reorder<T extends { id: string }>(items: T[], id: string, delta: -1 | 1): void {
  const i = items.findIndex((x) => x.id === id);
  const j = i + delta;
  if (i < 0 || j < 0 || j >= items.length) return;
  [items[i], items[j]] = [items[j]!, items[i]!];
}

function renameAccountRefs(g: StudioGraph, from: string, to: string): void {
  for (const n of g.nodes) {
    const c = n.config;
    for (const key of ['account', 'program', 'sysvar', 'signer', 'expectedProgram'] as const) if (c[key] === from) c[key] = to;
    if (c.allowed) c.allowed = c.allowed.map((x) => (x === from ? to : x));
    if (c.accounts) c.accounts = c.accounts.map((a) => (a.account === from ? { ...a, account: to } : a));
  }
  for (const pc of g.postConditions) if (pc.account === from) pc.account = to;
}
