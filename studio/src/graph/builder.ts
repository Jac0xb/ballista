/**
 * Fluent builder for `StudioGraph`s with a Scratch-style control cursor. Used by the template
 * library, the decompiler and tests.
 */

import type { DataEncodingName, InputTypeName, ReadTypeName } from '../bvm2/constants.js';
import { encodeBase58, hexEncode } from '../bvm2/crypto.js';
import { autoLayout } from './layout.js';
import type {
  AccountMetaField,
  CompareOp,
  CpiAccountConfig,
  DataPartConfig,
  EdgeKind,
  GrantMetaField,
  MathOp,
  NodeConfig,
  NodeKind,
  StudioAccount,
  StudioGraph,
  StudioInput,
  StudioNode,
  StudioPostCondition,
  StudioTemplateMeta,
  ValueType,
} from './types.js';
import { CONTROL_IN, DATA_OUT, defaultNodeLabel, nodeCategory } from './types.js';

export type AccountSpec = Partial<Omit<StudioAccount, 'id' | 'name' | 'kind'>>;

/** A wire-able part spec: literal bytes, or an encoded value node. */
export type PartSpec = { lit: Uint8Array | string; label?: string } | { enc: DataEncodingName; value: string; label?: string };

export class GraphBuilder {
  readonly graph: StudioGraph;
  private counter = 0;
  private cursor: { node: string; port: string } | undefined;

  constructor(meta: Partial<StudioTemplateMeta> & { id: string; name: string }) {
    this.graph = {
      meta: {
        description: '',
        immutable: true,
        emitEvent: false,
        batchStride: 0,
        batchMinIterations: 0,
        batchMaxIterations: 0,
        ...meta,
      },
      accounts: [],
      inputs: [],
      accountGroups: [],
      nodes: [],
      edges: [],
      postConditions: [],
    };
    const entry = this.node('entry', {}, 'When Run', 'entry');
    this.cursor = { node: entry, port: 'next' };
  }

  private nextId(prefix: string): string {
    this.counter += 1;
    return `${prefix}${this.counter}`;
  }

  // --- declarations ---

  fixed(name: string, spec: AccountSpec = {}): string {
    return this.addAccount(name, 'fixed', spec);
  }

  row(name: string, spec: AccountSpec = {}): string {
    const n = this.addAccount(name, 'row', spec);
    this.graph.meta.batchStride = this.graph.accounts.filter((a) => a.kind === 'row').length;
    return n;
  }

  private addAccount(name: string, kind: 'fixed' | 'row', spec: AccountSpec): string {
    const acct: StudioAccount = {
      id: `acct_${name}`,
      name,
      kind,
      signer: false,
      vaultSigner: false,
      writable: false,
      executable: false,
      dynamicWritable: false,
      strictReadonly: false,
      minDataLen: 0,
      discOffset: 0,
      discHex: '',
      ...spec,
    };
    this.graph.accounts.push(acct);
    return name;
  }

  input(name: string, type: InputTypeName, opts: { row?: boolean; maxLen?: number; description?: string } = {}): string {
    const inp: StudioInput = { id: `in_${name}`, name, kind: opts.row ? 'row' : 'fixed', type, maxLen: opts.maxLen, description: opts.description };
    this.graph.inputs.push(inp);
    return name;
  }

  group(name: string, description?: string): string {
    this.graph.accountGroups.push({ id: `grp_${name}`, name, description });
    return name;
  }

  batch(min: number, max: number): void {
    this.graph.meta.batchMinIterations = min;
    this.graph.meta.batchMaxIterations = max;
  }

  postCondition(pc: Omit<StudioPostCondition, 'id'>): void {
    this.graph.postConditions.push({ id: this.nextId('pc'), ...pc });
  }

  // --- raw nodes & edges ---

  node(kind: NodeKind, config: NodeConfig, label?: string, id?: string): string {
    const n: StudioNode = { id: id ?? this.nextId('n'), kind, label: label ?? defaultNodeLabel(kind), x: 0, y: 0, config, category: nodeCategory(kind) };
    this.graph.nodes.push(n);
    return n.id;
  }

  edge(fromNode: string, fromPort: string, toNode: string, toPort: string, kind: EdgeKind): void {
    this.graph.edges.push({ id: this.nextId('e'), fromNode, fromPort, toNode, toPort, kind });
  }

  wire(from: string, toNode: string, toPort: string): void {
    this.edge(from, DATA_OUT, toNode, toPort, 'data');
  }

  private wireAll(nodeId: string, inputs: Record<string, string | undefined>): void {
    for (const [port, src] of Object.entries(inputs)) if (src) this.wire(src, nodeId, port);
  }

  /** Appends an existing node into the control chain at the cursor. */
  chain(nodeId: string): string {
    if (this.cursor) {
      const port = this.cursor.port;
      const kind: EdgeKind = port === 'then' ? 'then' : port === 'else' ? 'else' : port === 'body' ? 'body' : 'control';
      this.edge(this.cursor.node, port, nodeId, CONTROL_IN, kind);
    }
    this.cursor = { node: nodeId, port: 'next' };
    return nodeId;
  }

  // --- value blocks (floating unless `.snap()`ed) ---

  value(kind: NodeKind, config: NodeConfig, inputs: Record<string, string | undefined> = {}, label?: string): string {
    const id = this.node(kind, config, label);
    this.wireAll(id, inputs);
    return id;
  }

  /** Value block placed in the flow (evaluated exactly here — a snapshot). */
  snap(kind: NodeKind, config: NodeConfig, inputs: Record<string, string | undefined> = {}, label?: string): string {
    return this.chain(this.value(kind, config, inputs, label));
  }

  load(input: string, label?: string): string {
    return this.value('loadInput', { input }, {}, label ?? `Input: ${input}`);
  }

  c(type: ValueType, value: bigint | number | boolean | string | Uint8Array, label?: string, displayValue?: string): string {
    let text: string;
    if (value instanceof Uint8Array) text = type === 'pubkey' ? encodeBase58(value) : hexEncode(value);
    else text = String(value);
    const config: NodeConfig = { valueType: type, value: text };
    if (displayValue) config.displayValue = displayValue;
    return this.value('const', config, {}, label ?? `${type} ${text.length > 18 ? `${text.slice(0, 8)}…` : text}`);
  }

  /** Compare against an inline right-hand value (compiles to `IMM_RHS` when it fits). */
  cmpK(op: CompareOp, a: string, value: bigint | number | boolean | string, rhsLabel?: string, label?: string): string {
    const config: NodeConfig = { op, rhsValue: String(value) };
    if (rhsLabel) config.rhsLabel = rhsLabel;
    return this.value('compare', config, { a }, label);
  }

  /** Math with an inline right-hand value (compiles to `IMM_RHS` when it fits). */
  mathK(op: MathOp, a: string, value: bigint | number | string, rhsLabel?: string, label?: string, extra: NodeConfig = {}): string {
    const config: NodeConfig = { op, rhsValue: String(value), ...extra };
    if (rhsLabel) config.rhsLabel = rhsLabel;
    return this.value('math', config, { a }, label);
  }

  read(account: string, offset: number, readType: ReadTypeName | 'bytes', label?: string, extra: NodeConfig = {}): string {
    return this.value('readAccount', { account, offset, readType, ...extra }, {}, label);
  }

  readSnap(account: string, offset: number, readType: ReadTypeName | 'bytes', label?: string, extra: NodeConfig = {}): string {
    return this.chain(this.read(account, offset, readType, label, extra));
  }

  meta(account: string, field: AccountMetaField, label?: string, extra: NodeConfig = {}): string {
    return this.value('accountMeta', { account, field, ...extra }, {}, label);
  }

  readBound(offset: number, readType: ReadTypeName | 'bytes', label?: string, extra: NodeConfig = {}): string {
    return this.value('readBoundParam', { offset, readType, ...extra }, {}, label);
  }

  readGrantState(offset: number, readType: ReadTypeName, label?: string, extra: NodeConfig = {}): string {
    return this.value('readGrantState', { offset, readType, ...extra }, {}, label);
  }

  readGrantStateSnap(offset: number, readType: ReadTypeName, label?: string, extra: NodeConfig = {}): string {
    return this.chain(this.readGrantState(offset, readType, label, extra));
  }

  writeGrantState(offset: number, readType: ReadTypeName, value: string, label?: string, extra: NodeConfig = {}): string {
    return this.stmt('writeGrantState', { offset, readType, ...extra }, { value }, label ?? `Write state @${offset}`);
  }

  grantMeta(grantField: GrantMetaField, label?: string): string {
    return this.value('grantMeta', { grantField }, {}, label ?? `grant.${grantField}`);
  }

  select(cond: string, a: string, b: string, label?: string): string {
    return this.value('select', {}, { cond, a, b }, label ?? 'Select');
  }

  dutchBounty(min: string, max: string, duration: string, label = 'Dutch bounty', readySlot?: string): string {
    const explicitReadySlot = readySlot !== undefined;
    return this.value('dutchBounty', { explicitReadySlot }, { min, max, duration, ...(explicitReadySlot ? { readySlot } : {}) }, label);
  }

  math(op: MathOp, a: string, b?: string, label?: string, extra: NodeConfig = {}, c?: string): string {
    return this.value('math', { op, ...extra }, { a, b, c }, label);
  }

  cmp(op: CompareOp, a: string, b: string, label?: string): string {
    return this.value('compare', { op }, { a, b }, label);
  }

  parts(specs: PartSpec[]): { parts: DataPartConfig[]; inputs: Record<string, string> } {
    const parts: DataPartConfig[] = [];
    const inputs: Record<string, string> = {};
    specs.forEach((s, i) => {
      if ('lit' in s) parts.push({ kind: 'literal', hex: typeof s.lit === 'string' ? s.lit : hexEncode(s.lit), label: s.label });
      else {
        const port = `p${i}`;
        parts.push({ kind: 'encoded', encoding: s.enc, port, label: s.label });
        inputs[port] = s.value;
      }
    });
    return { parts, inputs };
  }

  // --- statements ---

  stmt(kind: NodeKind, config: NodeConfig, inputs: Record<string, string | undefined> = {}, label?: string): string {
    const id = this.node(kind, config, label);
    this.wireAll(id, inputs);
    return this.chain(id);
  }

  require(cond: string, label: string): string {
    return this.stmt('require', { message: label }, { cond }, label);
  }

  let(name: string, value: string, label?: string): string {
    return this.stmt('let', { name }, { value }, label ?? `let ${name}`);
  }

  assign(variable: string, value: string, label?: string): string {
    return this.stmt('assign', { variable }, { value }, label ?? 'Assign');
  }

  breakIf(cond: string, label: string): string {
    return this.stmt('breakIf', {}, { cond }, label);
  }

  guard(group: string, signer: string, allowed: string[], label = 'Guard signer group', extra: NodeConfig = {}): string {
    return this.stmt('guardSignerGroup', { group, signer, allowed, ...extra }, {}, label);
  }

  invoke(input: {
    program: string;
    accounts: CpiAccountConfig[];
    data: PartSpec[];
    group?: string;
    when?: string;
    instruction?: string;
    label: string;
  }): string {
    const { parts, inputs } = this.parts(input.data);
    return this.stmt(
      'invokeCpi',
      { program: input.program, accounts: input.accounts, parts, group: input.group, instruction: input.instruction },
      { ...inputs, when: input.when },
      input.label,
    );
  }

  invokeVault(input: {
    program: string;
    accounts: CpiAccountConfig[];
    data: PartSpec[];
    group?: string;
    when?: string;
    instruction?: string;
    label: string;
  }): string {
    const { parts, inputs } = this.parts(input.data);
    return this.stmt(
      'invokeVaultSigned',
      { program: input.program, accounts: input.accounts, parts, group: input.group, instruction: input.instruction },
      { ...inputs, when: input.when },
      input.label,
    );
  }

  emit(data: PartSpec[], label = 'Emit log'): string {
    const { parts, inputs } = this.parts(data);
    return this.stmt('emit', { parts }, inputs, label);
  }

  setReturnData(data: PartSpec[], label = 'Set return data'): string {
    const { parts, inputs } = this.parts(data);
    return this.stmt('setReturnData', { parts }, inputs, label);
  }

  sha256(data: PartSpec[], label = 'SHA-256'): string {
    const { parts, inputs } = this.parts(data);
    return this.value('sha256', { parts }, inputs, label);
  }

  ifElse(cond: string, thenFn: () => void, elseFn?: () => void, label = 'If / Else'): string {
    const id = this.node('ifElse', {}, label);
    this.wire(cond, id, 'cond');
    this.chain(id);
    this.cursor = { node: id, port: 'then' };
    thenFn();
    if (elseFn) {
      this.cursor = { node: id, port: 'else' };
      elseFn();
    }
    this.cursor = { node: id, port: 'next' };
    return id;
  }

  forEach(body: () => void, label = 'For each batch row'): string {
    const id = this.node('forEach', {}, label);
    this.chain(id);
    this.cursor = { node: id, port: 'body' };
    body();
    this.cursor = { node: id, port: 'next' };
    return id;
  }

  repeat(count: string, maxPasses: number, body: () => void, label = 'Repeat'): string {
    const id = this.node('repeat', { maxPasses }, label);
    this.wire(count, id, 'count');
    this.chain(id);
    this.cursor = { node: id, port: 'body' };
    body();
    this.cursor = { node: id, port: 'next' };
    return id;
  }

  build(layout = true): StudioGraph {
    return layout ? autoLayout(this.graph) : this.graph;
  }
}
