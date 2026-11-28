/**
 * `StudioGraph` — the editable visual flowchart model behind Ballista Studio.
 *
 * A graph is a set of typed nodes plus typed edges:
 * - **Control edges** (`control`, `then`, `else`, `body`) chain statement blocks top-to-bottom,
 *   Scratch-style, starting at the single `entry` node.
 * - **Data edges** (`data`) wire a producer's `out` port into a consumer's named input port.
 *
 * Value (data) blocks may either float (evaluated lazily at their first use) or be dropped into the
 * control chain, in which case they are evaluated exactly at that point and the value is snapshotted
 * (e.g. "token balance before the swap").
 */

import type { DataEncodingName, InputTypeName, ReadTypeName } from '../bvm2/constants.js';

export type ValueType = 'bool' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bytes';

export type NodeCategory = 'flow' | 'accounts' | 'inputs' | 'logic' | 'control' | 'security' | 'vault' | 'cpi';

export type NodeKind =
  | 'entry'
  | 'loadInput'
  | 'const'
  | 'readAccount'
  | 'accountMeta'
  | 'readBytes'
  | 'sliceBytes'
  | 'bytesLen'
  | 'math'
  | 'compare'
  | 'select'
  | 'clock'
  | 'sha256'
  | 'verifyMerkle'
  | 'derivePda'
  | 'ixIntrospect'
  | 'let'
  | 'assign'
  | 'revalidateAccount'
  | 'require'
  | 'ifElse'
  | 'forEach'
  | 'repeat'
  | 'breakIf'
  | 'guardSignerGroup'
  | 'invokeCpi'
  | 'invokeVaultSigned'
  | 'readBoundParam'
  | 'readGrantState'
  | 'writeGrantState'
  | 'grantMeta'
  | 'dutchBounty'
  | 'captureReturnData'
  | 'emit'
  | 'setReturnData';

export type EdgeKind = 'control' | 'then' | 'else' | 'body' | 'data';

/** A literal or register-encoded part of CPI data / SHA-256 preimage / emit / return data / PDA seeds. */
export type DataPartConfig =
  | { kind: 'literal'; hex: string; label?: string }
  | { kind: 'encoded'; encoding: DataEncodingName; port: string; label?: string };

export type MathOp =
  | 'add'
  | 'sub'
  | 'mul'
  | 'div'
  | 'rem'
  | 'min'
  | 'max'
  | 'shl'
  | 'shr'
  | 'bitAnd'
  | 'bitOr'
  | 'bitXor'
  | 'and'
  | 'or'
  | 'not'
  | 'neg'
  | 'abs'
  | 'cast'
  | 'mulDiv'
  | 'pow10'
  | 'signedDelta';

export type CompareOp = 'eq' | 'ne' | 'lt' | 'lte' | 'gt' | 'gte';

export type AccountMetaField = 'key' | 'owner' | 'lamports' | 'dataLen' | 'isEmpty' | 'isWritable' | 'loopIndex' | 'groupLen';

export type GrantMetaField = 'owner' | 'delegate' | 'caller' | 'readySlot' | 'expiryTs' | 'runsUsed' | 'maxRuns';

export type IxIntrospectOp = 'count' | 'currentIndex' | 'program' | 'accountCount' | 'accountKey' | 'accountFlags' | 'dataLength' | 'read';

export interface CpiAccountConfig {
  account: string;
  signer?: boolean;
  vaultSigner?: boolean;
  writable?: boolean;
  dynamicWritable?: boolean;
}

/** Per-kind node configuration. All fields are optional so in-progress edits never crash. */
export interface NodeConfig {
  // loadInput
  input?: string;
  // const
  valueType?: ValueType;
  value?: string;
  /** Human-formatted value shown on the card, e.g. `0.5 SOL` or `25,000 USDC`. */
  displayValue?: string;
  // compare / math inline right-hand operand (used only while port `b` is unwired)
  /** Literal right-hand value (decimal / 0x hex / bool / base58); compiles to `IMM_RHS` when it fits. */
  rhsValue?: string;
  /** Display label / unit for `rhsValue`, e.g. `60 sec`, `50 bps`, `0.5 SOL`. */
  rhsLabel?: string;
  // readAccount / accountMeta / revalidate / guard / invoke program / pda program / ix sysvar
  account?: string;
  offset?: number;
  readType?: ReadTypeName | 'bytes';
  length?: number;
  field?: AccountMetaField;
  /** Human field name resolved from a known layout (e.g. `PriceUpdateV2.price`). */
  fieldLabel?: string;
  group?: string;
  // math / compare
  op?: MathOp | CompareOp | IxIntrospectOp;
  castTo?: 'u64' | 'i64' | 'u128' | 'i128';
  rounding?: 'down' | 'up';
  pow10Type?: 'u64' | 'u128';
  deltaTarget?: 'i64' | 'i128';
  // clock
  clockField?: 'slot' | 'unixTimestamp' | 'epoch';
  // parts (sha256 / derivePda / invokeCpi / emit / setReturnData)
  parts?: DataPartConfig[];
  // verifyMerkle
  merkleMode?: 'sorted' | 'positional';
  // derivePda
  program?: string;
  withBump?: boolean;
  // ixIntrospect
  sysvar?: string;
  index?: number;
  position?: number;
  // let / assign
  name?: string;
  variable?: string;
  // require / breakIf / labels
  message?: string;
  // repeat
  maxPasses?: number;
  // guardSignerGroup
  signer?: string;
  allowed?: string[];
  requireSortedUnique?: boolean;
  allowSignerWritable?: boolean;
  // invokeCpi
  accounts?: CpiAccountConfig[];
  /** Resolved instruction name (e.g. `route`, `transfer`) for display/explanation. */
  instruction?: string;
  // captureReturnData
  expectedProgram?: string;
  // Phase 2 grantMeta / dutchBounty
  grantField?: GrantMetaField;
  explicitReadySlot?: boolean;
  // forEach / repeat loop carry hint (informational; carry is derived automatically)
  note?: string;
}

export interface StudioNode {
  id: string;
  kind: NodeKind;
  label: string;
  x: number;
  y: number;
  config: NodeConfig;
  category: NodeCategory;
  /** Free-form comment displayed under the node title. */
  comment?: string;
}

export interface StudioEdge {
  id: string;
  fromNode: string;
  fromPort: string;
  toNode: string;
  toPort: string;
  kind: EdgeKind;
}

export interface StudioAccount {
  id: string;
  name: string;
  /** `fixed` accounts appear once; `row` accounts repeat once per batch iteration. */
  kind: 'fixed' | 'row';
  signer: boolean;
  /** Phase 2: fixed account must equal the active PolicyVault PDA (signed via `OP_INVOKE_VAULT_SIGNED`). */
  vaultSigner?: boolean;
  writable: boolean;
  executable: boolean;
  dynamicWritable: boolean;
  strictReadonly: boolean;
  /** Base58 address pin. */
  address?: string;
  /** Base58 owner pins (`ownerB` requires `ownerA`). */
  ownerA?: string;
  ownerB?: string;
  minDataLen: number;
  discOffset: number;
  /** Discriminator / prefix pin (hex, 1..=8 bytes) or empty. */
  discHex: string;
  /** Registry preset key this account was created from (display only). */
  preset?: string;
  description?: string;
}

export interface StudioInput {
  id: string;
  name: string;
  kind: 'fixed' | 'row';
  type: InputTypeName;
  /** Required for `bytes` inputs (`1..=1024`). */
  maxLen?: number;
  description?: string;
}

export interface StudioAccountGroup {
  id: string;
  name: string;
  description?: string;
}

export type StudioPostConditionKind =
  | 'solMinDelta'
  | 'solMaxDebit'
  | 'tokenMinDelta'
  | 'tokenMaxDebit'
  | 'tokenAuthorityUnchanged'
  | 'accountOwnerIs'
  | 'accountDataEq';

export interface StudioPostCondition {
  id: string;
  kind: StudioPostConditionKind;
  /** A fixed account name, or a numeric runtime account index (as a string or number). */
  account: string | number;
  /** Decimal amount for delta / debit kinds. */
  amount?: string;
  /** Base58 owner for `accountOwnerIs`. */
  owner?: string;
  /** Data offset for `accountDataEq`. */
  offset?: number;
  /** Expected bytes (hex) for `accountDataEq`. */
  expectedHex?: string;
  note?: string;
}

export interface StudioTemplateMeta {
  id: string;
  name: string;
  description: string;
  immutable: boolean;
  emitEvent: boolean;
  /** Number of row accounts per batch iteration (`0` disables batching). Kept in sync with row accounts. */
  batchStride: number;
  batchMinIterations: number;
  batchMaxIterations: number;
}

export interface StudioGraph {
  meta: StudioTemplateMeta;
  accounts: StudioAccount[];
  inputs: StudioInput[];
  accountGroups: StudioAccountGroup[];
  nodes: StudioNode[];
  edges: StudioEdge[];
  postConditions: StudioPostCondition[];
}

// --- Port model ----------------------------------------------------------------------------------

export type PortDirection = 'in' | 'out';
export type PortKind = 'control' | 'data';

export interface PortSpec {
  name: string;
  direction: PortDirection;
  kind: PortKind;
  /** Edge kind produced by an outgoing control port. */
  edgeKind?: EdgeKind;
  label: string;
  optional?: boolean;
}

export const CONTROL_IN = 'in';
export const CONTROL_NEXT = 'next';
export const DATA_OUT = 'out';

/** Kinds that are statements (live in the control chain and produce no value). */
export const STATEMENT_KINDS: ReadonlySet<NodeKind> = new Set<NodeKind>([
  'entry',
  'assign',
  'revalidateAccount',
  'require',
  'ifElse',
  'forEach',
  'repeat',
  'breakIf',
  'guardSignerGroup',
  'invokeCpi',
  'invokeVaultSigned',
  'writeGrantState',
  'emit',
  'setReturnData',
]);

/** Kinds that produce a value on `out` (may float or sit in the control chain). */
export const VALUE_KINDS: ReadonlySet<NodeKind> = new Set<NodeKind>([
  'loadInput',
  'const',
  'readAccount',
  'accountMeta',
  'readBytes',
  'sliceBytes',
  'bytesLen',
  'math',
  'compare',
  'select',
  'clock',
  'sha256',
  'verifyMerkle',
  'derivePda',
  'ixIntrospect',
  'let',
  'readBoundParam',
  'readGrantState',
  'grantMeta',
  'dutchBounty',
  'captureReturnData',
]);

/** Value kinds that must sit in the control chain (they are evaluated at a point in time). */
export const CHAIN_REQUIRED_KINDS: ReadonlySet<NodeKind> = new Set<NodeKind>(['let', 'captureReturnData']);

export function isStatementKind(kind: NodeKind): boolean {
  return STATEMENT_KINDS.has(kind);
}

export function isValueKind(kind: NodeKind): boolean {
  return VALUE_KINDS.has(kind);
}

export function nodeCategory(kind: NodeKind): NodeCategory {
  switch (kind) {
    case 'entry':
      return 'flow';
    case 'readAccount':
    case 'accountMeta':
    case 'revalidateAccount':
      return 'accounts';
    case 'loadInput':
    case 'const':
      return 'inputs';
    case 'math':
    case 'compare':
    case 'select':
    case 'readBytes':
    case 'sliceBytes':
    case 'bytesLen':
    case 'let':
    case 'assign':
      return 'logic';
    case 'ifElse':
    case 'forEach':
    case 'repeat':
    case 'breakIf':
    case 'require':
      return 'control';
    case 'clock':
    case 'sha256':
    case 'verifyMerkle':
    case 'derivePda':
    case 'ixIntrospect':
    case 'guardSignerGroup':
      return 'security';
    case 'invokeVaultSigned':
    case 'readBoundParam':
    case 'readGrantState':
    case 'writeGrantState':
    case 'grantMeta':
    case 'dutchBounty':
      return 'vault';
    case 'invokeCpi':
    case 'captureReturnData':
    case 'emit':
    case 'setReturnData':
      return 'cpi';
  }
}

/** Ports for encoded data parts (`p0`, `p1`, …). */
export function partPorts(config: NodeConfig): PortSpec[] {
  return (config.parts ?? [])
    .filter((p): p is Extract<DataPartConfig, { kind: 'encoded' }> => p.kind === 'encoded')
    .map((p) => ({ name: p.port, direction: 'in' as const, kind: 'data' as const, label: p.label ?? `${p.encoding}` }));
}

/** Returns the full port list of a node (depends on its config). */
export function nodePorts(node: Pick<StudioNode, 'kind' | 'config'>): PortSpec[] {
  const cin: PortSpec = { name: CONTROL_IN, direction: 'in', kind: 'control', label: '' };
  const cnext: PortSpec = { name: CONTROL_NEXT, direction: 'out', kind: 'control', edgeKind: 'control', label: 'next' };
  const out: PortSpec = { name: DATA_OUT, direction: 'out', kind: 'data', label: 'value' };
  const d = (name: string, label: string, optional = false): PortSpec => ({ name, direction: 'in', kind: 'data', label, optional });
  const c = node.config;
  switch (node.kind) {
    case 'entry':
      return [cnext];
    case 'loadInput':
    case 'const':
    case 'clock':
      return [cin, cnext, out];
    case 'readAccount':
      return [cin, cnext, d('offset', 'dyn offset', true), ...(c.readType === 'bytes' ? [d('length', 'dyn length', true)] : []), out];
    case 'accountMeta':
      return [cin, cnext, out];
    case 'readBytes':
      return [cin, cnext, d('bytes', 'bytes'), d('offset', 'dyn offset', true), out];
    case 'sliceBytes':
      return [cin, cnext, d('bytes', 'bytes'), d('offset', 'dyn offset', true), d('length', 'dyn length', true), out];
    case 'bytesLen':
      return [cin, cnext, d('bytes', 'bytes'), out];
    case 'math': {
      const op = (c.op as MathOp | undefined) ?? 'add';
      if (op === 'not' || op === 'neg' || op === 'abs' || op === 'cast' || op === 'pow10') return [cin, cnext, d('a', op === 'pow10' ? 'exponent' : 'value'), out];
      if (op === 'mulDiv') return [cin, cnext, d('a', 'a'), d('b', 'b'), d('c', 'divisor'), out];
      if (op === 'signedDelta') return [cin, cnext, d('a', 'after'), d('b', 'before'), out];
      return [cin, cnext, d('a', 'a'), d('b', 'b'), out];
    }
    case 'compare':
      return [cin, cnext, d('a', 'a'), d('b', 'b'), out];
    case 'select':
      return [cin, cnext, d('cond', 'if'), d('a', 'then'), d('b', 'else'), out];
    case 'sha256':
      return [cin, cnext, ...partPorts(c), out];
    case 'verifyMerkle':
      return [cin, cnext, d('leaf', 'leaf'), d('root', 'root'), d('proof', 'proof'), out];
    case 'derivePda':
      return [cin, cnext, ...partPorts(c), ...(c.withBump ? [d('bump', 'bump')] : []), out];
    case 'ixIntrospect': {
      const op = (c.op as IxIntrospectOp | undefined) ?? 'count';
      const ports: PortSpec[] = [cin, cnext];
      if (op !== 'count' && op !== 'currentIndex') ports.push(d('index', 'ix index', true));
      if (op === 'accountKey' || op === 'accountFlags') ports.push(d('position', 'position', true));
      if (op === 'read') {
        ports.push(d('offset', 'offset', true));
        if (c.readType === 'bytes') ports.push(d('length', 'dyn length', true));
      }
      ports.push(out);
      return ports;
    }
    case 'let':
      return [cin, cnext, d('value', 'value'), out];
    case 'assign':
      return [cin, cnext, d('value', 'value')];
    case 'revalidateAccount':
    case 'guardSignerGroup':
      return [cin, cnext];
    case 'require':
    case 'breakIf':
      return [cin, cnext, d('cond', 'condition')];
    case 'ifElse':
      return [
        cin,
        d('cond', 'condition'),
        { name: 'then', direction: 'out', kind: 'control', edgeKind: 'then', label: 'then' },
        { name: 'else', direction: 'out', kind: 'control', edgeKind: 'else', label: 'else' },
        cnext,
      ];
    case 'forEach':
      return [cin, { name: 'body', direction: 'out', kind: 'control', edgeKind: 'body', label: 'each row' }, cnext];
    case 'repeat':
      return [cin, d('count', 'count'), { name: 'body', direction: 'out', kind: 'control', edgeKind: 'body', label: 'body' }, cnext];
    case 'invokeCpi':
    case 'invokeVaultSigned':
      return [cin, cnext, d('when', 'when', true), ...partPorts(c)];
    case 'readBoundParam':
      return [cin, cnext, d('offset', 'dyn offset', true), ...(c.readType === 'bytes' ? [d('length', 'dyn length', true)] : []), out];
    case 'readGrantState':
    case 'grantMeta':
      return [cin, cnext, out];
    case 'writeGrantState':
      return [cin, cnext, d('value', 'value')];
    case 'dutchBounty':
      return [cin, cnext, d('min', 'min bounty'), d('max', 'max bounty'), d('duration', 'duration slots'), ...(c.explicitReadySlot ? [d('readySlot', 'ready slot')] : []), out];
    case 'captureReturnData':
      return [cin, cnext, out];
    case 'emit':
    case 'setReturnData':
      return [cin, cnext, ...partPorts(c)];
  }
}

export function findPort(node: Pick<StudioNode, 'kind' | 'config'>, name: string, direction: PortDirection): PortSpec | undefined {
  return nodePorts(node).find((p) => p.name === name && p.direction === direction);
}

/** Display metadata for every block in the palette. */
export interface BlockDefinition {
  kind: NodeKind;
  title: string;
  category: NodeCategory;
  opcode: string;
  description: string;
  keywords: string;
  defaults: () => NodeConfig;
}

export const CATEGORY_INFO: Readonly<Record<NodeCategory, { title: string; color: string }>> = {
  flow: { title: 'Start', color: 'slate' },
  accounts: { title: 'Accounts & Reads', color: 'emerald' },
  inputs: { title: 'Inputs & Constants', color: 'cyan' },
  logic: { title: 'Math & Logic', color: 'violet' },
  control: { title: 'Control Flow', color: 'amber' },
  security: { title: 'Security & Crypto', color: 'rose' },
  vault: { title: 'Policy Vault & Grant', color: 'teal' },
  cpi: { title: 'CPI & Outputs', color: 'blue' },
};

export const BLOCK_DEFINITIONS: readonly BlockDefinition[] = [
  { kind: 'loadInput', title: 'Load Input', category: 'inputs', opcode: 'LOAD_INPUT', description: 'Read a caller-supplied run input (fixed or per-row).', keywords: 'input argument parameter amount', defaults: () => ({ input: '' }) },
  { kind: 'const', title: 'Constant', category: 'inputs', opcode: 'CONST', description: 'A literal bool / integer / pubkey / bytes value baked into the template.', keywords: 'literal number pubkey bytes', defaults: () => ({ valueType: 'u64', value: '0' }) },
  { kind: 'readAccount', title: 'Read Account Data', category: 'accounts', opcode: 'READ_ACCOUNT', description: 'Read a typed field from an account’s data at an offset.', keywords: 'balance field oracle price data', defaults: () => ({ account: '', offset: 0, readType: 'u64' }) },
  { kind: 'accountMeta', title: 'Account Meta', category: 'accounts', opcode: 'ACCOUNT_META', description: 'Key, owner, lamports, data length, emptiness, writability, loop index or group length.', keywords: 'lamports owner key len loop index group', defaults: () => ({ account: '', field: 'lamports' }) },
  { kind: 'revalidateAccount', title: 'Revalidate Account', category: 'accounts', opcode: 'REVALIDATE_ACCOUNT', description: 'Re-run the account’s owner / length / discriminator constraints mid-run (anti-TOCTOU).', keywords: 'toctou recheck constraint', defaults: () => ({ account: '' }) },
  { kind: 'readBytes', title: 'Read From Bytes', category: 'logic', opcode: 'READ_BYTES', description: 'Decode a scalar from a byte string at an offset.', keywords: 'decode parse bytes field', defaults: () => ({ offset: 0, readType: 'u64' }) },
  { kind: 'sliceBytes', title: 'Slice Bytes', category: 'logic', opcode: 'SLICE_BYTES', description: 'Zero-copy sub-slice of a byte string.', keywords: 'substring slice', defaults: () => ({ offset: 0, length: 1 }) },
  { kind: 'bytesLen', title: 'Bytes Length', category: 'logic', opcode: 'BYTES_LEN', description: 'Length of a byte string.', keywords: 'length size', defaults: () => ({}) },
  { kind: 'math', title: 'Math', category: 'logic', opcode: 'ALU_64 / ALU_128', description: 'Checked integer arithmetic, bit ops, casts, mul-div, pow10, signed delta.', keywords: 'add subtract multiply divide min max cast delta', defaults: () => ({ op: 'add' }) },
  { kind: 'compare', title: 'Compare', category: 'logic', opcode: 'CMP_64 / CMP_128 / EQ_FIXED', description: 'Compare two values producing a boolean.', keywords: 'equal less greater check', defaults: () => ({ op: 'lte' }) },
  { kind: 'select', title: 'Select', category: 'logic', opcode: 'SELECT', description: 'Branch-free choice: cond ? a : b.', keywords: 'ternary choose', defaults: () => ({}) },
  { kind: 'let', title: 'Variable', category: 'logic', opcode: 'MOVE', description: 'Declare a named variable (assignable later, carried across loops).', keywords: 'let var accumulator total carry', defaults: () => ({ name: 'total' }) },
  { kind: 'assign', title: 'Assign Variable', category: 'logic', opcode: 'MOVE', description: 'Update a variable (e.g. accumulate inside a loop).', keywords: 'set update accumulate', defaults: () => ({ variable: '' }) },
  { kind: 'require', title: 'Require', category: 'control', opcode: 'REQUIRE', description: 'Abort the whole transaction unless the condition is true.', keywords: 'assert guard check', defaults: () => ({ message: '' }) },
  { kind: 'ifElse', title: 'If / Else', category: 'control', opcode: 'IF / ELSE / ENDIF', description: 'Structured branch (max nesting depth 4).', keywords: 'branch conditional', defaults: () => ({}) },
  { kind: 'forEach', title: 'For Each Row', category: 'control', opcode: 'FOREACH', description: 'Iterate caller-supplied batch rows.', keywords: 'loop batch rows iterate', defaults: () => ({}) },
  { kind: 'repeat', title: 'Repeat', category: 'control', opcode: 'REPEAT', description: 'Bounded counted loop (max passes 1..255).', keywords: 'loop count times', defaults: () => ({ maxPasses: 4 }) },
  { kind: 'breakIf', title: 'Break If', category: 'control', opcode: 'BREAK_IF', description: 'Exit the enclosing loop early.', keywords: 'stop exit loop', defaults: () => ({}) },
  { kind: 'clock', title: 'Clock', category: 'security', opcode: 'CLOCK', description: 'Slot, unix timestamp or epoch (clock-tainted!).', keywords: 'time deadline slot timestamp', defaults: () => ({ clockField: 'unixTimestamp' }) },
  { kind: 'sha256', title: 'SHA-256', category: 'security', opcode: 'SHA256', description: 'Hash encoded parts into a 32-byte commitment.', keywords: 'hash commitment leaf', defaults: () => ({ parts: [] }) },
  { kind: 'verifyMerkle', title: 'Verify Merkle Proof', category: 'security', opcode: 'VERIFY_MERKLE', description: 'Zero-rent allowlist membership proof against a pinned root.', keywords: 'allowlist proof root', defaults: () => ({ merkleMode: 'sorted' }) },
  { kind: 'derivePda', title: 'Derive PDA', category: 'security', opcode: 'DERIVE_PDA / CREATE_PDA', description: 'Derive a program-derived address from seeds.', keywords: 'pda seeds address', defaults: () => ({ program: '', parts: [] }) },
  { kind: 'ixIntrospect', title: 'Instruction Introspection', category: 'security', opcode: 'IX_META / IX_READ', description: 'Inspect sibling instructions via the Instructions sysvar (Ed25519 RFQ, sandwich checks).', keywords: 'sysvar ed25519 signature instruction', defaults: () => ({ sysvar: '', op: 'currentIndex' }) },
  { kind: 'guardSignerGroup', title: 'Guard Signer Group', category: 'security', opcode: 'GUARD_SIGNER_GROUP', description: 'Anti-drain scan: no writable group member may be (or be owned/delegated by) the signer.', keywords: 'anti-drain scan group signer', defaults: () => ({ group: '', signer: '', allowed: [] }) },
  { kind: 'invokeVaultSigned', title: 'Invoke Vault Signed', category: 'vault', opcode: 'INVOKE_VAULT_SIGNED', description: 'Call a pinned program signed by the PolicyVault PDA (RunAsGrant only, requires CAP_VAULT_ELIGIBLE).', keywords: 'vault pda cpi grant signed transfer swap', defaults: () => ({ program: '', accounts: [], parts: [] }) },
  { kind: 'readBoundParam', title: 'Read Bound Param', category: 'vault', opcode: 'READ_BOUND_PARAM', description: 'Read a hash-committed parameter from grant.bound_params (RunAsGrant only).', keywords: 'bound param grant policy limit cap feed', defaults: () => ({ offset: 0, readType: 'u64' }) },
  { kind: 'readGrantState', title: 'Read Grant State', category: 'vault', opcode: 'READ_GRANT_STATE', description: 'Read a typed scalar from the Grant account’s 0..128 B inline state.', keywords: 'grant state spent window counter daily', defaults: () => ({ offset: 0, readType: 'u64' }) },
  { kind: 'writeGrantState', title: 'Write Grant State', category: 'vault', opcode: 'WRITE_GRANT_STATE', description: 'Persist a typed scalar into the Grant account’s inline state (flushed before post-conditions).', keywords: 'grant state write update spent window', defaults: () => ({ offset: 0, readType: 'u64' }) },
  { kind: 'grantMeta', title: 'Grant Meta', category: 'vault', opcode: 'GRANT_META', description: 'Read active Grant metadata: owner, delegate, caller, ready_slot, expiry_ts, runs_used, max_runs.', keywords: 'grant owner delegate caller slot expiry runs', defaults: () => ({ grantField: 'owner' }) },
  { kind: 'dutchBounty', title: 'Dutch Bounty', category: 'vault', opcode: 'DUTCH_BOUNTY', description: 'Compute a linear slot-ramped solver bounty from min..max over duration slots (clock-tainted).', keywords: 'dutch auction solver bounty intent reward', defaults: () => ({ explicitReadySlot: false }) },
  { kind: 'invokeCpi', title: 'Invoke CPI', category: 'cpi', opcode: 'INVOKE', description: 'Call another program with declared accounts and encoded data.', keywords: 'call cpi swap transfer program', defaults: () => ({ program: '', accounts: [], parts: [] }) },
  { kind: 'captureReturnData', title: 'Capture Return Data', category: 'cpi', opcode: 'CAPTURE_RETURN_DATA', description: 'Read return data from the last (or a pinned) CPI.', keywords: 'return result output', defaults: () => ({ expectedProgram: '' }) },
  { kind: 'emit', title: 'Emit Log', category: 'cpi', opcode: 'EMIT', description: 'Emit a tagged program-data log.', keywords: 'log event', defaults: () => ({ parts: [{ kind: 'literal', hex: '45564e54', label: 'tag "EVNT"' }] }) },
  { kind: 'setReturnData', title: 'Set Return Data', category: 'cpi', opcode: 'SET_RETURN_DATA', description: 'Set this run’s return data (once, outside loops, no CPI after).', keywords: 'return output result', defaults: () => ({ parts: [] }) },
];

export function blockDefinition(kind: NodeKind): BlockDefinition | undefined {
  return BLOCK_DEFINITIONS.find((b) => b.kind === kind);
}

export function defaultNodeLabel(kind: NodeKind): string {
  if (kind === 'entry') return 'When Run';
  return blockDefinition(kind)?.title ?? kind;
}

/** Creates an empty graph containing only an entry node. */
export function emptyGraph(name = 'Untitled Template'): StudioGraph {
  return {
    meta: { id: 'untitled', name, description: '', immutable: true, emitEvent: false, batchStride: 0, batchMinIterations: 0, batchMaxIterations: 0 },
    accounts: [],
    inputs: [],
    accountGroups: [],
    nodes: [{ id: 'entry', kind: 'entry', label: 'When Run', x: 80, y: 60, config: {}, category: 'flow' }],
    edges: [],
    postConditions: [],
  };
}

export function cloneGraph(g: StudioGraph): StudioGraph {
  return JSON.parse(JSON.stringify(g)) as StudioGraph;
}
