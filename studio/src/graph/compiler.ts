/**
 * `compileGraphToBvm2` — compiles a `StudioGraph` into byte-exact `BVM2` bytecode.
 *
 * Pipeline:
 * 1. Index the graph, resolve account / input / group declarations into wire refs.
 * 2. Walk the control chain from the entry block, lowering statements and (lazily or at their
 *    chain position) value blocks into a structured IR over *virtual registers*.
 * 3. Linearize the IR (computing `IF`/`ELSE` skips and loop body word counts).
 * 4. Linear-scan register allocation per bank honoring the verifier's loop partitioning: values
 *    live across a loop land in `0..carry_limit`, loop-local values in `carry_limit..regs`.
 * 5. Encode all 10 sections, run the full static verifier and build the 128-byte header + trailer.
 *
 * Never throws: incomplete graphs produce diagnostics pointing at the offending `nodeId`.
 */

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  ALU_FLAG_IMM_RHS,
  BANK_BYTES,
  BANK_LIMITS,
  BANK_NAMES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  type Bank,
  CMP_FLAG_BOOL,
  CMP_FLAG_IMM_RHS,
  CMP_FLAG_SIGNED,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  DATA_ENCODING_KINDS,
  DATA_LITERAL,
  DATA_REG_BYTES,
  type DataEncodingName,
  dataSegmentRegSpec,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  EQ_FIXED_FLAG_BYTES,
  EQ_FIXED_FLAG_NE,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
  INPUT_BYTES,
  INPUT_TYPE_CODES,
  INSTRUCTIONS_SYSVAR_ID,
  inputTypeRegType,
  ITERATION_ACCOUNT_BIT,
  MAX_ACCOUNT_GROUPS,
  MAX_BATCH_STRIDE,
  MAX_BOUND_PARAMS_BYTES,
  MAX_CPI_ACCOUNTS,
  MAX_CPI_DATA_LEN,
  MAX_DISC_LEN,
  MAX_GRANT_STATE_LEN,
  MAX_IF_DEPTH,
  MAX_INPUT_BYTES,
  MAX_LOOPS,
  MAX_OUTPUT_SEGMENTS,
  MAX_PDA_SEED_LEN,
  MAX_PDA_SEEDS,
  MAX_RETURN_DATA_LEN,
  MAX_ROW_INPUTS,
  MAX_SHA256_SEGMENTS,
  MERKLE_FLAG_POSITIONAL,
  META_GRANT_CALLER,
  META_GRANT_DELEGATE,
  META_GRANT_EXPIRY_TS,
  META_GRANT_MAX_RUNS,
  META_GRANT_OWNER,
  META_GRANT_READY_SLOT,
  META_GRANT_RUNS_USED,
  MIN_EMIT_TAG_LEN,
  MUL_DIV_FLAG_IS_U128,
  MUL_DIV_FLAG_ROUND_UP,
  NO_INDEX,
  OP_ACCOUNT_META,
  OP_ALU_128,
  OP_ALU_64,
  OP_BREAK_IF,
  OP_BYTES_LEN,
  OP_CAPTURE_RETURN_DATA,
  OP_CLOCK,
  OP_CMP_128,
  OP_CMP_64,
  OP_CONST,
  OP_CREATE_PDA,
  OP_DERIVE_PDA,
  OP_DUTCH_BOUNTY,
  OP_ELSE,
  OP_EMIT,
  OP_ENDIF,
  OP_EQ_FIXED,
  OP_FOREACH,
  OP_GUARD_SIGNER_GROUP,
  OP_IF,
  OP_INVOKE,
  OP_INVOKE_VAULT_SIGNED,
  OP_IX_META,
  OP_IX_READ,
  OP_LOAD_INPUT,
  OP_MOVE,
  OP_MUL_DIV,
  OP_POW10,
  OP_READ_ACCOUNT,
  OP_READ_BOUND_PARAM,
  OP_READ_BYTES,
  OP_READ_GRANT_STATE,
  OP_REPEAT,
  OP_REQUIRE,
  OP_REVALIDATE_ACCOUNT,
  OP_SELECT,
  OP_SET_RETURN_DATA,
  OP_SHA256,
  OP_SIGNED_DELTA,
  OP_SLICE_BYTES,
  OP_VERIFY_MERKLE,
  OP_WRITE_GRANT_STATE,
  POW10_FLAG_U128,
  POW10_FLAG_U64,
  PROGRAM_FLAG_EMIT_EVENT,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_KIND_CODES,
  readScalarSpec,
  type RegType,
  regTypeBank,
  RUN_EVENT_TAG_FAMILY,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
  TEMPLATE_FLAG_IMMUTABLE,
} from '../bvm2/constants.js';
import { decodeAddress, hexDecode, hexEncode, indexOfBytes, sha256 } from '../bvm2/crypto.js';
import { disassembleTemplate } from '../bvm2/disassemble.js';
import { encodePostConditionTrailer, type PostCondition } from '../bvm2/trailer.js';
import { type VerifyResult, verifyProgram } from '../bvm2/verify.js';
import {
  type AccountConstraint,
  type CapabilityManifest,
  type CpiAccountRecord,
  type CpiDescriptor,
  encodeProgram,
  encodeTemplateAccountHeader,
  packB4,
  packR3,
  packU16Pair,
  type ParsedProgram,
  parseProgram,
  type SectionLayout,
  sectionLayout,
} from '../bvm2/wire.js';
import type {
  CompareOp,
  DataPartConfig,
  MathOp,
  StudioAccount,
  StudioGraph,
  StudioInput,
  StudioNode,
  StudioPostCondition,
  ValueType,
} from './types.js';
import { CHAIN_REQUIRED_KINDS, defaultNodeLabel, isValueKind } from './types.js';
import { type ConstValue, entryNode, fitsType, type GraphIndex, indexGraph, parseBigInt, parseConstValue } from './util.js';

// --- Public result types --------------------------------------------------------------------------

export interface CompileDiagnostic {
  severity: 'error' | 'warning' | 'info';
  message: string;
  nodeId?: string;
  accountName?: string;
  pc?: number;
}

export interface CompiledCpiInfo {
  index: number;
  nodeId: string;
  program: string;
  instruction?: string;
  label: string;
}

/** Human names for every wire slot — consumed by the NL explainer and code generator. */
export interface CompileNaming {
  fixedAccounts: string[];
  rowAccounts: string[];
  fixedInputs: string[];
  rowInputs: string[];
  groups: string[];
  cpis: CompiledCpiInfo[];
  /** pc -> block label */
  pcLabels: Record<number, string>;
}

export interface CompileResult {
  ok: boolean;
  bytes?: Uint8Array;
  parsed?: ParsedProgram;
  manifest?: CapabilityManifest;
  verify?: VerifyResult;
  disassembly?: string;
  payloadHashHex?: string;
  /** 128-byte `TemplateAccountHeader` v3 (finalized, zero creator) embedding the manifest. */
  headerBytes?: Uint8Array;
  /** Encoded Lighthouse post-condition trailer (if any post-conditions are attached and valid). */
  trailerBytes?: Uint8Array;
  postConditions?: PostCondition[];
  trailerError?: string;
  nodePcMap: Record<string, number[]>;
  pcNodeMap: Record<number, string>;
  errors: CompileDiagnostic[];
  warnings: CompileDiagnostic[];
  sizes?: SectionLayout;
  naming: CompileNaming;
  templateFlags: number;
  /** Effective min data length per account after auto-raising for static reads/discriminators. */
  effectiveMinDataLen: Record<string, number>;
}

// --- IR -------------------------------------------------------------------------------------------

class CompileError extends Error {
  constructor(
    message: string,
    readonly nodeId?: string,
  ) {
    super(message);
  }
}

interface VReg {
  id: number;
  bank: Bank;
  type: RegType;
  len: number;
  loop: number;
  isVar: boolean;
}

type Resolver = (v: VReg) => number;

interface IrInst {
  t: 'inst';
  nodeId?: string;
  len: number;
  reads: VReg[];
  writes: VReg[];
  enc: (R: Resolver) => number[];
}

interface IrIf {
  t: 'if';
  nodeId: string;
  cond: VReg;
  then: IrItem[];
  else: IrItem[];
}

interface IrLoop {
  t: 'loop';
  nodeId: string;
  foreach: boolean;
  count?: VReg;
  maxPasses: number;
  body: IrItem[];
}

type IrItem = IrInst | IrIf | IrLoop;

interface SegIr {
  kind: number;
  reg?: VReg;
  offset: number;
  len: number;
}

interface Scope {
  cache: Map<string, VReg>;
  loopId: number;
}

interface AcctInfo {
  name: string;
  ref: number;
  decl: StudioAccount;
  index: number;
  isRow: boolean;
}

interface InputInfo {
  name: string;
  ref: number;
  decl: StudioInput;
  type: RegType;
  maxLen: number;
  isRow: boolean;
}

interface Operand {
  reg?: VReg;
  imm?: number;
}

const INTEGER_TYPES = new Set<RegType>(['u64', 'i64', 'u128', 'i128']);

/** Suffix of synthetic constant nodes created for inline `rhsValue` operands. */
const RHS_SUFFIX = '::rhs';
const realId = (id: string) => (id.endsWith(RHS_SUFFIX) ? id.slice(0, -RHS_SUFFIX.length) : id);

function words(items: IrItem[]): number {
  let n = 0;
  for (const it of items) {
    if (it.t === 'inst') n += it.len;
    else if (it.t === 'if') n += 1 + words(it.then) + (it.else.length > 0 ? 1 + words(it.else) : 0) + 1;
    else n += (it.foreach ? 1 : 2) + words(it.body);
  }
  return n;
}

// --- Compiler ------------------------------------------------------------------------------------

class GraphCompiler {
  readonly idx: GraphIndex;
  readonly errors: CompileDiagnostic[] = [];
  readonly warnings: CompileDiagnostic[] = [];
  readonly accounts = new Map<string, AcctInfo>();
  readonly inputs = new Map<string, InputInfo>();
  readonly groups = new Map<string, number>();
  readonly fixedAccounts: StudioAccount[];
  readonly rowAccounts: StudioAccount[];
  readonly fixedInputs: StudioInput[];
  readonly rowInputs: StudioInput[];
  readonly constsU64: bigint[] = [];
  readonly pubkeys: Uint8Array[] = [];
  readonly pubkeyIdx = new Map<string, number>();
  blob: number[] = [];
  readonly segments: SegIr[] = [];
  readonly cpis: CpiDescriptor[] = [];
  readonly cpiAccounts: CpiAccountRecord[] = [];
  readonly cpiInfo: CompiledCpiInfo[] = [];
  readonly scopes: Scope[] = [{ cache: new Map(), loopId: -1 }];
  readonly chainNodes = new Set<string>();
  readonly mutableVars = new Set<string>();
  readonly requiredMinLen = new Map<string, number>();
  readonly bytesReads: { nodeId: string; acct: AcctInfo }[] = [];
  readonly typeMemo = new Map<string, RegType>();
  readonly typeVisiting = new Set<string>();
  readonly usedNodes = new Set<string>();
  readonly evaluatedChain = new Set<string>();
  loop: { id: number; kind: 'rows' | 'count' } | undefined;
  loopCounter = 0;
  ifDepth = 0;
  totalLoops = 0;
  vregCounter = 0;
  out: IrItem[] = [];
  hasForEach = false;

  constructor(readonly graph: StudioGraph) {
    this.idx = indexGraph(graph);
    this.fixedAccounts = graph.accounts.filter((a) => a.kind !== 'row');
    this.rowAccounts = graph.accounts.filter((a) => a.kind === 'row');
    this.fixedInputs = graph.inputs.filter((i) => i.kind !== 'row');
    this.rowInputs = graph.inputs.filter((i) => i.kind === 'row');
  }

  error(message: string, nodeId?: string, accountName?: string): void {
    this.errors.push({ severity: 'error', message, nodeId, accountName });
  }

  warn(message: string, nodeId?: string, accountName?: string): void {
    this.warnings.push({ severity: 'warning', message, nodeId, accountName });
  }

  label(nodeId: string | undefined): string {
    if (nodeId?.endsWith(RHS_SUFFIX)) return `${this.label(realId(nodeId))} right-hand value`;
    const n = nodeId ? this.idx.nodeById.get(nodeId) : undefined;
    return n ? `“${n.label || defaultNodeLabel(n.kind)}”` : 'block';
  }

  // --- declarations ---

  declare(): void {
    const names = new Set<string>();
    const meta = this.graph.meta;
    this.fixedAccounts.forEach((a, i) => this.addAccount(a, i, false, names));
    this.rowAccounts.forEach((a, i) => this.addAccount(a, i, true, names));
    if (this.fixedAccounts.length > 64) this.error(`${this.fixedAccounts.length} fixed accounts exceed the 64-account limit`);
    if (this.rowAccounts.length > MAX_BATCH_STRIDE) this.error(`${this.rowAccounts.length} row accounts exceed MAX_BATCH_STRIDE (16)`);
    if (this.rowAccounts.length !== (meta.batchStride || 0) && (meta.batchStride || 0) > 0) {
      this.warn(`Batch stride (${meta.batchStride}) differs from the ${this.rowAccounts.length} declared row accounts; using ${this.rowAccounts.length}.`);
    }
    if (this.rowAccounts.length > 0) {
      if (meta.batchMaxIterations < 1) this.error('Batch is enabled (row accounts declared) but max iterations is 0');
      if (meta.batchMinIterations > meta.batchMaxIterations) this.error('Batch min iterations exceeds max iterations');
      if (this.fixedAccounts.length + this.rowAccounts.length * meta.batchMaxIterations > 64) {
        this.error(`fixed + stride × max iterations = ${this.fixedAccounts.length + this.rowAccounts.length * meta.batchMaxIterations} exceeds 64 runtime accounts`);
      }
    }
    const inputNames = new Set<string>();
    const addInput = (inp: StudioInput, i: number, isRow: boolean) => {
      if (!inp.name) this.error('An input has an empty name');
      if (inputNames.has(inp.name)) this.error(`Duplicate input name “${inp.name}”`);
      inputNames.add(inp.name);
      const code = INPUT_TYPE_CODES[inp.type];
      const type = code ? inputTypeRegType(code) : undefined;
      if (!type) {
        this.error(`Input “${inp.name}” has unknown type ${inp.type}`);
        return;
      }
      let maxLen = 0;
      if (inp.type === 'bytes') {
        maxLen = inp.maxLen ?? 0;
        if (maxLen < 1 || maxLen > MAX_INPUT_BYTES) this.error(`Bytes input “${inp.name}” needs max length 1..=1024`);
      }
      this.inputs.set(inp.name, { name: inp.name, ref: isRow ? ITERATION_ACCOUNT_BIT | i : i, decl: inp, type, maxLen, isRow });
    };
    this.fixedInputs.forEach((x, i) => addInput(x, i, false));
    this.rowInputs.forEach((x, i) => addInput(x, i, true));
    if (this.rowInputs.length > MAX_ROW_INPUTS) this.error(`${this.rowInputs.length} row inputs exceed 8`);
    if (this.rowInputs.length > 0 && this.rowAccounts.length === 0) this.error('Row inputs require batch rows (declare at least one row account)');
    this.graph.accountGroups.forEach((g, i) => {
      if (this.groups.has(g.name)) this.error(`Duplicate account group “${g.name}”`);
      this.groups.set(g.name, i);
    });
    if (this.graph.accountGroups.length > MAX_ACCOUNT_GROUPS) this.error('At most 8 account groups');
  }

  addAccount(a: StudioAccount, i: number, isRow: boolean, names: Set<string>): void {
    if (!a.name) this.error('An account has an empty name', undefined, a.name);
    if (names.has(a.name)) this.error(`Duplicate account name “${a.name}”`, undefined, a.name);
    names.add(a.name);
    const modes = [a.writable, a.dynamicWritable, a.strictReadonly].filter(Boolean).length;
    if (modes > 1) this.error(`Account “${a.name}”: at most one of writable / dynamicWritable / strictReadonly`, undefined, a.name);
    if (a.vaultSigner) {
      if (isRow) this.error(`Account “${a.name}”: vaultSigner is valid on fixed accounts only`, undefined, a.name);
      if (a.signer) this.error(`Account “${a.name}”: vaultSigner and signer are mutually exclusive`, undefined, a.name);
      if (a.executable) this.error(`Account “${a.name}”: vaultSigner and executable are mutually exclusive`, undefined, a.name);
    }
    for (const [label, v] of [['address', a.address], ['ownerA', a.ownerA], ['ownerB', a.ownerB]] as const) {
      if (v) {
        try {
          decodeAddress(v);
        } catch {
          this.error(`Account “${a.name}”: ${label} '${v}' is not a valid base58 address`, undefined, a.name);
        }
      }
    }
    if (a.ownerB && !a.ownerA) this.error(`Account “${a.name}”: ownerB requires ownerA`, undefined, a.name);
    if (a.ownerA && a.ownerB && a.ownerA === a.ownerB) this.error(`Account “${a.name}”: owners must differ`, undefined, a.name);
    if (a.discHex) {
      try {
        const d = hexDecode(a.discHex);
        if (d.length < 1 || d.length > MAX_DISC_LEN) this.error(`Account “${a.name}”: discriminator must be 1..=8 bytes`, undefined, a.name);
      } catch {
        this.error(`Account “${a.name}”: discriminator is not valid hex`, undefined, a.name);
      }
    }
    this.accounts.set(a.name, { name: a.name, ref: isRow ? ITERATION_ACCOUNT_BIT | i : i, decl: a, index: isRow ? this.fixedAccounts.length + i : i, isRow });
  }

  account(name: string | undefined, nodeId: string, what = 'account'): AcctInfo {
    if (!name) throw new CompileError(`${this.label(nodeId)}: choose an ${what}`, nodeId);
    const a = this.accounts.get(name);
    if (!a) throw new CompileError(`${this.label(nodeId)}: unknown ${what} “${name}”`, nodeId);
    if (a.isRow && this.loop?.kind !== 'rows') {
      throw new CompileError(`${this.label(nodeId)}: row account “${name}” can only be used inside a For Each Row loop`, nodeId);
    }
    return a;
  }

  pubkeyIndex(bytes: Uint8Array): number {
    const key = hexEncode(bytes);
    let i = this.pubkeyIdx.get(key);
    if (i === undefined) {
      i = this.pubkeys.length;
      this.pubkeys.push(bytes);
      this.pubkeyIdx.set(key, i);
    }
    return i;
  }

  constIndex(v: bigint): number {
    const u = BigInt.asUintN(64, v);
    let i = this.constsU64.indexOf(u);
    if (i < 0) {
      i = this.constsU64.length;
      this.constsU64.push(u);
    }
    return i;
  }

  blobOffset(bytes: Uint8Array): number {
    if (bytes.length === 0) return 0;
    const existing = indexOfBytes(Uint8Array.from(this.blob), bytes);
    if (existing >= 0) return existing;
    const off = this.blob.length;
    this.blob.push(...bytes);
    return off;
  }

  // --- registers & emission ---

  newReg(type: RegType, len = 0, isVar = false): VReg {
    this.vregCounter += 1;
    return { id: this.vregCounter, bank: regTypeBank(type), type, len, loop: this.loop?.id ?? -1, isVar };
  }

  emit(nodeId: string | undefined, reads: VReg[], writes: VReg[], enc: (R: Resolver) => number[], len: number): void {
    this.out.push({ t: 'inst', nodeId, reads, writes, enc, len });
  }

  lookup(nodeId: string): VReg | undefined {
    for (let i = this.scopes.length - 1; i >= 0; i -= 1) {
      const v = this.scopes[i]!.cache.get(nodeId);
      if (v) return v;
    }
    return undefined;
  }

  cache(nodeId: string, v: VReg): void {
    this.scopes[this.scopes.length - 1]!.cache.set(nodeId, v);
  }

  withScope<T>(fn: () => T): T {
    this.scopes.push({ cache: new Map(), loopId: this.loop?.id ?? -1 });
    try {
      return fn();
    } finally {
      this.scopes.pop();
    }
  }

  withOut(fn: () => void): IrItem[] {
    const saved = this.out;
    const items: IrItem[] = [];
    this.out = items;
    try {
      fn();
    } finally {
      this.out = saved;
    }
    return items;
  }

  // --- static typing ---

  dataSource(nodeId: string, port: string): StudioNode | undefined {
    const e = this.idx.dataIn.get(nodeId)?.get(port);
    if (e) return this.idx.nodeById.get(e.fromNode);
    if (port === 'b') {
      const n = this.idx.nodeById.get(nodeId);
      if (n && (n.kind === 'compare' || n.kind === 'math') && (n.config.rhsValue ?? '').trim() !== '') return this.rhsNode(n);
    }
    return undefined;
  }

  readonly rhsNodes = new Map<string, StudioNode>();

  /** Synthetic constant for an inline `rhsValue` (typed like operand `a`; shifts take a u64). */
  rhsNode(n: StudioNode): StudioNode {
    const id = `${n.id}${RHS_SUFFIX}`;
    const value = (n.config.rhsValue ?? '').trim();
    const cached = this.rhsNodes.get(id);
    if (cached && cached.config.value === value) return cached;
    let valueType: ValueType = 'u64';
    const op = n.config.op;
    if (!(n.kind === 'math' && (op === 'shl' || op === 'shr'))) {
      const a = this.idx.dataIn.get(n.id)?.get('a');
      const an = a ? this.idx.nodeById.get(a.fromNode) : undefined;
      if (an) {
        try {
          valueType = this.typeOf(an) as ValueType;
        } catch {
          valueType = 'u64';
        }
      }
    }
    const synthetic: StudioNode = { id, kind: 'const', label: n.config.rhsLabel || value, x: 0, y: 0, config: { valueType, value }, category: 'inputs' };
    this.rhsNodes.set(id, synthetic);
    return synthetic;
  }

  requireSource(nodeId: string, port: string, what?: string): StudioNode {
    const n = this.dataSource(nodeId, port);
    if (!n) throw new CompileError(`${this.label(nodeId)}: connect the “${what ?? port}” input`, nodeId);
    if (!isValueKind(n.kind)) throw new CompileError(`${this.label(nodeId)}: “${port}” must be wired from a value block`, nodeId);
    return n;
  }

  isConst(n: StudioNode | undefined): boolean {
    return !!n && n.kind === 'const' && !this.chainNodes.has(n.id);
  }

  typeOf(n: StudioNode): RegType {
    const memo = this.typeMemo.get(n.id);
    if (memo) return memo;
    if (this.typeVisiting.has(n.id)) throw new CompileError(`${this.label(n.id)}: dataflow cycle detected`, n.id);
    this.typeVisiting.add(n.id);
    try {
      const t = this.inferType(n);
      this.typeMemo.set(n.id, t);
      return t;
    } finally {
      this.typeVisiting.delete(n.id);
    }
  }

  /** Type of an operand, letting constants adopt the other operand's integer type. */
  binaryType(nodeId: string, a: StudioNode, b: StudioNode | undefined): RegType {
    const ta = this.typeOf(a);
    if (!b) return ta;
    const tb = this.typeOf(b);
    if (ta === tb) return ta;
    if (this.isConst(a) && !this.isConst(b) && INTEGER_TYPES.has(ta) && INTEGER_TYPES.has(tb)) return tb;
    if (this.isConst(b) && INTEGER_TYPES.has(ta) && INTEGER_TYPES.has(tb)) return ta;
    throw new CompileError(`${this.label(nodeId)}: operand types differ (${ta} vs ${tb}); add a Cast`, nodeId);
  }

  inferType(n: StudioNode): RegType {
    const c = n.config;
    switch (n.kind) {
      case 'loadInput': {
        const inp = c.input ? this.inputs.get(c.input) : undefined;
        if (!inp) throw new CompileError(`${this.label(n.id)}: choose an input`, n.id);
        return inp.type;
      }
      case 'const':
        return (c.valueType ?? 'u64') as RegType;
      case 'readAccount':
      case 'readBoundParam':
        if (c.readType === 'bytes') return 'bytes';
        return readScalarSpec(READ_KIND_CODES[c.readType ?? 'u64'])![0];
      case 'readGrantState': {
        if (c.readType === 'bytes') throw new CompileError(`${this.label(n.id)}: Read Grant State decodes scalars / pubkeys only`, n.id);
        return readScalarSpec(READ_KIND_CODES[c.readType ?? 'u64'])![0];
      }
      case 'grantMeta':
        switch (c.grantField ?? 'owner') {
          case 'owner':
          case 'delegate':
          case 'caller':
            return 'pubkey';
          case 'expiryTs':
            return 'i64';
          default:
            return 'u64';
        }
      case 'dutchBounty':
        return 'u64';
      case 'accountMeta':
        switch (c.field ?? 'lamports') {
          case 'key':
          case 'owner':
            return 'pubkey';
          case 'isEmpty':
          case 'isWritable':
            return 'bool';
          default:
            return 'u64';
        }
      case 'readBytes': {
        if (c.readType === 'bytes') throw new CompileError(`${this.label(n.id)}: Read From Bytes decodes scalars only (use Slice Bytes)`, n.id);
        return readScalarSpec(READ_KIND_CODES[c.readType ?? 'u64'])![0];
      }
      case 'sliceBytes':
      case 'captureReturnData':
        return 'bytes';
      case 'bytesLen':
        return 'u64';
      case 'compare':
      case 'verifyMerkle':
        return 'bool';
      case 'select': {
        const a = this.requireSource(n.id, 'a', 'then');
        const b = this.requireSource(n.id, 'b', 'else');
        return this.binaryType(n.id, a, b);
      }
      case 'clock':
        return (c.clockField ?? 'unixTimestamp') === 'unixTimestamp' ? 'i64' : 'u64';
      case 'sha256':
      case 'derivePda':
        return 'pubkey';
      case 'ixIntrospect': {
        const op = c.op ?? 'currentIndex';
        if (op === 'program' || op === 'accountKey') return 'pubkey';
        if (op === 'read') {
          if (c.readType === 'bytes') return 'bytes';
          return readScalarSpec(READ_KIND_CODES[c.readType ?? 'u64'])![0];
        }
        return 'u64';
      }
      case 'let':
        return this.typeOf(this.requireSource(n.id, 'value'));
      case 'math':
        return this.mathType(n);
      default:
        throw new CompileError(`${this.label(n.id)} does not produce a value`, n.id);
    }
  }

  mathType(n: StudioNode): RegType {
    const op = (n.config.op as MathOp | undefined) ?? 'add';
    const a = this.requireSource(n.id, 'a');
    switch (op) {
      case 'not':
        return 'bool';
      case 'neg':
        return this.typeOf(a);
      case 'abs': {
        const t = this.typeOf(a);
        return t === 'i128' ? 'u128' : 'u64';
      }
      case 'cast':
        return n.config.castTo ?? 'u64';
      case 'pow10':
        return n.config.pow10Type ?? 'u128';
      case 'signedDelta': {
        const b = this.requireSource(n.id, 'b', 'before');
        const t = this.binaryType(n.id, a, b);
        if (t === 'u64') return n.config.deltaTarget === 'i128' ? 'i128' : 'i64';
        return 'i128';
      }
      case 'mulDiv':
        return this.binaryType(n.id, a, this.requireSource(n.id, 'b'));
      case 'and':
      case 'or':
        return 'bool';
      case 'shl':
      case 'shr':
        return this.typeOf(a);
      default:
        return this.binaryType(n.id, a, this.requireSource(n.id, 'b'));
    }
  }

  // --- dependency on mutable variables ---

  readonly mutableDepMemo = new Map<string, boolean>();
  dependsOnMutable(n: StudioNode, seen = new Set<string>()): boolean {
    const memo = this.mutableDepMemo.get(n.id);
    if (memo !== undefined) return memo;
    if (seen.has(n.id)) return false;
    seen.add(n.id);
    let r = n.kind === 'let' && this.mutableVars.has(n.id);
    if (!r) {
      const ins = this.idx.dataIn.get(n.id);
      if (ins) {
        for (const e of ins.values()) {
          const src = this.idx.nodeById.get(e.fromNode);
          if (src && !this.chainNodes.has(src.id) && this.dependsOnMutable(src, seen)) {
            r = true;
            break;
          }
          if (src && src.kind === 'let' && this.mutableVars.has(src.id)) {
            r = true;
            break;
          }
        }
      }
    }
    this.mutableDepMemo.set(n.id, r);
    return r;
  }

  // --- value evaluation ---

  /** Evaluates a value node (wired into `consumer.port`) into a register of the given expected type. */
  valueOf(consumer: string, port: string, expected?: RegType, what?: string): VReg {
    const src = this.requireSource(consumer, port, what);
    return this.evalNode(src, expected, consumer);
  }

  evalNode(n: StudioNode, expected: RegType | undefined, consumer: string): VReg {
    this.usedNodes.add(n.id);
    if (this.isConst(n)) return this.materializeConst(n, expected ?? this.typeOf(n), consumer);
    const cached = this.lookup(n.id);
    if (cached) {
      this.checkType(cached.type, expected, n, consumer);
      return cached;
    }
    if (this.chainNodes.has(n.id)) {
      const where = this.evaluatedChain.has(n.id) ? 'outside the branch / loop where it runs' : 'before it runs in the flow';
      throw new CompileError(`${this.label(consumer)} uses ${this.label(n.id)} ${where}. Move it earlier in the flow or let it float.`, consumer);
    }
    if (CHAIN_REQUIRED_KINDS.has(n.kind)) {
      throw new CompileError(`${this.label(n.id)} must be placed in the control flow (connect it into the chain)`, n.id);
    }
    const v = this.emitValue(n);
    if (!this.dependsOnMutable(n)) this.cache(n.id, v);
    this.checkType(v.type, expected, n, consumer);
    return v;
  }

  checkType(actual: RegType, expected: RegType | undefined, n: StudioNode, consumer: string): void {
    if (expected && actual !== expected) {
      throw new CompileError(`${this.label(consumer)} expects ${expected} but ${this.label(n.id)} produces ${actual}`, consumer);
    }
  }

  constValueOf(n: StudioNode, type: RegType): ConstValue {
    try {
      return parseConstValue(type, n.config.value);
    } catch (e) {
      throw new CompileError(`${this.label(n.id)}: ${(e as Error).message}`, realId(n.id));
    }
  }

  materializeConst(n: StudioNode, type: RegType, nodeId: string, dst?: VReg): VReg {
    const declared = (n.config.valueType ?? 'u64') as RegType;
    if (declared !== type && !(INTEGER_TYPES.has(declared) && INTEGER_TYPES.has(type))) {
      throw new CompileError(`${this.label(nodeId)} expects ${type} but constant ${this.label(n.id)} is ${declared}`, nodeId);
    }
    const cv = this.constValueOf(n, type);
    const key = `${n.id}:${type}`;
    if (!dst) {
      const cached = this.lookup(key);
      if (cached) return cached;
    }
    const owner = realId(n.id);
    let v: VReg;
    switch (cv.type) {
      case 'bool': {
        v = dst ?? this.newReg('bool');
        const val = cv.value ? 1 : 0;
        this.emit(owner, [], [v], (R) => [packB4(OP_CONST, CONST_BOOL, R(v), val)], 1);
        break;
      }
      case 'u64':
      case 'i64': {
        v = dst ?? this.newReg(cv.type);
        const ci = this.constIndex(cv.value);
        const kind = cv.type === 'u64' ? CONST_U64 : CONST_I64;
        this.emit(owner, [], [v], (R) => [packB4(OP_CONST, kind, R(v), ci)], 1);
        break;
      }
      case 'u128':
      case 'i128': {
        v = dst ?? this.newReg(cv.type);
        const le = new Uint8Array(16);
        let x = BigInt.asUintN(128, cv.value);
        for (let i = 0; i < 16; i += 1) {
          le[i] = Number(x & 0xffn);
          x >>= 8n;
        }
        const off = this.blobOffset(le);
        const kind = cv.type === 'u128' ? CONST_U128 : CONST_I128;
        this.emit(owner, [], [v], (R) => [packB4(OP_CONST, kind, R(v), 0), packU16Pair(off, 16)], 2);
        break;
      }
      case 'pubkey': {
        v = dst ?? this.newReg('pubkey');
        const pi = this.pubkeyIndex(cv.value);
        this.emit(owner, [], [v], (R) => [packB4(OP_CONST, CONST_PUBKEY, R(v), pi)], 1);
        break;
      }
      case 'bytes': {
        if (cv.value.length > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(n.id)}: bytes constant exceeds 1024 bytes`, n.id);
        v = dst ?? this.newReg('bytes', cv.value.length);
        const off = this.blobOffset(cv.value);
        const len = cv.value.length;
        this.emit(owner, [], [v], (R) => [packB4(OP_CONST, CONST_BYTES, R(v), 0), packU16Pair(off, len)], 2);
        break;
      }
    }
    if (!dst) this.cache(key, v);
    return v;
  }

  /** Returns an immediate (if the source is a fitting constant) or a register operand. */
  operand(consumer: string, port: string, type: RegType, immMode: 'u32' | 'i32' | 'none'): Operand {
    const src = this.requireSource(consumer, port);
    if (immMode !== 'none' && this.isConst(src)) {
      const cv = this.constValueOf(src, type);
      if (cv.type !== 'bool' && cv.type !== 'pubkey' && cv.type !== 'bytes') {
        if (immMode === 'u32' && cv.value >= 0n && cv.value <= 0xffffffffn) {
          this.usedNodes.add(src.id);
          return { imm: Number(cv.value) >>> 0 };
        }
        if (immMode === 'i32' && cv.value >= -(1n << 31n) && cv.value < 1n << 31n) {
          this.usedNodes.add(src.id);
          return { imm: Number(BigInt.asUintN(32, cv.value)) >>> 0 };
        }
      }
    }
    return { reg: this.evalNode(src, type, consumer) };
  }

  /** u64 operand from a port, or from a numeric config fallback (materialized as a constant). */
  u64FromPortOrConfig(nodeId: string, port: string, fallback: number | undefined): VReg {
    if (this.dataSource(nodeId, port)) return this.valueOf(nodeId, port, 'u64');
    const key = `${nodeId}:cfg:${port}:${fallback ?? 0}`;
    const cached = this.lookup(key);
    if (cached) return cached;
    const v = this.newReg('u64');
    const ci = this.constIndex(BigInt(fallback ?? 0));
    this.emit(nodeId, [], [v], (R) => [packB4(OP_CONST, CONST_U64, R(v), ci)], 1);
    this.cache(key, v);
    return v;
  }

  /** Emits the instruction(s) for a value node, writing into `dst` if provided. */
  emitValue(n: StudioNode, dst?: VReg): VReg {
    const c = n.config;
    const id = n.id;
    const type = this.typeOf(n);
    const out = (len = 0) => {
      if (dst) {
        if (dst.type !== type) throw new CompileError(`${this.label(id)} produces ${type} but the variable is ${dst.type}`, id);
        return dst;
      }
      return this.newReg(type, len);
    };
    switch (n.kind) {
      case 'const':
        return this.materializeConst(n, type, id, dst);
      case 'loadInput': {
        const inp = this.inputs.get(c.input ?? '')!;
        if (inp.isRow && this.loop?.kind !== 'rows') throw new CompileError(`${this.label(id)}: row input “${inp.name}” can only be loaded inside For Each Row`, id);
        const v = out(inp.maxLen);
        this.emit(id, [], [v], (R) => [packB4(OP_LOAD_INPUT, R(v), inp.ref, 0)], 1);
        return v;
      }
      case 'readAccount':
        return this.emitReadAccount(n, out);
      case 'accountMeta': {
        const field = c.field ?? 'lamports';
        const subs: Record<string, number> = { key: 0, owner: 1, lamports: 2, dataLen: 3, isEmpty: 4, isWritable: 5, loopIndex: 6, groupLen: 7 };
        const sub = subs[field]!;
        let arg = 0;
        if (field === 'loopIndex') {
          if (!this.loop) throw new CompileError(`${this.label(id)}: loop index is only available inside a loop`, id);
        } else if (field === 'groupLen') {
          const g = this.groups.get(c.group ?? '');
          if (g === undefined) throw new CompileError(`${this.label(id)}: choose an account group`, id);
          arg = g;
        } else {
          arg = this.account(c.account, id).ref;
        }
        const v = out();
        this.emit(id, [], [v], (R) => [packB4(OP_ACCOUNT_META, sub, R(v), arg)], 1);
        return v;
      }
      case 'readBytes': {
        const src = this.valueOf(id, 'bytes', 'bytes');
        const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
        const dyn = this.dataSource(id, 'offset') ? this.valueOf(id, 'offset', 'u64') : undefined;
        const off = c.offset ?? 0;
        const v = out();
        this.emit(id, dyn ? [src, dyn] : [src], [v], (R) => [
          packB4(OP_READ_BYTES, kind | (dyn ? READ_FLAG_DYN_OFFSET : 0), R(v), R(src)),
          dyn ? packB4(R(dyn), 0, 0, 0) : packU16Pair(off, 0),
        ], 2);
        return v;
      }
      case 'sliceBytes': {
        const src = this.valueOf(id, 'bytes', 'bytes');
        const dynOff = this.dataSource(id, 'offset') ? this.valueOf(id, 'offset', 'u64') : undefined;
        const dynLen = this.dataSource(id, 'length') ? this.valueOf(id, 'length', 'u64') : undefined;
        const off = c.offset ?? 0;
        const len = c.length ?? 0;
        if (!dynLen && len > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(id)}: slice length exceeds 1024`, id);
        const v = out(dynLen ? src.len : Math.min(src.len, len));
        const flags = (dynOff ? SLICE_FLAG_DYN_OFFSET : 0) | (dynLen ? SLICE_FLAG_DYN_LEN : 0);
        const reads = [src, ...(dynOff ? [dynOff] : []), ...(dynLen ? [dynLen] : [])];
        this.emit(id, reads, [v], (R) => [
          packB4(OP_SLICE_BYTES, flags, R(v), R(src)),
          packB4(dynOff ? R(dynOff) : off & 0xff, dynOff ? 0 : (off >>> 8) & 0xff, dynLen ? R(dynLen) : len & 0xff, dynLen ? 0 : (len >>> 8) & 0xff),
        ], 2);
        return v;
      }
      case 'bytesLen': {
        const src = this.valueOf(id, 'bytes', 'bytes');
        const v = out();
        this.emit(id, [src], [v], (R) => [packB4(OP_BYTES_LEN, R(v), R(src), 0)], 1);
        return v;
      }
      case 'math':
        return this.emitMath(n, out);
      case 'compare':
        return this.emitCompare(n, out);
      case 'select': {
        const cond = this.valueOf(id, 'cond', 'bool', 'if');
        const a = this.valueOf(id, 'a', type, 'then');
        const b = this.valueOf(id, 'b', type, 'else');
        const v = out(Math.max(a.len, b.len));
        const bank = regTypeBank(type);
        this.emit(id, [cond, a, b], [v], (R) => [packB4(OP_SELECT, bank, R(v), R(cond)), packB4(R(a), R(b), 0, 0)], 2);
        return v;
      }
      case 'clock': {
        const subs = { slot: 0, unixTimestamp: 1, epoch: 2 } as const;
        const sub = subs[c.clockField ?? 'unixTimestamp'];
        const v = out();
        this.emit(id, [], [v], (R) => [packB4(OP_CLOCK, sub, R(v), 0)], 1);
        return v;
      }
      case 'sha256': {
        const run = this.segmentRun(n, MAX_SHA256_SEGMENTS, 'SHA-256');
        if (run.maxBytes > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(id)}: preimage exceeds 1024 bytes`, id);
        const v = out();
        this.emit(id, run.regs, [v], (R) => [packB4(OP_SHA256, R(v), run.len, 0), packU16Pair(run.start, 0)], 2);
        return v;
      }
      case 'verifyMerkle': {
        const leaf = this.valueOf(id, 'leaf', 'pubkey');
        const root = this.valueOf(id, 'root', 'pubkey');
        const proof = this.valueOf(id, 'proof', 'bytes');
        const flags = c.merkleMode === 'positional' ? MERKLE_FLAG_POSITIONAL : 0;
        const v = out();
        this.emit(id, [leaf, root, proof], [v], (R) => [packB4(OP_VERIFY_MERKLE, flags, R(v), R(leaf)), packB4(R(root), R(proof), 0, 0)], 2);
        return v;
      }
      case 'derivePda': {
        const prog = this.account(c.program, id, 'program account');
        if (!prog.decl.executable) throw new CompileError(`${this.label(id)}: program account “${prog.name}” must be executable`, id);
        if (this.loop?.kind === 'count' && prog.isRow) throw new CompileError(`${this.label(id)}: row accounts are not allowed inside Repeat`, id);
        const run = this.segmentRun(n, MAX_PDA_SEEDS, 'PDA seeds');
        for (const len of run.lens) if (len > MAX_PDA_SEED_LEN) throw new CompileError(`${this.label(id)}: each PDA seed must be <= 32 bytes`, id);
        const bump = c.withBump ? this.valueOf(id, 'bump', 'u64') : undefined;
        const v = out();
        const op = bump ? OP_CREATE_PDA : OP_DERIVE_PDA;
        this.emit(id, [...run.regs, ...(bump ? [bump] : [])], [v], (R) => [
          packB4(op, 0, R(v), prog.ref),
          packB4(run.start & 0xff, (run.start >>> 8) & 0xff, run.len, bump ? R(bump) : 0),
        ], 2);
        return v;
      }
      case 'ixIntrospect':
        return this.emitIntrospect(n, out);
      case 'readBoundParam':
        return this.emitReadBoundParam(n, out);
      case 'readGrantState': {
        const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
        const spec = readScalarSpec(kind);
        if (!spec) throw new CompileError(`${this.label(id)}: Read Grant State supports scalars / pubkeys only`, id);
        const off = c.offset ?? 0;
        if (off < 0 || off + spec[1] > MAX_GRANT_STATE_LEN) throw new CompileError(`${this.label(id)}: offset ${off} + ${spec[1]} exceeds 128 B grant state`, id);
        const v = out();
        this.emit(id, [], [v], (R) => [packB4(OP_READ_GRANT_STATE, kind, R(v), 0), packU16Pair(off, 0)], 2);
        return v;
      }
      case 'grantMeta': {
        const subs: Record<string, number> = {
          owner: META_GRANT_OWNER,
          delegate: META_GRANT_DELEGATE,
          caller: META_GRANT_CALLER,
          readySlot: META_GRANT_READY_SLOT,
          expiryTs: META_GRANT_EXPIRY_TS,
          runsUsed: META_GRANT_RUNS_USED,
          maxRuns: META_GRANT_MAX_RUNS,
        };
        const sub = subs[c.grantField ?? 'owner'] ?? META_GRANT_OWNER;
        const v = out();
        this.emit(id, [], [v], (R) => [packB4(OP_ACCOUNT_META, sub, R(v), 0)], 1);
        return v;
      }
      case 'dutchBounty': {
        const min = this.valueOf(id, 'min', 'u64', 'min bounty');
        const max = this.valueOf(id, 'max', 'u64', 'max bounty');
        const dur = this.valueOf(id, 'duration', 'u64', 'duration slots');
        const explicit = !!c.explicitReadySlot || !!this.dataSource(id, 'readySlot');
        const ready = explicit ? this.valueOf(id, 'readySlot', 'u64', 'ready slot') : undefined;
        const v = out();
        const flags = explicit ? DUTCH_FLAG_EXPLICIT_READY_SLOT : 0;
        const reads = ready ? [min, max, dur, ready] : [min, max, dur];
        this.emit(id, reads, [v], (R) => [packB4(OP_DUTCH_BOUNTY, flags, R(v), R(min)), packB4(R(max), R(dur), ready ? R(ready) : 0, 0)], 2);
        return v;
      }
      default:
        throw new CompileError(`${this.label(id)} is not a value block`, id);
    }
  }

  emitReadAccount(n: StudioNode, out: (len?: number) => VReg): VReg {
    const c = n.config;
    const id = n.id;
    const acct = this.account(c.account, id);
    if (this.loop?.kind === 'count' && acct.isRow) throw new CompileError(`${this.label(id)}: row accounts are not allowed inside Repeat`, id);
    const isBytes = c.readType === 'bytes';
    const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
    const dynOff = this.dataSource(id, 'offset') ? this.valueOf(id, 'offset', 'u64') : undefined;
    const dynLen = isBytes && this.dataSource(id, 'length') ? this.valueOf(id, 'length', 'u64') : undefined;
    const off = c.offset ?? 0;
    if (off < 0 || off > 0xffff) throw new CompileError(`${this.label(id)}: offset must be 0..=65535`, id);
    let len = 0;
    if (isBytes) {
      this.bytesReads.push({ nodeId: id, acct });
      if (!dynLen) {
        len = c.length ?? 0;
        if (len < 1 || len > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(id)}: bytes read length must be 1..=1024`, id);
      }
    }
    if (!dynOff) {
      const width = isBytes ? len : readScalarSpec(kind)![1];
      const end = off + width;
      this.requiredMinLen.set(acct.name, Math.max(this.requiredMinLen.get(acct.name) ?? 0, end));
    }
    const v = out(isBytes ? (dynLen ? MAX_RETURN_DATA_LEN : len) : 0);
    const flags = kind | (dynOff ? READ_FLAG_DYN_OFFSET : 0) | (dynLen ? READ_FLAG_DYN_LEN : 0);
    const reads = [...(dynOff ? [dynOff] : []), ...(dynLen ? [dynLen] : [])];
    this.emit(id, reads, [v], (R) => [
      packB4(OP_READ_ACCOUNT, flags, R(v), acct.ref),
      packB4(dynOff ? R(dynOff) : off & 0xff, dynOff ? 0 : (off >>> 8) & 0xff, dynLen ? R(dynLen) : len & 0xff, dynLen ? 0 : (len >>> 8) & 0xff),
    ], 2);
    return v;
  }

  emitReadBoundParam(n: StudioNode, out: (len?: number) => VReg): VReg {
    const c = n.config;
    const id = n.id;
    const isBytes = c.readType === 'bytes';
    const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
    const dynOff = this.dataSource(id, 'offset') ? this.valueOf(id, 'offset', 'u64') : undefined;
    const dynLen = isBytes && this.dataSource(id, 'length') ? this.valueOf(id, 'length', 'u64') : undefined;
    const off = c.offset ?? 0;
    let len = 0;
    if (isBytes) {
      if (!dynLen) {
        len = c.length ?? 0;
        if (len < 1 || len > MAX_BOUND_PARAMS_BYTES) throw new CompileError(`${this.label(id)}: bound param bytes length must be 1..=1024`, id);
      }
      if (!dynOff && !dynLen && off + len > MAX_BOUND_PARAMS_BYTES) throw new CompileError(`${this.label(id)}: offset ${off} + ${len} exceeds 1024 B bound params`, id);
    } else {
      const width = readScalarSpec(kind)![1];
      if (!dynOff && (off < 0 || off + width > MAX_BOUND_PARAMS_BYTES)) throw new CompileError(`${this.label(id)}: offset ${off} + ${width} exceeds 1024 B bound params`, id);
    }
    const v = out(isBytes ? (dynLen ? MAX_BOUND_PARAMS_BYTES : len) : 0);
    const flags = kind | (dynOff ? READ_FLAG_DYN_OFFSET : 0) | (dynLen ? READ_FLAG_DYN_LEN : 0);
    const reads = [...(dynOff ? [dynOff] : []), ...(dynLen ? [dynLen] : [])];
    this.emit(id, reads, [v], (R) => [
      packB4(OP_READ_BOUND_PARAM, flags, R(v), 0),
      packB4(dynOff ? R(dynOff) : off & 0xff, dynOff ? 0 : (off >>> 8) & 0xff, dynLen ? R(dynLen) : len & 0xff, dynLen ? 0 : (len >>> 8) & 0xff),
    ], 2);
    return v;
  }

  emitIntrospect(n: StudioNode, out: (len?: number) => VReg): VReg {
    const c = n.config;
    const id = n.id;
    const sys = this.account(c.sysvar, id, 'Instructions sysvar account');
    if (sys.isRow || sys.decl.address !== INSTRUCTIONS_SYSVAR_ID) {
      throw new CompileError(`${this.label(id)}: the sysvar account must be a fixed account pinned to ${INSTRUCTIONS_SYSVAR_ID}`, id);
    }
    const op = (c.op ?? 'currentIndex') as string;
    const metaSubs: Record<string, number> = { count: 0, currentIndex: 1, program: 2, accountCount: 3, accountKey: 4, accountFlags: 5, dataLength: 6 };
    if (op !== 'read') {
      const sub = metaSubs[op];
      if (sub === undefined) throw new CompileError(`${this.label(id)}: unknown introspection op ${op}`, id);
      const ix = sub >= 2 ? this.u64FromPortOrConfig(id, 'index', c.index) : undefined;
      const pos = sub === 4 || sub === 5 ? this.u64FromPortOrConfig(id, 'position', c.position) : undefined;
      const v = out();
      this.emit(id, [...(ix ? [ix] : []), ...(pos ? [pos] : [])], [v], (R) => [
        packB4(OP_IX_META, sub, R(v), sys.ref),
        packB4(ix ? R(ix) : 0, pos ? R(pos) : 0, 0, 0),
      ], 2);
      return v;
    }
    const isBytes = c.readType === 'bytes';
    const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
    const ix = this.u64FromPortOrConfig(id, 'index', c.index);
    const offReg = this.u64FromPortOrConfig(id, 'offset', c.offset);
    const dynLen = isBytes && this.dataSource(id, 'length') ? this.valueOf(id, 'length', 'u64') : undefined;
    const len = isBytes && !dynLen ? (c.length ?? 0) : 0;
    if (isBytes && !dynLen && (len < 1 || len > MAX_RETURN_DATA_LEN)) throw new CompileError(`${this.label(id)}: instruction bytes length must be 1..=1024`, id);
    const v = out(isBytes ? (dynLen ? MAX_RETURN_DATA_LEN : len) : 0);
    this.emit(id, [ix, offReg, ...(dynLen ? [dynLen] : [])], [v], (R) => [
      packB4(OP_IX_READ, kind | (dynLen ? READ_FLAG_DYN_LEN : 0), R(v), sys.ref),
      packB4(R(ix), R(offReg), dynLen ? R(dynLen) : len & 0xff, dynLen ? 0 : (len >>> 8) & 0xff),
    ], 2);
    return v;
  }

  emitMath(n: StudioNode, out: (len?: number) => VReg): VReg {
    const id = n.id;
    const op = (n.config.op as MathOp | undefined) ?? 'add';
    const a = this.requireSource(id, 'a');
    const r3 = (opcode: number, v: VReg, ra: VReg, rb: VReg | undefined, sub: number, imm?: number) => {
      const reads = rb ? [ra, rb] : [ra];
      if (imm !== undefined) {
        this.emit(id, [ra], [v], (R) => [packR3(opcode, R(v), R(ra), 0, sub | ALU_FLAG_IMM_RHS), imm >>> 0], 2);
      } else {
        this.emit(id, reads, [v], (R) => [packR3(opcode, R(v), R(ra), rb ? R(rb) : 0, sub)], 1);
      }
    };
    switch (op) {
      case 'not': {
        const ra = this.evalNode(a, 'bool', id);
        const v = out();
        r3(OP_ALU_64, v, ra, undefined, 21);
        return v;
      }
      case 'neg':
      case 'abs': {
        const t = this.typeOf(a);
        if (t !== 'i64' && t !== 'i128') throw new CompileError(`${this.label(id)}: ${op} requires i64 or i128 (got ${t})`, id);
        const ra = this.evalNode(a, t, id);
        const v = out();
        if (t === 'i64') r3(OP_ALU_64, v, ra, undefined, op === 'neg' ? 24 : 25);
        else r3(OP_ALU_128, v, ra, undefined, op === 'neg' ? 29 : 30);
        return v;
      }
      case 'cast': {
        const from = this.isConst(a) ? (a.config.valueType as RegType) : this.typeOf(a);
        const to = n.config.castTo ?? 'u64';
        const ra = this.evalNode(a, from, id);
        if (from === to) return ra;
        const table: Record<string, [number, number]> = {
          'u64>i64': [OP_ALU_64, 22],
          'i64>u64': [OP_ALU_64, 23],
          'u64>u128': [OP_ALU_128, 19],
          'i64>u128': [OP_ALU_128, 20],
          'u64>i128': [OP_ALU_128, 21],
          'i64>i128': [OP_ALU_128, 22],
          'u128>u64': [OP_ALU_128, 23],
          'u128>i64': [OP_ALU_128, 24],
          'i128>i64': [OP_ALU_128, 25],
          'i128>u64': [OP_ALU_128, 26],
          'u128>i128': [OP_ALU_128, 27],
          'i128>u128': [OP_ALU_128, 28],
        };
        const spec = table[`${from}>${to}`];
        if (!spec) throw new CompileError(`${this.label(id)}: cannot cast ${from} to ${to}`, id);
        const v = out();
        r3(spec[0], v, ra, undefined, spec[1]);
        return v;
      }
      case 'pow10': {
        const exp = this.evalNode(a, 'u64', id);
        const is64 = (n.config.pow10Type ?? 'u128') === 'u64';
        const v = out();
        this.emit(id, [exp], [v], (R) => [packB4(OP_POW10, is64 ? POW10_FLAG_U64 : POW10_FLAG_U128, R(v), R(exp))], 1);
        return v;
      }
      case 'signedDelta': {
        const b = this.requireSource(id, 'b', 'before');
        const t = this.binaryType(id, a, b);
        const target = this.typeOf(n);
        let mode: number;
        if (t === 'u64') mode = target === 'i128' ? 1 : 0;
        else if (t === 'i64') mode = 2;
        else if (t === 'u128') mode = 3;
        else throw new CompileError(`${this.label(id)}: signed delta needs u64, i64 or u128 operands (got ${t})`, id);
        const ra = this.evalNode(a, t, id);
        const rb = this.evalNode(b, t, id);
        const v = out();
        this.emit(id, [ra, rb], [v], (R) => [packR3(OP_SIGNED_DELTA, R(v), R(ra), R(rb), mode)], 1);
        return v;
      }
      case 'mulDiv': {
        const b = this.requireSource(id, 'b');
        const cN = this.requireSource(id, 'c', 'divisor');
        const t = this.binaryType(id, a, b);
        if (t !== 'u64' && t !== 'u128') throw new CompileError(`${this.label(id)}: mul-div needs u64 or u128 (got ${t})`, id);
        const ra = this.evalNode(a, t, id);
        const rb = this.evalNode(b, t, id);
        const rc = this.evalNode(cN, t, id);
        const flags = (n.config.rounding === 'up' ? MUL_DIV_FLAG_ROUND_UP : 0) | (t === 'u128' ? MUL_DIV_FLAG_IS_U128 : 0);
        const v = out();
        this.emit(id, [ra, rb, rc], [v], (R) => [packB4(OP_MUL_DIV, flags, R(v), R(ra)), packB4(R(rb), R(rc), 0, 0)], 2);
        return v;
      }
      case 'and':
      case 'or': {
        const ra = this.evalNode(a, 'bool', id);
        const rb = this.valueOf(id, 'b', 'bool');
        const v = out();
        r3(OP_ALU_64, v, ra, rb, op === 'and' ? 19 : 20);
        return v;
      }
      case 'shl':
      case 'shr': {
        const t = this.typeOf(a);
        if (t !== 'u64' && t !== 'u128') throw new CompileError(`${this.label(id)}: shifts need u64 or u128 (got ${t})`, id);
        const ra = this.evalNode(a, t, id);
        const rhs = this.operand(id, 'b', 'u64', 'u32');
        const v = out();
        const opcode = t === 'u64' ? OP_ALU_64 : OP_ALU_128;
        const sub = t === 'u64' ? (op === 'shl' ? 7 : 8) : op === 'shl' ? 7 : 8;
        r3(opcode, v, ra, rhs.reg, sub, rhs.imm);
        return v;
      }
      default: {
        const b = this.requireSource(id, 'b');
        const t = this.binaryType(id, a, b);
        const base: Record<string, number> = { add: 0, sub: 1, mul: 2, div: 3, rem: 4, min: 5, max: 6, bitAnd: 9, bitOr: 10, bitXor: 11 };
        const sub0 = base[op];
        if (sub0 === undefined) throw new CompileError(`${this.label(id)}: unknown math op ${op}`, id);
        const isBit = op === 'bitAnd' || op === 'bitOr' || op === 'bitXor';
        let opcode: number;
        let sub: number;
        let imm: 'u32' | 'i32';
        if (t === 'u64') [opcode, sub, imm] = [OP_ALU_64, sub0, 'u32'];
        else if (t === 'i64') {
          if (isBit) throw new CompileError(`${this.label(id)}: bit ops require unsigned operands`, id);
          [opcode, sub, imm] = [OP_ALU_64, sub0 + 12, 'i32'];
        } else if (t === 'u128') [opcode, sub, imm] = [OP_ALU_128, sub0, 'u32'];
        else if (t === 'i128') {
          if (isBit) throw new CompileError(`${this.label(id)}: bit ops require unsigned operands`, id);
          [opcode, sub, imm] = [OP_ALU_128, sub0 + 12, 'i32'];
        } else throw new CompileError(`${this.label(id)}: ${op} requires integer operands (got ${t})`, id);
        const ra = this.evalNode(a, t, id);
        const rhs = this.operand(id, 'b', t, imm);
        const v = out();
        r3(opcode, v, ra, rhs.reg, sub, rhs.imm);
        return v;
      }
    }
  }

  emitCompare(n: StudioNode, out: (len?: number) => VReg): VReg {
    const id = n.id;
    let op = (n.config.op as CompareOp | undefined) ?? 'eq';
    let aPort = 'a';
    let bPort = 'b';
    const a0 = this.requireSource(id, 'a');
    const b0 = this.requireSource(id, 'b');
    if (this.isConst(a0) && !this.isConst(b0)) {
      [aPort, bPort] = ['b', 'a'];
      const flip: Record<CompareOp, CompareOp> = { eq: 'eq', ne: 'ne', lt: 'gt', lte: 'gte', gt: 'lt', gte: 'lte' };
      op = flip[op];
    }
    const a = this.requireSource(id, aPort);
    const b = this.requireSource(id, bPort);
    const t = this.binaryType(id, a, b);
    const cc = { eq: 0, ne: 1, lt: 2, lte: 3, gt: 4, gte: 5 }[op];
    const v = out();
    if (t === 'pubkey' || t === 'bytes') {
      if (op !== 'eq' && op !== 'ne') throw new CompileError(`${this.label(id)}: ${t} values only support == and !=`, id);
      const ra = this.evalNode(a, t, id);
      const rb = this.evalNode(b, t, id);
      const sub = (t === 'bytes' ? EQ_FIXED_FLAG_BYTES : 0) | (op === 'ne' ? EQ_FIXED_FLAG_NE : 0);
      this.emit(id, [ra, rb], [v], (R) => [packR3(OP_EQ_FIXED, R(v), R(ra), R(rb), sub)], 1);
      return v;
    }
    if (t === 'bool') {
      if (op !== 'eq' && op !== 'ne') throw new CompileError(`${this.label(id)}: booleans only support == and !=`, id);
      const ra = this.evalNode(a, 'bool', id);
      const rb = this.evalNode(b, 'bool', id);
      this.emit(id, [ra, rb], [v], (R) => [packR3(OP_CMP_64, R(v), R(ra), R(rb), cc | CMP_FLAG_BOOL)], 1);
      return v;
    }
    const signed = t === 'i64' || t === 'i128';
    const opcode = t === 'u64' || t === 'i64' ? OP_CMP_64 : OP_CMP_128;
    const ra = this.evalNode(a, t, id);
    const rhs = this.operand(id, bPort, t, signed ? 'i32' : 'u32');
    const sub = cc | (signed ? CMP_FLAG_SIGNED : 0);
    if (rhs.imm !== undefined) {
      const imm = rhs.imm;
      this.emit(id, [ra], [v], (R) => [packR3(opcode, R(v), R(ra), 0, sub | CMP_FLAG_IMM_RHS), imm], 2);
    } else {
      const rb = rhs.reg!;
      this.emit(id, [ra, rb], [v], (R) => [packR3(opcode, R(v), R(ra), R(rb), sub)], 1);
    }
    return v;
  }

  /** Lowers a node's data parts into a contiguous data-segment run. */
  segmentRun(n: StudioNode, maxSegs: number, what: string): { start: number; len: number; regs: VReg[]; maxBytes: number; lens: number[] } {
    const parts = n.config.parts ?? [];
    if (parts.length === 0) throw new CompileError(`${this.label(n.id)}: add at least one ${what} part`, n.id);
    if (parts.length > maxSegs) throw new CompileError(`${this.label(n.id)}: at most ${maxSegs} ${what} parts`, n.id);
    const segs: SegIr[] = [];
    const regs: VReg[] = [];
    const lens: number[] = [];
    for (const p of parts) {
      const seg = this.lowerPart(n, p);
      segs.push(seg);
      if (seg.reg) regs.push(seg.reg);
      lens.push(seg.kind === DATA_LITERAL ? seg.len : seg.kind === DATA_REG_BYTES ? seg.reg!.len : dataSegmentRegSpec(seg.kind)![1]);
    }
    // Intern the run: reuse an identical contiguous run (e.g. CPI data that is a prefix of a hashed
    // preimage) instead of duplicating 6-byte segment records.
    const same = (x: SegIr, y: SegIr) => x.kind === y.kind && x.reg === y.reg && x.offset === y.offset && x.len === y.len;
    let start = -1;
    for (let s = 0; s + segs.length <= this.segments.length && start < 0; s += 1) {
      if (segs.every((seg, i) => same(seg, this.segments[s + i]!))) start = s;
    }
    if (start < 0) {
      start = this.segments.length;
      this.segments.push(...segs);
    }
    return { start, len: segs.length, regs, maxBytes: lens.reduce((x, y) => x + y, 0), lens };
  }

  lowerPart(n: StudioNode, p: DataPartConfig): SegIr {
    if (p.kind === 'literal') {
      let bytes: Uint8Array;
      try {
        bytes = hexDecode(p.hex);
      } catch {
        throw new CompileError(`${this.label(n.id)}: literal part '${p.hex}' is not valid hex`, n.id);
      }
      if (bytes.length === 0) throw new CompileError(`${this.label(n.id)}: literal parts must be at least 1 byte`, n.id);
      return { kind: DATA_LITERAL, offset: this.blobOffset(bytes), len: bytes.length };
    }
    const kind = DATA_ENCODING_KINDS[p.encoding as DataEncodingName];
    if (kind === undefined) throw new CompileError(`${this.label(n.id)}: unknown encoding ${p.encoding}`, n.id);
    const [ty] = dataSegmentRegSpec(kind)!;
    const reg = this.valueOf(n.id, p.port, ty, p.label ?? p.encoding);
    return { kind, reg, offset: 0, len: 0 };
  }

  // --- statements ---

  collectChainNodes(): void {
    const visit = (start: string | undefined) => {
      let cur = start;
      const seen = new Set<string>();
      while (cur && !seen.has(cur)) {
        seen.add(cur);
        this.chainNodes.add(cur);
        const outs = this.idx.controlOut.get(cur);
        for (const port of ['then', 'else', 'body']) {
          const e = outs?.get(port);
          if (e && !this.chainNodes.has(e.toNode)) visit(e.toNode);
        }
        cur = outs?.get('next')?.toNode;
      }
    };
    const entry = entryNode(this.graph);
    if (entry) visit(entry.id);
    for (const n of this.graph.nodes) {
      if (n.kind === 'assign' && n.config.variable && this.chainNodes.has(n.id)) this.mutableVars.add(n.config.variable);
    }
  }

  compileChain(start: string | undefined): void {
    let cur = start;
    const seen = new Set<string>();
    while (cur) {
      if (seen.has(cur)) {
        this.error(`Control-flow cycle detected at ${this.label(cur)}`, cur);
        return;
      }
      seen.add(cur);
      const node = this.idx.nodeById.get(cur);
      if (!node) return;
      if ((this.idx.controlIn.get(cur)?.length ?? 0) > 1) {
        this.error(`${this.label(cur)} has more than one incoming flow connection`, cur);
      }
      try {
        this.compileStatement(node);
      } catch (e) {
        if (e instanceof CompileError) this.error(e.message, e.nodeId ?? node.id);
        else this.error(`${this.label(node.id)}: ${(e as Error).message}`, node.id);
      }
      cur = this.idx.controlOut.get(cur)?.get('next')?.toNode;
    }
  }

  compileStatement(n: StudioNode): void {
    const id = n.id;
    const c = n.config;
    this.usedNodes.add(id);
    if (n.kind === 'entry') return;
    if (isValueKind(n.kind)) {
      if (n.kind === 'let') {
        const valueNode = this.requireSource(id, 'value');
        const type = this.typeOf(valueNode);
        const cachedValue = this.isConst(valueNode) ? undefined : this.lookup(valueNode.id);
        const v = this.newReg(type, 0, true);
        if (cachedValue || this.chainNodes.has(valueNode.id)) {
          const src = this.evalNode(valueNode, type, id);
          v.len = src.len;
          this.emit(id, [src], [v], (R) => [packB4(OP_MOVE, src.bank, R(v), R(src))], 1);
        } else {
          this.usedNodes.add(valueNode.id);
          const tmp = this.emitValueInto(valueNode, v);
          v.len = tmp.len;
          this.attributeLastWrite(v, id);
        }
        this.cache(id, v);
        this.evaluatedChain.add(id);
        return;
      }
      if (n.kind === 'captureReturnData') {
        let progRef = NO_INDEX;
        if (c.expectedProgram) {
          const p = this.account(c.expectedProgram, id, 'program account');
          if (!p.decl.executable) throw new CompileError(`${this.label(id)}: expected program “${p.name}” must be executable`, id);
          progRef = p.ref;
        }
        const v = this.newReg('bytes', MAX_RETURN_DATA_LEN);
        this.emit(id, [], [v], (R) => [packB4(OP_CAPTURE_RETURN_DATA, R(v), progRef, 0)], 1);
        this.cache(id, v);
        this.evaluatedChain.add(id);
        return;
      }
      const v = this.emitValue(n);
      this.cache(id, v);
      this.evaluatedChain.add(id);
      return;
    }
    switch (n.kind) {
      case 'assign': {
        const letId = c.variable;
        const letNode = letId ? this.idx.nodeById.get(letId) : undefined;
        if (!letNode || letNode.kind !== 'let') throw new CompileError(`${this.label(id)}: choose a variable to assign`, id);
        const target = this.lookup(letNode.id);
        if (!target) throw new CompileError(`${this.label(id)}: variable ${this.label(letNode.id)} is not declared before this point (or is out of scope)`, id);
        const valueNode = this.requireSource(id, 'value');
        const vt = this.isConst(valueNode) ? target.type : this.typeOf(valueNode);
        if (vt !== target.type) throw new CompileError(`${this.label(id)}: variable is ${target.type} but value is ${vt}`, id);
        const cached = this.isConst(valueNode) ? undefined : this.lookup(valueNode.id);
        if (cached || this.chainNodes.has(valueNode.id)) {
          const src = this.evalNode(valueNode, target.type, id);
          if (target.type === 'bytes' && src.len !== target.len) throw new CompileError(`${this.label(id)}: bytes variable max length must stay ${target.len}`, id);
          if (src !== target) this.emit(id, [src], [target], (R) => [packB4(OP_MOVE, src.bank, R(target), R(src))], 1);
        } else {
          this.usedNodes.add(valueNode.id);
          const res = this.emitValueInto(valueNode, target);
          this.attributeLastWrite(target, id);
          if (target.type === 'bytes' && res.len !== target.len) throw new CompileError(`${this.label(id)}: bytes variable max length must stay ${target.len}`, id);
        }
        return;
      }
      case 'require': {
        const cond = this.valueOf(id, 'cond', 'bool', 'condition');
        this.emit(id, [cond], [], (R) => [packB4(OP_REQUIRE, R(cond), 0, 0)], 1);
        return;
      }
      case 'breakIf': {
        if (!this.loop) throw new CompileError(`${this.label(id)}: Break If is only valid inside a loop`, id);
        const cond = this.valueOf(id, 'cond', 'bool', 'condition');
        this.emit(id, [cond], [], (R) => [packB4(OP_BREAK_IF, R(cond), 0, 0)], 1);
        return;
      }
      case 'ifElse':
        return this.compileIf(n);
      case 'forEach':
      case 'repeat':
        return this.compileLoop(n);
      case 'revalidateAccount': {
        const a = this.account(c.account, id);
        if (this.loop?.kind === 'count' && a.isRow) throw new CompileError(`${this.label(id)}: row accounts are not allowed inside Repeat`, id);
        this.emit(id, [], [], () => [packB4(OP_REVALIDATE_ACCOUNT, a.ref, 0, 0)], 1);
        return;
      }
      case 'guardSignerGroup': {
        const g = this.groups.get(c.group ?? '');
        if (g === undefined) throw new CompileError(`${this.label(id)}: choose an account group to guard`, id);
        const signer = this.account(c.signer, id, 'signer account');
        if (!signer.decl.signer && !signer.decl.vaultSigner) this.warn(`${this.label(id)}: guarded account “${signer.name}” is not declared as a signer or vault signer`, id);
        let mask = 0n;
        for (const name of c.allowed ?? []) {
          const a = this.account(name, id, 'allowed account');
          mask |= 1n << BigInt(a.isRow ? this.fixedAccounts.length + (a.ref & ~ITERATION_ACCOUNT_BIT) : a.ref);
        }
        const flags = (c.requireSortedUnique ? GUARD_FLAG_REQUIRE_SORTED_UNIQUE : 0) | (c.allowSignerWritable ? GUARD_FLAG_ALLOW_SIGNER_WRITABLE : 0);
        const lo = Number(mask & 0xffffffffn) >>> 0;
        const hi = Number((mask >> 32n) & 0xffffffffn) >>> 0;
        this.emit(id, [], [], () => [packB4(OP_GUARD_SIGNER_GROUP, flags, g, signer.ref), lo, hi], 3);
        return;
      }
      case 'invokeCpi':
        return this.compileInvoke(n, false);
      case 'invokeVaultSigned':
        return this.compileInvoke(n, true);
      case 'writeGrantState': {
        const kind = READ_KIND_CODES[(c.readType ?? 'u64') as keyof typeof READ_KIND_CODES];
        const spec = readScalarSpec(kind);
        if (!spec) throw new CompileError(`${this.label(id)}: Write Grant State supports scalars / pubkeys only`, id);
        const off = c.offset ?? 0;
        if (off < 0 || off + spec[1] > MAX_GRANT_STATE_LEN) throw new CompileError(`${this.label(id)}: offset ${off} + ${spec[1]} exceeds 128 B grant state`, id);
        const val = this.valueOf(id, 'value', spec[0], 'value');
        this.emit(id, [val], [], (R) => [packB4(OP_WRITE_GRANT_STATE, kind, R(val), 0), packU16Pair(off, 0)], 2);
        return;
      }
      case 'emit': {
        const parts = c.parts ?? [];
        const first = parts[0];
        if (!first || first.kind !== 'literal') throw new CompileError(`${this.label(id)}: the first part must be a literal tag (>= 4 bytes)`, id);
        let tag: Uint8Array;
        try {
          tag = hexDecode(first.hex);
        } catch {
          throw new CompileError(`${this.label(id)}: tag is not valid hex`, id);
        }
        if (tag.length < MIN_EMIT_TAG_LEN) throw new CompileError(`${this.label(id)}: the tag must be at least 4 bytes`, id);
        if (tag[0] === RUN_EVENT_TAG_FAMILY[0] && tag[1] === RUN_EVENT_TAG_FAMILY[1] && tag[2] === RUN_EVENT_TAG_FAMILY[2]) {
          throw new CompileError(`${this.label(id)}: tags starting with "BEV" are reserved for run events`, id);
        }
        const run = this.segmentRun(n, MAX_OUTPUT_SEGMENTS, 'emit');
        if (run.maxBytes > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(id)}: emitted bytes exceed 1024`, id);
        this.emit(id, run.regs, [], () => [packB4(OP_EMIT, 0, run.len, 0), packU16Pair(run.start, 0)], 2);
        return;
      }
      case 'setReturnData': {
        if (this.loop) throw new CompileError(`${this.label(id)}: Set Return Data is not allowed inside loops`, id);
        const run = this.segmentRun(n, MAX_OUTPUT_SEGMENTS, 'return data');
        if (run.maxBytes > MAX_RETURN_DATA_LEN) throw new CompileError(`${this.label(id)}: return data exceeds 1024 bytes`, id);
        this.emit(id, run.regs, [], () => [packB4(OP_SET_RETURN_DATA, 0, run.len, 0), packU16Pair(run.start, 0)], 2);
        return;
      }
      default:
        throw new CompileError(`${this.label(id)}: unsupported block`, id);
    }
  }

  /** Re-attributes the most recent instruction writing `v` to `nodeId` (Variable / Assign blocks). */
  attributeLastWrite(v: VReg, nodeId: string): void {
    for (let i = this.out.length - 1; i >= 0; i -= 1) {
      const it = this.out[i]!;
      if (it.t === 'inst' && it.writes.includes(v)) {
        it.nodeId = nodeId;
        return;
      }
    }
  }

  /** Emits a value node directly into an existing variable register. */
  emitValueInto(n: StudioNode, dst: VReg): VReg {
    if (this.isConst(n)) return this.materializeConst(n, dst.type, n.id, dst);
    if (n.kind === 'let' || CHAIN_REQUIRED_KINDS.has(n.kind)) {
      const src = this.evalNode(n, dst.type, n.id);
      this.emit(n.id, [src], [dst], (R) => [packB4(OP_MOVE, src.bank, R(dst), R(src))], 1);
      return src;
    }
    return this.emitValue(n, dst);
  }

  compileIf(n: StudioNode): void {
    const id = n.id;
    if (this.ifDepth >= MAX_IF_DEPTH) throw new CompileError(`${this.label(id)}: If/Else nesting exceeds depth ${MAX_IF_DEPTH}`, id);
    let cond = this.valueOf(id, 'cond', 'bool', 'condition');
    const outs = this.idx.controlOut.get(id);
    this.ifDepth += 1;
    let thenItems: IrItem[];
    let elseItems: IrItem[];
    try {
      thenItems = this.withOut(() => this.withScope(() => this.compileChain(outs?.get('then')?.toNode)));
      elseItems = this.withOut(() => this.withScope(() => this.compileChain(outs?.get('else')?.toNode)));
    } finally {
      this.ifDepth -= 1;
    }
    if (words(thenItems) === 0 && words(elseItems) === 0) {
      this.warn(`${this.label(id)} has empty branches and was skipped`, id);
      return;
    }
    if (words(thenItems) === 0) {
      const inverted = this.newReg('bool');
      const src = cond;
      this.emit(id, [src], [inverted], (R) => [packR3(OP_ALU_64, R(inverted), R(src), 0, 21)], 1);
      cond = inverted;
      [thenItems, elseItems] = [elseItems, []];
    }
    this.out.push({ t: 'if', nodeId: id, cond, then: thenItems, else: elseItems });
  }

  compileLoop(n: StudioNode): void {
    const id = n.id;
    if (this.loop) throw new CompileError(`${this.label(id)}: loops cannot be nested (BVM2 loop depth is 1)`, id);
    this.totalLoops += 1;
    if (this.totalLoops > MAX_LOOPS) throw new CompileError(`${this.label(id)}: at most ${MAX_LOOPS} loops per template`, id);
    const isForEach = n.kind === 'forEach';
    let count: VReg | undefined;
    let maxPasses = 0;
    if (isForEach) {
      if (this.rowAccounts.length === 0) throw new CompileError(`${this.label(id)}: For Each Row requires at least one row account (enable batching in Accounts & Inputs)`, id);
      this.hasForEach = true;
      maxPasses = this.graph.meta.batchMaxIterations;
    } else {
      maxPasses = n.config.maxPasses ?? 0;
      if (!Number.isInteger(maxPasses) || maxPasses < 1 || maxPasses > 255) throw new CompileError(`${this.label(id)}: max passes must be 1..=255`, id);
      count = this.valueOf(id, 'count', 'u64', 'count');
    }
    this.loopCounter += 1;
    this.loop = { id: this.loopCounter, kind: isForEach ? 'rows' : 'count' };
    let body: IrItem[];
    try {
      body = this.withOut(() => this.withScope(() => this.compileChain(this.idx.controlOut.get(id)?.get('body')?.toNode)));
    } finally {
      this.loop = undefined;
    }
    if (words(body) === 0) throw new CompileError(`${this.label(id)}: the loop body is empty`, id);
    this.out.push({ t: 'loop', nodeId: id, foreach: isForEach, count, maxPasses, body });
  }

  compileInvoke(n: StudioNode, isVault = false): void {
    const id = n.id;
    const c = n.config;
    const prog = this.account(c.program, id, 'program account');
    if (!prog.decl.executable) throw new CompileError(`${this.label(id)}: program account “${prog.name}” must be marked executable`, id);
    if (this.loop?.kind === 'count' && prog.isRow) throw new CompileError(`${this.label(id)}: row accounts are not allowed inside Repeat`, id);
    const records: CpiAccountRecord[] = [];
    let hasVaultSigner = false;
    for (const entry of c.accounts ?? []) {
      const a = this.account(entry.account, id, 'CPI account');
      if (this.loop?.kind === 'count' && a.isRow) throw new CompileError(`${this.label(id)}: row accounts are not allowed inside Repeat`, id);
      let flags = 0;
      if (entry.signer && entry.vaultSigner) throw new CompileError(`${this.label(id)}: “${a.name}” cannot be both signer and vaultSigner`, id);
      if (entry.signer) {
        if (!a.decl.signer) throw new CompileError(`${this.label(id)}: “${a.name}” is passed as signer but not declared as a signer`, id);
        flags |= ACCOUNT_SIGNER;
      }
      if (entry.vaultSigner) {
        if (!isVault) throw new CompileError(`${this.label(id)}: vaultSigner is only allowed in Invoke Vault Signed`, id);
        if (!a.decl.vaultSigner) throw new CompileError(`${this.label(id)}: “${a.name}” is passed as vaultSigner but not declared with vaultSigner`, id);
        flags |= ACCOUNT_VAULT_SIGNER;
        hasVaultSigner = true;
      }
      if (entry.writable && entry.dynamicWritable) throw new CompileError(`${this.label(id)}: “${a.name}” cannot be both writable and dynamic-writable`, id);
      if (entry.writable) {
        if (!a.decl.writable) throw new CompileError(`${this.label(id)}: “${a.name}” is passed writable but not declared writable`, id);
        flags |= ACCOUNT_WRITABLE;
      }
      if (entry.dynamicWritable) {
        if (!a.decl.dynamicWritable) throw new CompileError(`${this.label(id)}: “${a.name}” is passed dynamic-writable but not declared dynamic-writable`, id);
        flags |= ACCOUNT_DYNAMIC_WRITABLE;
      }
      records.push({ account: a.ref, flags });
    }
    if (isVault && !hasVaultSigner) throw new CompileError(`${this.label(id)}: Invoke Vault Signed requires at least one vaultSigner account`, id);
    let group = NO_INDEX;
    if (c.group) {
      const g = this.groups.get(c.group);
      if (g === undefined) throw new CompileError(`${this.label(id)}: unknown account group “${c.group}”`, id);
      group = g;
    }
    if (records.length > MAX_CPI_ACCOUNTS) throw new CompileError(`${this.label(id)}: at most 64 CPI accounts`, id);
    const when = this.dataSource(id, 'when') ? this.valueOf(id, 'when', 'bool', 'when') : undefined;
    const run = (c.parts ?? []).length > 0 ? this.segmentRun(n, 255, 'CPI data') : { start: this.segments.length, len: 0, regs: [], maxBytes: 0, lens: [] };
    if (run.maxBytes > MAX_CPI_DATA_LEN) throw new CompileError(`${this.label(id)}: CPI data exceeds 4096 bytes`, id);
    const accountStart = this.cpiAccounts.length;
    this.cpiAccounts.push(...records);
    const cpiIdx = this.cpis.length;
    if (cpiIdx >= 64) throw new CompileError(`${this.label(id)}: at most 64 CPI descriptors`, id);
    this.cpis.push({
      programAccount: prog.ref,
      accountGroup: group,
      accountStart,
      accountLen: records.length,
      segmentLen: run.len,
      segmentStart: run.len > 0 ? run.start : 0,
      maxDataLen: run.maxBytes,
    });
    this.cpiInfo.push({ index: cpiIdx, nodeId: id, program: prog.name, instruction: c.instruction, label: n.label || (isVault ? 'Invoke Vault Signed' : 'Invoke CPI') });
    const reads = [...run.regs, ...(when ? [when] : [])];
    const op = isVault ? OP_INVOKE_VAULT_SIGNED : OP_INVOKE;
    this.emit(id, reads, [], (R) => [packB4(op, cpiIdx, when ? R(when) : NO_INDEX, 0)], 1);
  }

  // --- final assembly ---

  run(): CompileResult {
    const naming: CompileNaming = {
      fixedAccounts: this.fixedAccounts.map((a) => a.name),
      rowAccounts: this.rowAccounts.map((a) => a.name),
      fixedInputs: this.fixedInputs.map((i) => i.name),
      rowInputs: this.rowInputs.map((i) => i.name),
      groups: this.graph.accountGroups.map((g) => g.name),
      cpis: this.cpiInfo,
      pcLabels: {},
    };
    const templateFlags = this.graph.meta.immutable ? TEMPLATE_FLAG_IMMUTABLE : 0;
    const fail = (): CompileResult => ({
      ok: false,
      nodePcMap: {},
      pcNodeMap: {},
      errors: this.errors,
      warnings: this.warnings,
      naming,
      templateFlags,
      effectiveMinDataLen: {},
    });

    this.declare();
    const entry = entryNode(this.graph);
    if (!entry) {
      this.error('The graph needs a “When Run” start block');
      return fail();
    }
    if (this.graph.nodes.filter((n) => n.kind === 'entry').length > 1) this.error('Only one “When Run” start block is allowed');
    this.collectChainNodes();

    // Register account pubkeys & discriminators first so the PUBKEYS table reads naturally.
    for (const a of [...this.fixedAccounts, ...this.rowAccounts]) {
      try {
        if (a.address) this.pubkeyIndex(decodeAddress(a.address));
        if (a.ownerA) this.pubkeyIndex(decodeAddress(a.ownerA));
        if (a.ownerB && a.ownerA) this.pubkeyIndex(decodeAddress(a.ownerB));
        if (a.discHex) this.blobOffset(hexDecode(a.discHex));
      } catch {
        // reported by declare()
      }
    }

    const root = this.withOut(() => this.compileChain(entry.id));
    if (this.rowAccounts.length > 0 && !this.hasForEach && this.errors.length === 0) {
      this.error('Row accounts are declared but no For Each Row loop uses them (remove the rows or add a loop)');
    }
    for (const r of this.bytesReads) {
      const d = r.acct.decl;
      const safe = d.strictReadonly || (this.cpis.length === 0 && !d.writable && !d.dynamicWritable);
      if (!safe) this.error(`${this.label(r.nodeId)}: byte reads of “${r.acct.name}” require it to be strict read-only (it may be aliased by a writable CPI)`, r.nodeId);
    }
    for (const n of this.graph.nodes) {
      if (n.kind === 'entry' || this.usedNodes.has(n.id)) continue;
      this.warn(
        isValueKind(n.kind) ? `${this.label(n.id)} is not used by any block` : `${this.label(n.id)} is not connected to the flow and will not run`,
        n.id,
      );
    }
    if (words(root) === 0 && this.errors.length === 0) this.error('The template has no instructions yet — drag blocks under “When Run”.');
    if (this.errors.length > 0) return fail();

    // Linearize.
    interface Lin {
      pc: number;
      inst: IrInst;
    }
    const lin: Lin[] = [];
    const loops: { header: number; bodyStart: number; end: number }[] = [];
    let pc = 0;
    const push = (inst: IrInst) => {
      lin.push({ pc, inst });
      pc += inst.len;
    };
    const flatten = (items: IrItem[]) => {
      for (const it of items) {
        if (it.t === 'inst') push(it);
        else if (it.t === 'if') {
          const thenW = words(it.then);
          const hasElse = it.else.length > 0 && words(it.else) > 0;
          const cond = it.cond;
          push({ t: 'inst', nodeId: it.nodeId, len: 1, reads: [cond], writes: [], enc: (R) => [packB4(OP_IF, R(cond), (thenW + 2) & 0xff, ((thenW + 2) >>> 8) & 0xff)] });
          flatten(it.then);
          if (hasElse) {
            const elseW = words(it.else);
            push({ t: 'inst', nodeId: it.nodeId, len: 1, reads: [], writes: [], enc: () => [packB4(OP_ELSE, 0, (elseW + 2) & 0xff, ((elseW + 2) >>> 8) & 0xff)] });
            flatten(it.else);
          }
          push({ t: 'inst', nodeId: it.nodeId, len: 1, reads: [], writes: [], enc: () => [packB4(OP_ENDIF, 0, 0, 0)] });
        } else {
          const bw = words(it.body);
          const header = pc;
          if (it.foreach) {
            push({ t: 'inst', nodeId: it.nodeId, len: 1, reads: [], writes: [], enc: () => [packB4(OP_FOREACH, 0, bw & 0xff, (bw >>> 8) & 0xff)] });
          } else {
            const count = it.count!;
            const max = it.maxPasses;
            push({ t: 'inst', nodeId: it.nodeId, len: 2, reads: [count], writes: [], enc: (R) => [packB4(OP_REPEAT, R(count), max, 0), packU16Pair(bw, 0)] });
          }
          const bodyStart = pc;
          flatten(it.body);
          loops.push({ header, bodyStart, end: pc });
        }
      }
    };
    flatten(root);
    const totalWords = pc;

    // Liveness intervals.
    interface Interval {
      v: VReg;
      start: number;
      end: number;
      crossing: boolean;
      local: boolean;
    }
    const intervals = new Map<number, Interval>();
    const touch = (v: VReg, at: number) => {
      const iv = intervals.get(v.id);
      if (!iv) intervals.set(v.id, { v, start: at, end: at, crossing: false, local: v.loop >= 0 });
      else {
        iv.start = Math.min(iv.start, at);
        iv.end = Math.max(iv.end, at);
      }
    };
    for (const { pc: at, inst } of lin) {
      for (const v of inst.writes) touch(v, at);
      for (const v of inst.reads) touch(v, at);
    }
    for (const iv of intervals.values()) {
      if (iv.local) continue;
      for (const L of loops) {
        if (iv.start < L.header && iv.end >= L.header) {
          iv.crossing = true;
          iv.end = Math.max(iv.end, L.end);
        }
      }
    }
    // Physical assignment per bank.
    const phys = new Map<number, number>();
    const carry = [0, 0, 0, 0];
    const total = [0, 0, 0, 0];
    for (let bank = 0 as Bank; bank <= 3; bank = (bank + 1) as Bank) {
      const ivs = [...intervals.values()].filter((iv) => iv.v.bank === bank).sort((a, b) => a.start - b.start || a.v.id - b.v.id);
      const assigned: Interval[][] = [];
      // Two intervals may share a register when one ends exactly where the other is defined (the
      // instruction reads its operands before writing its destination).
      const overlaps = (o: Interval, iv: Interval) => o.start === iv.start || (o.start < iv.end && iv.start < o.end);
      const fits = (slot: number, iv: Interval) => (assigned[slot] ?? []).every((o) => !overlaps(o, iv));
      const place = (iv: Interval, from: number) => {
        let slot = from;
        while (!fits(slot, iv)) slot += 1;
        (assigned[slot] ??= []).push(iv);
        phys.set(iv.v.id, slot);
        total[bank] = Math.max(total[bank]!, slot + 1);
        return slot;
      };
      for (const iv of ivs.filter((x) => x.crossing)) {
        const s = place(iv, 0);
        carry[bank] = Math.max(carry[bank]!, s + 1);
      }
      for (const iv of ivs.filter((x) => !x.crossing)) place(iv, iv.local ? carry[bank]! : 0);
      if (total[bank]! > BANK_LIMITS[bank]!) {
        this.error(`Too many simultaneously-live ${BANK_NAMES[bank]} values (${total[bank]} > ${BANK_LIMITS[bank]}); simplify or reuse variables`);
      }
    }
    if (this.errors.length > 0) return fail();
    const R: Resolver = (v) => {
      const p = phys.get(v.id);
      if (p === undefined) throw new Error(`unallocated register v${v.id}`);
      return p;
    };

    const code: number[] = [];
    const nodePcMap: Record<string, number[]> = {};
    const pcNodeMap: Record<number, string> = {};
    for (const { pc: at, inst } of lin) {
      let ws: number[];
      try {
        ws = inst.enc(R);
      } catch (e) {
        this.error(`Encoding failed: ${(e as Error).message}`, inst.nodeId);
        return fail();
      }
      if (ws.length !== inst.len) {
        this.error(`Internal: instruction length mismatch at pc ${at}`, inst.nodeId);
        return fail();
      }
      code.push(...ws);
      if (inst.nodeId) {
        (nodePcMap[inst.nodeId] ??= []).push(at);
        pcNodeMap[at] = inst.nodeId;
        const node = this.idx.nodeById.get(inst.nodeId);
        if (node) naming.pcLabels[at] = node.label || defaultNodeLabel(node.kind);
      }
    }
    if (code.length !== totalWords) {
      this.error('Internal: code length mismatch');
      return fail();
    }

    // Account constraints (auto-raising min data length to cover static reads & discriminators).
    const effectiveMinDataLen: Record<string, number> = {};
    const constraints: AccountConstraint[] = [];
    for (const a of [...this.fixedAccounts, ...this.rowAccounts]) {
      let flags = 0;
      if (a.signer) flags |= ACCOUNT_SIGNER;
      if (a.vaultSigner) flags |= ACCOUNT_VAULT_SIGNER;
      if (a.writable) flags |= ACCOUNT_WRITABLE;
      if (a.executable) flags |= ACCOUNT_EXECUTABLE;
      if (a.dynamicWritable) flags |= ACCOUNT_DYNAMIC_WRITABLE;
      if (a.strictReadonly) flags |= ACCOUNT_STRICT_READONLY;
      const disc = a.discHex ? hexDecode(a.discHex) : new Uint8Array(0);
      const discOffset = disc.length > 0 ? a.discOffset || 0 : 0;
      let minDataLen = Math.max(0, Math.floor(a.minDataLen || 0));
      const need = Math.max(this.requiredMinLen.get(a.name) ?? 0, disc.length > 0 ? discOffset + disc.length : 0);
      if (need > minDataLen) {
        this.warnings.push({ severity: 'info', message: `Account “${a.name}”: min data length raised ${minDataLen} → ${need} to cover static reads / discriminator`, accountName: a.name });
        minDataLen = need;
      }
      effectiveMinDataLen[a.name] = minDataLen;
      constraints.push({
        flags,
        addressIndex: a.address ? this.pubkeyIndex(decodeAddress(a.address)) : NO_INDEX,
        ownerAIndex: a.ownerA ? this.pubkeyIndex(decodeAddress(a.ownerA)) : NO_INDEX,
        ownerBIndex: a.ownerA && a.ownerB ? this.pubkeyIndex(decodeAddress(a.ownerB)) : NO_INDEX,
        minDataLen,
        discOffset,
        discBlobOffset: disc.length > 0 ? this.blobOffset(disc) : 0,
        discLen: disc.length,
      });
    }

    const meta = this.graph.meta;
    const stride = this.rowAccounts.length;
    let bytes: Uint8Array;
    try {
      bytes = encodeProgram({
        flags: meta.emitEvent ? PROGRAM_FLAG_EMIT_EVENT : 0,
        fixedAccountCount: this.fixedAccounts.length,
        batchStride: stride,
        batchMinIterations: stride > 0 ? meta.batchMinIterations : 0,
        batchMaxIterations: stride > 0 ? meta.batchMaxIterations : 0,
        fixedInputCount: this.fixedInputs.length,
        rowInputCount: this.rowInputs.length,
        accountGroupCount: this.graph.accountGroups.length,
        regsW64: total[0]!,
        regsW128: total[1]!,
        regsPk: total[2]!,
        regsBytes: total[3]!,
        carryLimitW64: carry[0]!,
        carryLimitW128: carry[1]!,
        carryLimitPk: carry[2]!,
        carryLimitBytes: carry[3]!,
        accounts: constraints,
        inputs: [...this.fixedInputs, ...this.rowInputs].map((i) => ({ inputType: INPUT_TYPE_CODES[i.type], maxLen: i.type === 'bytes' ? (i.maxLen ?? 0) : 0 })),
        constsU64: this.constsU64,
        code,
        cpis: this.cpis,
        cpiAccounts: this.cpiAccounts,
        segments: this.segments.map((s) => ({ kind: s.kind, register: s.reg ? R(s.reg) : NO_INDEX, offset: s.offset, len: s.len })),
        pubkeys: this.pubkeys,
        blob: Uint8Array.from(this.blob),
      });
    } catch (e) {
      this.error(`Encoding failed: ${(e as Error).message}`);
      return fail();
    }

    const verify = verifyProgram(bytes, { templateFlags });
    const parsed = verify.parsed ?? safeParse(bytes);
    const base: CompileResult = {
      ok: verify.ok,
      bytes,
      parsed,
      verify,
      nodePcMap,
      pcNodeMap,
      errors: this.errors,
      warnings: this.warnings,
      sizes: parsed ? sectionLayout(parsed.header) : undefined,
      naming,
      templateFlags,
      effectiveMinDataLen,
      payloadHashHex: hexEncode(sha256(bytes)),
    };
    if (parsed) {
      try {
        base.disassembly = disassembleTemplate(parsed, verify.manifest);
      } catch {
        // leave undefined
      }
    }
    if (!verify.ok) {
      const e = verify.error!;
      const nodeId = e.pc !== undefined ? nodeAtPc(pcNodeMap, e.pc) : undefined;
      this.errors.push({ severity: 'error', message: `Verifier rejected the bytecode: ${e.message}`, nodeId, pc: e.pc });
      return base;
    }
    base.manifest = verify.manifest;
    base.headerBytes = encodeTemplateAccountHeader({ flags: templateFlags, payloadLen: bytes.length, payloadHash: sha256(bytes), manifest: verify.manifest });

    // Lighthouse trailer.
    if (this.graph.postConditions.length > 0) {
      try {
        base.postConditions = resolvePostConditions(this.graph.postConditions, naming.fixedAccounts);
        const runtimeCount = this.fixedAccounts.length + stride * Math.max(meta.batchMaxIterations, 0);
        base.trailerBytes = encodePostConditionTrailer(base.postConditions, Math.max(runtimeCount, 1));
      } catch (e) {
        base.trailerError = (e as Error).message;
        this.warnings.push({ severity: 'warning', message: `Post-condition trailer: ${base.trailerError}` });
      }
    }
    return base;
  }
}

function safeParse(bytes: Uint8Array): ParsedProgram | undefined {
  try {
    return parseProgram(bytes);
  } catch {
    return undefined;
  }
}

/** Finds the node owning `pc` (or the closest preceding instruction). */
export function nodeAtPc(pcNodeMap: Record<number, string>, pc: number): string | undefined {
  for (let p = pc; p >= 0; p -= 1) if (pcNodeMap[p]) return pcNodeMap[p];
  return undefined;
}

/** Resolves Studio post-conditions (named or indexed accounts) into wire post-conditions. */
export function resolvePostConditions(pcs: readonly StudioPostCondition[], fixedAccountOrder: readonly string[]): PostCondition[] {
  return pcs.map((pc, i) => {
    let account: number;
    if (typeof pc.account === 'number') account = pc.account;
    else if (/^\d+$/.test(pc.account.trim())) account = Number(pc.account.trim());
    else {
      account = fixedAccountOrder.indexOf(pc.account);
      if (account < 0) throw new Error(`post-condition #${i + 1} references unknown account “${pc.account}”`);
    }
    const amount = () => {
      try {
        return parseBigInt(pc.amount ?? '0');
      } catch {
        throw new Error(`post-condition #${i + 1}: amount '${pc.amount}' is not an integer`);
      }
    };
    switch (pc.kind) {
      case 'solMinDelta':
        return { kind: 'solMinDelta', account, minDelta: amount() };
      case 'solMaxDebit':
        return { kind: 'solMaxDebit', account, maxDebit: amount() };
      case 'tokenMinDelta':
        return { kind: 'tokenMinDelta', account, minDelta: amount() };
      case 'tokenMaxDebit':
        return { kind: 'tokenMaxDebit', account, maxDebit: amount() };
      case 'tokenAuthorityUnchanged':
        return { kind: 'tokenAuthorityUnchanged', account };
      case 'accountOwnerIs':
        try {
          return { kind: 'accountOwnerIs', account, expectedOwner: decodeAddress(pc.owner ?? '') };
        } catch {
          throw new Error(`post-condition #${i + 1}: owner '${pc.owner ?? ''}' is not a valid address`);
        }
      case 'accountDataEq': {
        let expected: Uint8Array;
        try {
          expected = hexDecode(pc.expectedHex ?? '');
        } catch {
          throw new Error(`post-condition #${i + 1}: expected bytes are not valid hex`);
        }
        return { kind: 'accountDataEq', account, offset: pc.offset ?? 0, expected };
      }
    }
  });
}

/** Compiles a Studio graph into byte-exact, verified `BVM2`. Never throws. */
export function compileGraphToBvm2(graph: StudioGraph): CompileResult {
  const c = new GraphCompiler(graph);
  try {
    return c.run();
  } catch (e) {
    return {
      ok: false,
      nodePcMap: {},
      pcNodeMap: {},
      errors: [...c.errors, { severity: 'error', message: `Internal compiler error: ${(e as Error).message}` }],
      warnings: c.warnings,
      naming: { fixedAccounts: [], rowAccounts: [], fixedInputs: [], rowInputs: [], groups: [], cpis: [], pcLabels: {} },
      templateFlags: graph.meta?.immutable ? TEMPLATE_FLAG_IMMUTABLE : 0,
      effectiveMinDataLen: {},
    };
  }
}

export { INPUT_BYTES };
