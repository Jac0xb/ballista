import { sha256 } from '@noble/hashes/sha2.js';

import { inspectTemplate, type TemplateInspection } from './disassemble.js';
import { INSTRUCTIONS_SYSVAR_ADDRESS_BYTES } from './helpers.js';
import { expandInlineModules } from './modules.js';
import {
  TemplateSchema,
  readWidth,
  type AccountConstraint,
  type AccountReference,
  type DataPart,
  type Expression,
  type InputDefinition,
  type Literal,
  type ReadType,
  type Step,
  type Template,
  type TemplateInput,
  type ValueType,
} from './schema.js';
import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  ALU_FLAG_IMM_RHS,
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  CMP_FLAG_BOOL,
  CMP_FLAG_IMM_RHS,
  CMP_FLAG_SIGNED,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  EQ_FIXED_FLAG_BYTES,
  EQ_FIXED_FLAG_NE,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
  ITERATION_ACCOUNT_BIT,
  MAX_BOUND_PARAMS_BYTES,
  MAX_CODE_WORDS,
  MAX_CONSTS_U64,
  MAX_CPI_ACCOUNTS,
  MAX_CPI_DATA_LENGTH,
  MAX_CPI_DESCRIPTORS,
  MAX_EXPANDED_CPIS,
  MAX_GRANT_STATE_LENGTH,
  MAX_PDA_SEEDS,
  MAX_PDA_SEED_LENGTH,
  MAX_PUBKEYS,
  MAX_REGS_BYTES,
  MAX_REGS_PK,
  MAX_REGS_W128,
  MAX_REGS_W64,
  MAX_RETURN_DATA_LENGTH,
  MAX_TEMPLATE_PAYLOAD_LENGTH,
  MAX_VM_INSTRUCTIONS,
  MAX_WORST_CASE_VM_CU,
  MERKLE_FLAG_POSITIONAL,
  MIN_EMIT_TAG_LENGTH,
  MUL_DIV_FLAG_IS_U128,
  MUL_DIV_FLAG_ROUND_UP,
  NO_INDEX,
  POW10_FLAG_U128,
  POW10_FLAG_U64,
  PROGRAM_FLAG_EMIT_EVENT,
  PROGRAM_HEADER_LENGTH,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  RUN_EVENT_TAG_FAMILY,
  SLICE_FLAG_DYN_LEN,
  SLICE_FLAG_DYN_OFFSET,
  TEMPLATE_PROGRAM_MAGIC,
  TEMPLATE_PROGRAM_VERSION,
  accountMetaSub,
  alu128Sub,
  alu64Sub,
  clockSub,
  cmpCondition,
  computeCapabilityManifest,
  constKind,
  dataSegmentKind,
  inputTypeCode,
  ixMetaSub,
  opcode,
  packB4,
  packR3,
  parseProgram,
  readKindCode,
  signedDeltaMode,
  type CapabilityManifest,
  type ComputeManifestOptions,
  type RegisterBank,
} from './wire.js';

export type CompileStats = TemplateInspection;

/** Maps one emitted VM instruction back to the authoring step that produced it (using word offset `pc`). */
export interface SourceMapEntry {
  /** Word offset (`0..codeWordCount`) of this instruction's word 0, matching the VM's `pc`. */
  pc: number;
  /** Step path such as `steps[2]` or `steps[1].steps[0]`. */
  path: string;
  label?: string;
}

export interface CompiledTemplate {
  template: Template;
  bytes: Uint8Array;
  hash: Uint8Array;
  inputOrder: readonly string[];
  rowInputOrder: readonly string[];
  fixedAccountOrder: readonly string[];
  batchAccountOrder: readonly string[];
  accountGroupOrder: readonly string[];
  stats: CompileStats;
  manifest: CapabilityManifest;
  sourceMap: readonly SourceMapEntry[];
}

interface VRegRef {
  bank: RegisterBank;
  vreg: number;
}

interface ExpressionResult {
  bank: RegisterBank;
  vreg: number;
  type: ValueType;
  maxLength: number;
}

type Bindings = Map<string, ExpressionResult>;
type LoopKind = 'rows' | 'count';

interface IrSegment {
  kind: number;
  /** Virtual register ID (for non-literal segments), or `NO_INDEX` for `DATA_LITERAL`. */
  vreg: number;
  bank: RegisterBank | undefined;
  offset: number;
  len: number;
}

interface IrCpi {
  programAccount: number;
  accountGroup: number;
  accountStart: number;
  accountLen: number;
  segmentStart: number;
  segmentLen: number;
  maxDataLen: number;
}

interface IrInst {
  pc: number;
  wordCount: 1 | 2 | 3;
  op: number;
  /** Writes a virtual register, if any. */
  write?: VRegRef;
  /** Direct register operands read by this instruction. */
  reads: VRegRef[];
  /** Range of `IrSegment`s read by this instruction (for CPI / SHA256 / PDA / EMIT / SET_RETURN_DATA). */
  segRange?: [start: number, len: number];
  /** Encodes this instruction to 1..3 `u32` words once physical registers have been assigned. */
  encode: (phys: (bank: RegisterBank, vreg: number) => number) => number[];
}

interface LoopSpan {
  /** Word PC of the loop header (`OP_FOREACH` or `OP_REPEAT`). */
  startPc: number;
  /** Word PC of the first instruction inside the loop body. */
  bodyStartPc: number;
  /** Word PC of the last word inside the loop body (inclusive). */
  endPc: number;
  /** Carried virtual registers for this loop. */
  carried: VRegRef[];
}

interface IfAssignSpan {
  /** Word PC of `OP_ENDIF`. */
  endifPc: number;
  /** Outer virtual registers assigned inside this `if`/`else`. */
  assigned: VRegRef[];
}

const BANK_LIMITS: Readonly<Record<RegisterBank, number>> = {
  [BANK_W64]: MAX_REGS_W64,
  [BANK_W128]: MAX_REGS_W128,
  [BANK_PK]: MAX_REGS_PK,
  [BANK_BYTES]: MAX_REGS_BYTES,
};

const BANK_NAMES: Readonly<Record<RegisterBank, string>> = {
  [BANK_W64]: 'w64',
  [BANK_W128]: 'w128',
  [BANK_PK]: 'pk',
  [BANK_BYTES]: 'bytes',
};

function bankForType(type: ValueType): RegisterBank {
  if (type === 'u128' || type === 'i128') return BANK_W128;
  if (type === 'pubkey') return BANK_PK;
  if (type === 'bytes') return BANK_BYTES;
  return BANK_W64;
}

const readResultType: Record<ReadType, ValueType> = {
  bool: 'bool',
  u8: 'u64',
  u16: 'u64',
  u32: 'u64',
  i32: 'i64',
  u64: 'u64',
  i64: 'i64',
  u128: 'u128',
  i128: 'i128',
  pubkey: 'pubkey',
};

const inputResultType: Record<InputDefinition['type'], ValueType> = {
  bool: 'bool',
  u8: 'u64',
  u16: 'u64',
  u32: 'u64',
  i32: 'i64',
  u64: 'u64',
  i64: 'i64',
  u128: 'u128',
  pubkey: 'pubkey',
  bytes: 'bytes',
};

function literalKey(value: Literal): string {
  if (value.value instanceof Uint8Array) {
    return `${value.type}:${toHex(value.value)}`;
  }
  return `${value.type}:${String(value.value)}`;
}

function fitsU32(value: bigint): boolean {
  return value >= 0n && value <= 0xffff_ffffn;
}

function fitsI32(value: bigint): boolean {
  return value >= -0x8000_0000n && value <= 0x7fff_ffffn;
}

const IMM_BINARY_OPS = new Set([
  'add',
  'subtract',
  'multiply',
  'divide',
  'remainder',
  'min',
  'max',
  'shiftLeft',
  'shiftRight',
  'bitAnd',
  'bitOr',
  'bitXor',
  'equal',
  'notEqual',
  'lessThan',
  'lessThanOrEqual',
  'greaterThan',
  'greaterThanOrEqual',
]);

function isImmRhsLiteral(
  op: string,
  right: Expression,
): Extract<Literal, { type: 'u64' | 'i64' | 'u128' | 'i128' }> | undefined {
  if (!IMM_BINARY_OPS.has(op) || right.kind !== 'literal') return undefined;
  const lit = right.value;
  if ((lit.type === 'u64' || lit.type === 'u128') && fitsU32(lit.value)) return lit;
  if ((lit.type === 'i64' || lit.type === 'i128') && fitsI32(lit.value)) return lit;
  return undefined;
}

function flattenConjunction(condition: Expression, into: Expression[] = []): Expression[] {
  if (condition.kind === 'binary' && condition.op === 'and') {
    flattenConjunction(condition.left, into);
    flattenConjunction(condition.right, into);
    return into;
  }
  into.push(condition);
  return into;
}

interface LiteralUseStats {
  literal: Literal;
  nonImmUses: number;
  immUses: number;
}

function analyzeAst(steps: readonly Step[]): {
  usedInputs: Set<string>;
  inputUses: Map<string, number>;
  literals: Map<string, LiteralUseStats>;
  hasCpis: boolean;
} {
  const usedInputs = new Set<string>();
  const inputUses = new Map<string, number>();
  const literals = new Map<string, LiteralUseStats>();
  let hasCpis = false;

  const recordLit = (lit: Literal, isImm: boolean) => {
    const key = literalKey(lit);
    let entry = literals.get(key);
    if (!entry) {
      entry = { literal: lit, nonImmUses: 0, immUses: 0 };
      literals.set(key, entry);
    }
    if (isImm) entry.immUses += 1;
    else entry.nonImmUses += 1;
  };

  const visitParts = (parts: readonly DataPart[]) => {
    for (const p of parts) {
      if (p.kind === 'encoded') visitExpr(p.value);
    }
  };

  const visitExpr = (expr: Expression) => {
    switch (expr.kind) {
      case 'input':
        usedInputs.add(expr.name);
        inputUses.set(expr.name, (inputUses.get(expr.name) ?? 0) + 1);
        return;
      case 'literal':
        recordLit(expr.value, false);
        return;
      case 'binary':
        visitExpr(expr.left);
        if (isImmRhsLiteral(expr.op, expr.right)) {
          recordLit((expr.right as Extract<Expression, { kind: 'literal' }>).value, true);
        } else {
          visitExpr(expr.right);
        }
        return;
      case 'accountData':
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        return;
      case 'accountDataBytes':
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        if (typeof expr.length !== 'number') visitExpr(expr.length);
        return;
      case 'readBytes':
        visitExpr(expr.value);
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        return;
      case 'sliceBytes':
        visitExpr(expr.value);
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        if (typeof expr.length !== 'number') visitExpr(expr.length);
        return;
      case 'pda':
        for (const s of expr.seeds) visitExpr(s);
        if (expr.bump) visitExpr(expr.bump);
        return;
      case 'sha256':
        visitParts(expr.parts);
        return;
      case 'verifyMerkle':
        visitExpr(expr.leaf);
        visitExpr(expr.root);
        visitExpr(expr.proof);
        return;
      case 'multiplyDivide':
        visitExpr(expr.left);
        visitExpr(expr.right);
        visitExpr(expr.divisor);
        return;
      case 'powerOfTen':
        visitExpr(expr.exponent);
        return;
      case 'signedDelta':
        visitExpr(expr.after);
        visitExpr(expr.before);
        return;
      case 'neg':
      case 'abs':
      case 'not':
      case 'cast':
      case 'bytesLength':
        visitExpr(expr.value);
        return;
      case 'select':
        visitExpr(expr.condition);
        visitExpr(expr.ifTrue);
        visitExpr(expr.ifFalse);
        return;
      case 'instruction':
        visitExpr(expr.index);
        return;
      case 'instructionAccount':
        visitExpr(expr.index);
        visitExpr(expr.position);
        return;
      case 'instructionData':
        visitExpr(expr.index);
        visitExpr(expr.offset);
        return;
      case 'instructionDataBytes':
        visitExpr(expr.index);
        visitExpr(expr.offset);
        if (typeof expr.length !== 'number') visitExpr(expr.length);
        return;
      case 'readBoundParam':
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        return;
      case 'readBoundParamBytes':
        if (typeof expr.offset !== 'number') visitExpr(expr.offset);
        if (typeof expr.length !== 'number') visitExpr(expr.length);
        return;
      case 'dutchBounty':
        visitExpr(expr.min);
        visitExpr(expr.max);
        visitExpr(expr.duration);
        if (expr.readySlot) visitExpr(expr.readySlot);
        return;
      default:
        return;
    }
  };

  const visitSteps = (list: readonly Step[]) => {
    for (const s of list) {
      switch (s.kind) {
        case 'require':
          for (const c of flattenConjunction(s.condition)) visitExpr(c);
          break;
        case 'let':
        case 'assign':
        case 'writeGrantState':
          visitExpr(s.value);
          break;
        case 'if':
          visitExpr(s.condition);
          visitSteps(s.then);
          if (s.else) visitSteps(s.else);
          break;
        case 'breakIf':
          visitExpr(s.condition);
          break;
        case 'invoke':
        case 'invokeVaultSigned':
          hasCpis = true;
          visitParts(s.data);
          if (s.when) visitExpr(s.when);
          break;
        case 'emit':
        case 'setReturnData':
          visitParts(s.parts);
          break;
        case 'forEach':
          visitSteps(s.steps);
          break;
        case 'repeat':
          visitExpr(s.count);
          visitSteps(s.steps);
          break;
        default:
          break;
      }
    }
  };

  visitSteps(steps);
  return { usedInputs, inputUses, literals, hasCpis };
}

function collectAssignTargetsInBlock(steps: readonly Step[], into = new Set<string>()): Set<string> {
  for (const s of steps) {
    if (s.kind === 'assign') into.add(s.name);
    else if (s.kind === 'if') {
      collectAssignTargetsInBlock(s.then, into);
      if (s.else) collectAssignTargetsInBlock(s.else, into);
    }
  }
  return into;
}

class Writer {
  readonly bytes: number[] = [];
  u8(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xff) throw new RangeError(`Expected u8, got ${value}`);
    this.bytes.push(value);
  }
  u16(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xffff) throw new RangeError(`Expected u16, got ${value}`);
    this.bytes.push(value & 0xff, (value >>> 8) & 0xff);
  }
  u32(value: number): void {
    if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) throw new RangeError(`Expected u32, got ${value}`);
    this.bytes.push(value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, (value >>> 24) & 0xff);
  }
  u64(value: bigint): void {
    const encoded = BigInt.asUintN(64, value);
    for (let i = 0; i < 8; i += 1) this.bytes.push(Number((encoded >> BigInt(i * 8)) & 0xffn));
  }
  bigint(value: bigint, byteLength: number): void {
    const encoded = BigInt.asUintN(byteLength * 8, value);
    for (let i = 0; i < byteLength; i += 1) this.bytes.push(Number((encoded >> BigInt(i * 8)) & 0xffn));
  }
  raw(value: Uint8Array | readonly number[]): void {
    this.bytes.push(...value);
  }
  finish(): Uint8Array {
    return Uint8Array.from(this.bytes);
  }
}

class Compiler {
  readonly template: Template;
  readonly inputEntries: [string, InputDefinition][];
  readonly rowInputEntries: [string, InputDefinition][];
  readonly fixedEntries: [string, AccountConstraint][];
  readonly batchEntries: [string, AccountConstraint][];
  readonly inputIndices = new Map<string, number>();
  readonly rowInputIndices = new Map<string, number>();
  readonly fixedIndices = new Map<string, number>();
  readonly batchIndices = new Map<string, number>();
  readonly accountGroupIndices = new Map<string, number>();

  readonly fixedInputs = new Map<string, ExpressionResult>();
  readonly hoistedConstants = new Map<string, ExpressionResult>();
  readonly inputUses: Map<string, number>;
  readonly literalStats: Map<string, LiteralUseStats>;
  readonly hasCpis: boolean;

  readonly constsU64: bigint[] = [];
  readonly constU64Indices = new Map<bigint, number>();
  readonly pubkeys: Uint8Array[] = [];
  readonly pubkeyIndices = new Map<string, number>();
  readonly blob: number[] = [];

  readonly ir: IrInst[] = [];
  readonly cpis: IrCpi[] = [];
  readonly cpiAccounts: Uint8Array[] = [];
  readonly segments: IrSegment[] = [];
  readonly requiredDataLength = new Map<string, number>();
  readonly sourceMap: SourceMapEntry[] = [];
  readonly loopSpans: LoopSpan[] = [];
  readonly ifAssignSpans: IfAssignSpan[] = [];

  readonly nextVreg: Record<RegisterBank, number> = {
    [BANK_W64]: 0,
    [BANK_W128]: 0,
    [BANK_PK]: 0,
    [BANK_BYTES]: 0,
  };
  currentWordPc = 0;
  location: { path: string; label?: string } = { path: 'template' };
  hasInvoked = false;
  returnDataSet = false;

  constructor(template: Template) {
    this.template = template;
    this.inputEntries = Object.entries(template.inputs);
    this.rowInputEntries = Object.entries(template.batch?.rowInputs ?? {});
    this.fixedEntries = Object.entries(template.accounts);
    this.batchEntries = Object.entries(template.batch?.row ?? {});
    this.inputEntries.forEach(([name], i) => this.inputIndices.set(name, i));
    this.rowInputEntries.forEach(([name], i) => this.rowInputIndices.set(name, i));
    this.fixedEntries.forEach(([name], i) => this.fixedIndices.set(name, i));
    this.batchEntries.forEach(([name], i) => this.batchIndices.set(name, i));
    template.accountGroups.forEach((name, i) => this.accountGroupIndices.set(name, i));

    const analysis = analyzeAst(template.steps);
    this.inputUses = analysis.inputUses;
    this.literalStats = analysis.literals;
    this.hasCpis = analysis.hasCpis;
  }

  compile(options: ComputeManifestOptions = {}): CompiledTemplate {
    // 1. Hoist used fixed inputs before the first step.
    for (const [name, definition] of this.inputEntries) {
      if (!this.inputUses.has(name)) continue;
      const index = this.inputIndices.get(name)!;
      this.location = { path: `inputs.${name}` };
      const type = inputResultType[definition.type];
      const maxLength = definition.type === 'bytes' ? definition.maxLength : 0;
      const dst = this.allocVreg(type);
      this.pushIr(1, opcode.loadInput, {
        write: dst,
        reads: [],
        encode: (phys) => [packB4(opcode.loadInput, phys(dst.bank, dst.vreg), index, 0)],
      });
      this.fixedInputs.set(name, { bank: dst.bank, vreg: dst.vreg, type, maxLength });
    }

    // 2. Hoist constants that are used in non-IMM positions or repeatedly enough to beat IMM_RHS.
    let constantIndex = 0;
    for (const [key, stat] of this.literalStats) {
      const shouldHoist =
        stat.nonImmUses > 0 ||
        ((stat.literal.type === 'u64' || stat.literal.type === 'i64') && stat.immUses >= 4) ||
        ((stat.literal.type === 'u128' || stat.literal.type === 'i128') && stat.immUses >= 7);
      if (!shouldHoist) continue;
      this.location = { path: `constants[${constantIndex}]` };
      constantIndex += 1;
      this.hoistedConstants.set(key, this.emitLiteral(stat.literal));
    }

    // 3. Compile steps into typed-bank IR.
    this.location = { path: 'template' };
    this.compileSteps(this.template.steps, undefined, 0, new Map(), new Set(), new Set(), new Set(), 'steps');

    if (this.ir.length > MAX_VM_INSTRUCTIONS) {
      throw new RangeError(`Template uses ${this.ir.length} VM instructions; maximum is ${MAX_VM_INSTRUCTIONS}`);
    }
    if (this.currentWordPc === 0 || this.currentWordPc > MAX_CODE_WORDS) {
      throw new RangeError(`Template uses ${this.currentWordPc} code words; maximum is ${MAX_CODE_WORDS}`);
    }
    if (this.cpis.length > MAX_CPI_DESCRIPTORS) {
      throw new RangeError(`Template uses ${this.cpis.length} CPI descriptors; maximum is ${MAX_CPI_DESCRIPTORS}`);
    }
    if (this.constsU64.length > MAX_CONSTS_U64) {
      throw new RangeError(`Template uses ${this.constsU64.length} u64 constants; maximum is ${MAX_CONSTS_U64}`);
    }

    // 4. Two-zone per-bank linear-scan register allocation with loop partitioning (`carry_limit_*`).
    const allocation = this.allocateRegisters();

    // 5. Encode account constraints (after steps have raised inferred minDataLength floors).
    const accountRecords: Uint8Array[] = [];
    for (const [name, constraint] of this.fixedEntries) {
      accountRecords.push(this.compileAccountConstraint(constraint, this.requiredDataLength.get(fixedKey(name)) ?? 0));
    }
    for (const [name, constraint] of this.batchEntries) {
      accountRecords.push(this.compileAccountConstraint(constraint, this.requiredDataLength.get(rowKey(name)) ?? 0));
    }
    if (this.pubkeys.length > MAX_PUBKEYS) {
      throw new RangeError(`Template uses ${this.pubkeys.length} pubkey constants; maximum is ${MAX_PUBKEYS}`);
    }
    if (this.blob.length > 0xffff) {
      throw new RangeError('Template blob exceeds 65535 bytes');
    }

    // 6. Encode input descriptors (4B each).
    const inputRecords: Uint8Array[] = [];
    for (const [, def] of this.inputEntries) inputRecords.push(this.compileInput(def));
    for (const [, def] of this.rowInputEntries) inputRecords.push(this.compileInput(def));

    // 7. Encode code stream words.
    const codeWriter = new Writer();
    for (const inst of this.ir) {
      const words = inst.encode(allocation.phys);
      if (words.length !== inst.wordCount) {
        throw new Error(`Internal compiler error: expected ${inst.wordCount} words, encoded ${words.length}`);
      }
      for (const word of words) codeWriter.u32(word);
    }

    // 8. Encode CPI descriptors (12B each) and DataSegments (6B each).
    const cpiWriter = new Writer();
    for (const cpi of this.cpis) {
      cpiWriter.u8(cpi.programAccount);
      cpiWriter.u8(cpi.accountGroup);
      cpiWriter.u16(cpi.accountStart);
      cpiWriter.u8(cpi.accountLen);
      cpiWriter.u8(cpi.segmentLen);
      cpiWriter.u16(cpi.segmentStart);
      cpiWriter.u16(cpi.maxDataLen);
      cpiWriter.raw([0, 0]);
    }

    const segWriter = new Writer();
    for (const seg of this.segments) {
      segWriter.u8(seg.kind);
      segWriter.u8(seg.bank === undefined ? NO_INDEX : allocation.phys(seg.bank, seg.vreg));
      segWriter.u16(seg.offset);
      segWriter.u16(seg.len);
    }

    // 9. Compute exact section offsets and write 48B ProgramHeader.
    const offInputs = PROGRAM_HEADER_LENGTH + 16 * (this.fixedEntries.length + this.batchEntries.length);
    const offConsts = offInputs + 4 * (this.inputEntries.length + this.rowInputEntries.length);
    const offCode = offConsts + 8 * this.constsU64.length;
    const offCpis = offCode + 4 * this.currentWordPc;
    const offCpiAccounts = offCpis + 12 * this.cpis.length;
    const offSegments = offCpiAccounts + 2 * this.cpiAccounts.length;
    const offPubkeys = offSegments + 6 * this.segments.length;
    const offBlob = offPubkeys + 32 * this.pubkeys.length;

    const header = new Writer();
    header.raw(TEMPLATE_PROGRAM_MAGIC);
    header.u8(TEMPLATE_PROGRAM_VERSION);
    header.u8(this.template.emitEvent ? PROGRAM_FLAG_EMIT_EVENT : 0);
    header.u8(this.fixedEntries.length);
    header.u8(this.batchEntries.length);
    header.u8(this.template.batch?.minIterations ?? 0);
    header.u8(this.template.batch?.maxIterations ?? 0);
    header.u8(this.inputEntries.length);
    header.u8(this.rowInputEntries.length);
    header.u8(this.template.accountGroups.length);
    header.u8(allocation.counts[BANK_W64]);
    header.u8(allocation.counts[BANK_W128]);
    header.u8(allocation.counts[BANK_PK]);
    header.u8(allocation.counts[BANK_BYTES]);
    header.u8(allocation.carryLimits[BANK_W64]);
    header.u8(allocation.carryLimits[BANK_W128]);
    header.u8(allocation.carryLimits[BANK_PK]);
    header.u8(allocation.carryLimits[BANK_BYTES]);
    header.u8(this.constsU64.length);
    header.u8(this.cpis.length);
    header.u8(this.pubkeys.length);
    header.u16(this.currentWordPc);
    header.u16(this.cpiAccounts.length);
    header.u16(this.segments.length);
    header.u16(this.blob.length);
    header.u16(offInputs);
    header.u16(offConsts);
    header.u16(offCode);
    header.u16(offCpis);
    header.u16(offCpiAccounts);
    header.u16(offSegments);
    header.u16(offPubkeys);
    header.u16(offBlob);

    const output = new Writer();
    output.raw(header.finish());
    for (const rec of accountRecords) output.raw(rec);
    for (const rec of inputRecords) output.raw(rec);
    for (const c of this.constsU64) output.u64(c);
    output.raw(codeWriter.finish());
    output.raw(cpiWriter.finish());
    for (const rec of this.cpiAccounts) output.raw(rec);
    output.raw(segWriter.finish());
    for (const pk of this.pubkeys) output.raw(pk);
    output.raw(this.blob);

    const bytes = output.finish();
    if (bytes.length > MAX_TEMPLATE_PAYLOAD_LENGTH) {
      throw new RangeError(`Compiled template is ${bytes.length} bytes; maximum is ${MAX_TEMPLATE_PAYLOAD_LENGTH}`);
    }

    const parsed = parseProgram(bytes);
    const manifest = computeCapabilityManifest(parsed, options);
    if (manifest.maxExpandedCpis > MAX_EXPANDED_CPIS) {
      throw new RangeError(`Template can expand to ${manifest.maxExpandedCpis} CPIs; maximum is ${MAX_EXPANDED_CPIS}`);
    }
    if (manifest.worstCaseVmCu > MAX_WORST_CASE_VM_CU) {
      throw new RangeError(
        `Template worst-case VM CU (${manifest.worstCaseVmCu}) exceeds limit of ${MAX_WORST_CASE_VM_CU}`,
      );
    }

    const stats = inspectTemplate(bytes, options);
    return {
      template: this.template,
      bytes,
      hash: sha256(bytes),
      inputOrder: this.inputEntries.map(([name]) => name),
      rowInputOrder: this.rowInputEntries.map(([name]) => name),
      fixedAccountOrder: this.fixedEntries.map(([name]) => name),
      batchAccountOrder: this.batchEntries.map(([name]) => name),
      accountGroupOrder: [...this.template.accountGroups],
      stats,
      manifest,
      sourceMap: this.sourceMap,
    };
  }

  allocVreg(type: ValueType): VRegRef {
    const bank = bankForType(type);
    const vreg = this.nextVreg[bank];
    this.nextVreg[bank] = vreg + 1;
    return { bank, vreg };
  }

  pushIr(
    wordCount: 1 | 2 | 3,
    op: number,
    spec: Omit<IrInst, 'pc' | 'wordCount' | 'op'>,
  ): number {
    const pc = this.currentWordPc;
    this.ir.push({ pc, wordCount, op, ...spec });
    this.sourceMap.push({ pc, ...this.location });
    this.currentWordPc += wordCount;
    return pc;
  }

  emitMove(source: ExpressionResult): ExpressionResult {
    const dst = this.allocVreg(source.type);
    this.pushIr(1, opcode.move, {
      write: dst,
      reads: [{ bank: source.bank, vreg: source.vreg }],
      encode: (phys) => [packB4(opcode.move, dst.bank, phys(dst.bank, dst.vreg), phys(source.bank, source.vreg))],
    });
    return { bank: dst.bank, vreg: dst.vreg, type: source.type, maxLength: source.maxLength };
  }

  emitMoveInto(target: ExpressionResult, source: ExpressionResult): void {
    if (target.bank === source.bank && target.vreg === source.vreg) return;
    this.pushIr(1, opcode.move, {
      write: { bank: target.bank, vreg: target.vreg },
      reads: [{ bank: source.bank, vreg: source.vreg }],
      encode: (phys) => [packB4(opcode.move, target.bank, phys(target.bank, target.vreg), phys(source.bank, source.vreg))],
    });
  }

  sharesVreg(name: string, ref: VRegRef, bindings: Bindings): boolean {
    for (const [other, val] of bindings) {
      if (other !== name && val.bank === ref.bank && val.vreg === ref.vreg) return true;
    }
    for (const [key, val] of this.hoistedConstants) {
      if (val.bank === ref.bank && val.vreg === ref.vreg) {
        const stat = this.literalStats.get(key);
        return (stat ? stat.nonImmUses + stat.immUses : 0) > 1;
      }
    }
    for (const [input, val] of this.fixedInputs) {
      if (val.bank === ref.bank && val.vreg === ref.vreg) {
        return (this.inputUses.get(input) ?? 0) > 1;
      }
    }
    return false;
  }

  compileAccountConstraint(constraint: AccountConstraint, inferredMinDataLength: number): Uint8Array {
    const writer = new Writer();
    const flags =
      (constraint.signer ? ACCOUNT_SIGNER : 0) |
      (constraint.vaultSigner ? ACCOUNT_VAULT_SIGNER : 0) |
      (constraint.writable ? ACCOUNT_WRITABLE : 0) |
      (constraint.executable ? ACCOUNT_EXECUTABLE : 0) |
      (constraint.dynamicWritable ? ACCOUNT_DYNAMIC_WRITABLE : 0) |
      (constraint.strictReadonly ? ACCOUNT_STRICT_READONLY : 0);
    const addrIdx = constraint.address ? this.addPubkey(constraint.address) : NO_INDEX;
    const ownerList = constraint.owners ?? (constraint.owner ? [constraint.owner] : []);
    const ownerAIdx = ownerList[0] ? this.addPubkey(ownerList[0]) : NO_INDEX;
    const ownerBIdx = ownerList[1] ? this.addPubkey(ownerList[1]) : NO_INDEX;

    let discOffset = 0;
    let discBlobOffset = 0;
    let discLen = 0;
    if (constraint.discriminator) {
      discOffset = constraint.discriminator.offset;
      discLen = constraint.discriminator.bytes.length;
      discBlobOffset = this.addBlob(constraint.discriminator.bytes);
    }
    const minDataLen = Math.max(constraint.minDataLength, inferredMinDataLength, discLen > 0 ? discOffset + discLen : 0);

    writer.u8(flags);
    writer.u8(addrIdx);
    writer.u8(ownerAIdx);
    writer.u8(ownerBIdx);
    writer.u32(minDataLen);
    writer.u16(discOffset);
    writer.u16(discBlobOffset);
    writer.u8(discLen);
    writer.raw([0, 0, 0]);
    return writer.finish();
  }

  compileInput(input: InputDefinition): Uint8Array {
    const writer = new Writer();
    writer.u8(inputTypeCode[input.type]);
    writer.u8(0);
    writer.u16(input.type === 'bytes' ? input.maxLength : 0);
    return writer.finish();
  }

  compileSteps(
    steps: readonly Step[],
    loop: LoopKind | undefined,
    ifDepth: number,
    bindings: Bindings,
    carried: Set<string>,
    loopLocals: Set<string>,
    mutableNames: Set<string>,
    path: string,
  ): void {
    for (const [index, current] of steps.entries()) {
      const stepPath = `${path}[${index}]`;
      this.location = { path: stepPath, ...(current.label ? { label: current.label } : {}) };

      if (current.kind === 'forEach' || current.kind === 'repeat') {
        if (loop) throw new TypeError('Nested loops are not supported');
        const carriedNames = new Set<string>();
        const carriedRefs: VRegRef[] = [];
        for (const name of current.carry ?? []) {
          let binding = bindings.get(name);
          if (!binding) throw new TypeError(`Carried variable must be defined before the loop: ${name}`);
          if (this.sharesVreg(name, binding, bindings)) {
            binding = this.emitMove(binding);
            bindings.set(name, binding);
          }
          carriedNames.add(name);
          carriedRefs.push({ bank: binding.bank, vreg: binding.vreg });
        }

        const preLoopInvoked = this.hasInvoked;
        let loopIrIdx: number;
        let startPc: number;
        let bodyStartPc: number;
        if (current.kind === 'repeat') {
          const count = this.compileExpression(current.count, undefined, bindings);
          requireType(count, 'u64', 'repeat count');
          loopIrIdx = this.ir.length;
          startPc = this.pushIr(2, opcode.repeat, {
            reads: [{ bank: count.bank, vreg: count.vreg }],
            encode: () => [0, 0],
          });
          bodyStartPc = this.currentWordPc;
          this.compileSteps(current.steps, 'count', 0, new Map(bindings), carriedNames, new Set(), new Set(carriedNames), `${stepPath}.steps`);
          const bodyWords = this.currentWordPc - bodyStartPc;
          if (bodyWords < 1 || bodyWords > 0xffff) throw new RangeError(`Invalid repeat body word length: ${bodyWords}`);
          const countVreg = count.vreg;
          const max = current.max;
          this.ir[loopIrIdx]!.encode = (phys) => [
            packB4(opcode.repeat, phys(BANK_W64, countVreg), max, 0),
            packB4(bodyWords & 0xff, (bodyWords >>> 8) & 0xff, 0, 0),
          ];
        } else {
          loopIrIdx = this.ir.length;
          startPc = this.pushIr(1, opcode.forEach, {
            reads: [],
            encode: () => [0],
          });
          bodyStartPc = this.currentWordPc;
          this.compileSteps(current.steps, 'rows', 0, new Map(bindings), carriedNames, new Set(), new Set(carriedNames), `${stepPath}.steps`);
          const bodyWords = this.currentWordPc - bodyStartPc;
          if (bodyWords < 1 || bodyWords > 0xffff) throw new RangeError(`Invalid forEach body word length: ${bodyWords}`);
          this.ir[loopIrIdx]!.encode = () => [
            packB4(opcode.forEach, 0, bodyWords & 0xff, (bodyWords >>> 8) & 0xff),
          ];
        }
        this.loopSpans.push({ startPc, bodyStartPc, endPc: this.currentWordPc - 1, carried: carriedRefs });
        this.hasInvoked = preLoopInvoked;
      } else if (current.kind === 'if') {
        if (ifDepth + 1 > 4) throw new RangeError('Structured if nesting exceeds maximum depth of 4');
        // Ensure any outer variable assigned inside then/else owns an unshared register.
        const targets = collectAssignTargetsInBlock(current.then);
        if (current.else) collectAssignTargetsInBlock(current.else, targets);
        const outerAssigned: VRegRef[] = [];
        const branchMutable = new Set(mutableNames);
        for (const targetName of targets) {
          let binding = bindings.get(targetName);
          if (!binding) continue;
          if (loop && !carried.has(targetName) && !loopLocals.has(targetName)) continue;
          if (this.sharesVreg(targetName, binding, bindings)) {
            binding = this.emitMove(binding);
            bindings.set(targetName, binding);
          }
          outerAssigned.push({ bank: binding.bank, vreg: binding.vreg });
          branchMutable.add(targetName);
        }

        const cond = this.compileExpression(current.condition, loop, bindings);
        requireType(cond, 'bool', 'if condition');
        const ifIrIdx = this.ir.length;
        const ifPc = this.pushIr(1, opcode.if, {
          reads: [{ bank: cond.bank, vreg: cond.vreg }],
          encode: () => [0],
        });

        const preInvoked = this.hasInvoked;
        const preRetSet = this.returnDataSet;

        this.compileSteps(
          current.then,
          loop,
          ifDepth + 1,
          new Map(bindings),
          carried,
          new Set(loopLocals),
          branchMutable,
          `${stepPath}.then`,
        );
        const thenInvoked = this.hasInvoked;
        const thenRetSet = this.returnDataSet;

        if (current.else && current.else.length > 0) {
          const elseIrIdx = this.ir.length;
          const elsePc = this.pushIr(1, opcode.else, { reads: [], encode: () => [0] });
          const ifSkip = elsePc - ifPc + 1;
          if (ifSkip < 3 || ifSkip > 0xffff) throw new RangeError(`Invalid if skip offset: ${ifSkip}`);
          const condVreg = cond.vreg;
          this.ir[ifIrIdx]!.encode = (phys) => [
            packB4(opcode.if, phys(BANK_W64, condVreg), ifSkip & 0xff, (ifSkip >>> 8) & 0xff),
          ];

          this.hasInvoked = preInvoked;
          this.returnDataSet = preRetSet;
          this.compileSteps(
            current.else,
            loop,
            ifDepth + 1,
            new Map(bindings),
            carried,
            new Set(loopLocals),
            branchMutable,
            `${stepPath}.else`,
          );
          const elseInvoked = this.hasInvoked;
          const elseRetSet = this.returnDataSet;

          const endifPc = this.pushIr(1, opcode.endif, { reads: [], encode: () => [packB4(opcode.endif, 0, 0, 0)] });
          const elseSkip = endifPc - elsePc + 1;
          if (elseSkip < 3 || elseSkip > 0xffff) throw new RangeError(`Invalid else skip offset: ${elseSkip}`);
          this.ir[elseIrIdx]!.encode = () => [packB4(opcode.else, 0, elseSkip & 0xff, (elseSkip >>> 8) & 0xff)];

          this.hasInvoked = thenInvoked && elseInvoked;
          this.returnDataSet = thenRetSet || elseRetSet;
          if (outerAssigned.length > 0) this.ifAssignSpans.push({ endifPc, assigned: outerAssigned });
        } else {
          const endifPc = this.pushIr(1, opcode.endif, { reads: [], encode: () => [packB4(opcode.endif, 0, 0, 0)] });
          const ifSkip = endifPc - ifPc + 1;
          if (ifSkip < 3 || ifSkip > 0xffff) throw new RangeError(`Invalid if skip offset: ${ifSkip}`);
          const condVreg = cond.vreg;
          this.ir[ifIrIdx]!.encode = (phys) => [
            packB4(opcode.if, phys(BANK_W64, condVreg), ifSkip & 0xff, (ifSkip >>> 8) & 0xff),
          ];

          this.hasInvoked = preInvoked;
          this.returnDataSet = preRetSet || thenRetSet;
          if (outerAssigned.length > 0) this.ifAssignSpans.push({ endifPc, assigned: outerAssigned });
        }
      } else if (current.kind === 'breakIf') {
        if (!loop) throw new TypeError('breakIf is only valid inside a loop');
        const cond = this.compileExpression(current.condition, loop, bindings);
        requireType(cond, 'bool', 'breakIf condition');
        this.pushIr(1, opcode.breakIf, {
          reads: [{ bank: cond.bank, vreg: cond.vreg }],
          encode: (phys) => [packB4(opcode.breakIf, phys(BANK_W64, cond.vreg), 0, 0)],
        });
      } else if (current.kind === 'let') {
        if (bindings.has(current.name)) throw new TypeError(`Variable already defined: ${current.name}`);
        let value = this.compileExpression(current.value, loop, bindings);
        if ([...mutableNames].some((n) => {
          const c = bindings.get(n);
          return c !== undefined && c.bank === value.bank && c.vreg === value.vreg;
        })) {
          value = this.emitMove(value);
        }
        bindings.set(current.name, value);
        if (loop) loopLocals.add(current.name);
      } else if (current.kind === 'assign') {
        if (!loop && ifDepth === 0) throw new TypeError('assign is only valid inside a loop or if/else block');
        const binding = bindings.get(current.name);
        if (!binding) throw new TypeError(`Unknown variable: ${current.name}`);
        if (loop && !carried.has(current.name) && !(ifDepth > 0 && loopLocals.has(current.name))) {
          throw new TypeError(`assign target must be listed in the loop's carry: ${current.name}`);
        }
        const value = this.compileExpression(current.value, loop, bindings);
        if (value.type !== binding.type || (value.type === 'bytes' && value.maxLength > binding.maxLength)) {
          throw new TypeError(`assign to ${current.name} must keep its ${binding.type} type and size`);
        }
        this.emitMoveInto(binding, value);
      } else if (current.kind === 'require') {
        for (const conjunct of flattenConjunction(current.condition)) {
          const cond = this.compileExpression(conjunct, loop, bindings);
          requireType(cond, 'bool', 'require condition');
          this.pushIr(1, opcode.require, {
            reads: [{ bank: cond.bank, vreg: cond.vreg }],
            encode: (phys) => [packB4(opcode.require, phys(BANK_W64, cond.vreg), 0, 0)],
          });
        }
      } else if (current.kind === 'revalidateAccount') {
        const acctRef = this.encodeAccountReference(current.account, loop);
        this.pushIr(1, opcode.revalidateAccount, {
          reads: [],
          encode: () => [packB4(opcode.revalidateAccount, acctRef, 0, 0)],
        });
      } else if (current.kind === 'captureReturnData') {
        if (bindings.has(current.name)) throw new TypeError(`Variable already defined: ${current.name}`);
        let expectedProg = NO_INDEX;
        if (current.expectedProgram) {
          const constraint = this.constraintFor(current.expectedProgram, loop);
          if (!constraint.executable) {
            throw new TypeError('captureReturnData expectedProgram account must require executable=true');
          }
          expectedProg = this.encodeAccountReference(current.expectedProgram, loop);
        } else if (!this.hasInvoked) {
          throw new TypeError('captureReturnData without expectedProgram requires a prior unconditional invoke');
        }
        const dst = this.allocVreg('bytes');
        this.pushIr(1, opcode.captureReturnData, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.captureReturnData, phys(BANK_BYTES, dst.vreg), expectedProg, 0)],
        });
        bindings.set(current.name, {
          bank: BANK_BYTES,
          vreg: dst.vreg,
          type: 'bytes',
          maxLength: MAX_RETURN_DATA_LENGTH,
        });
        if (loop) loopLocals.add(current.name);
      } else if (current.kind === 'guardSignerGroup') {
        const groupIdx = this.groupIndex(current.group);
        const signerRef = this.encodeAccountReference(current.signer, loop);
        let allowedMask = 0n;
        for (const allowedRef of current.allowed ?? []) {
          if (allowedRef.kind === 'account') {
            const idx = this.fixedIndices.get(allowedRef.name);
            if (idx === undefined) throw new TypeError(`Unknown fixed account: ${allowedRef.name}`);
            allowedMask |= 1n << BigInt(idx);
          } else {
            if (loop !== 'rows') throw new TypeError('Iteration accounts are only valid inside forEach');
            const idx = this.batchIndices.get(allowedRef.name);
            if (idx === undefined) throw new TypeError(`Unknown batch account: ${allowedRef.name}`);
            allowedMask |= 1n << BigInt(this.fixedEntries.length + idx);
          }
        }
        const flags =
          (current.requireSortedUnique ? GUARD_FLAG_REQUIRE_SORTED_UNIQUE : 0) |
          (current.allowSignerWritable ? GUARD_FLAG_ALLOW_SIGNER_WRITABLE : 0);
        const lo = Number(allowedMask & 0xffff_ffffn);
        const hi = Number((allowedMask >> 32n) & 0xffff_ffffn);
        this.pushIr(3, opcode.guardSignerGroup, {
          reads: [],
          encode: () => [packB4(opcode.guardSignerGroup, flags, groupIdx, signerRef), lo >>> 0, hi >>> 0],
        });
      } else if (current.kind === 'emit' || current.kind === 'setReturnData') {
        this.compileOutput(current, loop, bindings);
      } else if (current.kind === 'invoke' || current.kind === 'invokeVaultSigned') {
        this.compileInvoke(current, current.kind === 'invokeVaultSigned', loop, bindings);
        if (!current.when) this.hasInvoked = true;
      } else if (current.kind === 'writeGrantState') {
        const width = readWidth[current.type];
        if (!Number.isInteger(current.offset) || current.offset < 0 || current.offset + width > MAX_GRANT_STATE_LENGTH) {
          throw new RangeError(
            `writeGrantState ${current.type} at offset ${current.offset} exceeds ${MAX_GRANT_STATE_LENGTH} bytes`,
          );
        }
        const val = this.compileExpression(current.value, loop, bindings);
        const expected = readResultType[current.type];
        requireType(val, expected, `writeGrantState (${current.type})`);
        const kind = readKindCode[current.type];
        const off = current.offset;
        this.pushIr(2, opcode.writeGrantState, {
          reads: [{ bank: val.bank, vreg: val.vreg }],
          encode: (phys) => [
            packB4(opcode.writeGrantState, kind, phys(val.bank, val.vreg), 0),
            packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
          ],
        });
      } else {
        throw new TypeError(`Unexpanded step kind: ${current.kind}`);
      }
      this.location = { path: stepPath, ...(current.label ? { label: current.label } : {}) };
    }
  }

  compileInvoke(
    current: Extract<Step, { kind: 'invoke' | 'invokeVaultSigned' }>,
    isVaultSigned: boolean,
    loop: LoopKind | undefined,
    bindings: Bindings,
  ): void {
    if (this.returnDataSet) {
      throw new TypeError(`${current.kind} cannot follow setReturnData: invoking a program clears the return data`);
    }
    const programAccount = this.encodeAccountReference(current.program, loop);
    const programConstraint = this.constraintFor(current.program, loop);
    this.requirePinnedProgram(current.program, programConstraint, isVaultSigned ? 'InvokeVaultSigned program' : 'Invoke program');
    if (
      current.programAddress &&
      programConstraint.address &&
      !equalBytes(current.programAddress, programConstraint.address)
    ) {
      throw new TypeError(
        `Invoke targets program ${toHex(current.programAddress)} but account ${current.program.name} pins ${toHex(programConstraint.address)}`,
      );
    }
    if (current.accounts.length > MAX_CPI_ACCOUNTS) throw new RangeError('CPI passes more than 64 accounts');

    const accountStart = this.cpiAccounts.length;
    let vaultSignerCount = 0;
    for (const acc of current.accounts) {
      const ref = this.encodeAccountReference(acc.account, loop);
      const constraint = this.constraintFor(acc.account, loop);
      if (acc.signer && acc.vaultSigner) {
        throw new TypeError('CPI account cannot set both signer and vaultSigner');
      }
      if (acc.vaultSigner && !isVaultSigned) {
        throw new TypeError('CPI vaultSigner account requires step.invokeVaultSigned, not step.invoke');
      }
      if (acc.vaultSigner && !constraint.vaultSigner) {
        throw new TypeError('CPI vaultSigner is not declared vaultSigner: true in its account schema');
      }
      if (acc.signer && !constraint.signer) throw new TypeError('CPI signer is not required by its account schema');
      if (acc.writable && !constraint.writable) {
        throw new TypeError('CPI writable account is not writable in its schema');
      }
      if (acc.dynamicWritable && !constraint.dynamicWritable) {
        throw new TypeError('CPI dynamicWritable account is not dynamicWritable in its schema');
      }
      if (acc.vaultSigner) vaultSignerCount += 1;
      const flags =
        (acc.signer ? ACCOUNT_SIGNER : 0) |
        (acc.vaultSigner ? ACCOUNT_VAULT_SIGNER : 0) |
        (acc.writable ? ACCOUNT_WRITABLE : 0) |
        (acc.dynamicWritable ? ACCOUNT_DYNAMIC_WRITABLE : 0);
      this.cpiAccounts.push(Uint8Array.of(ref, flags));
    }
    if (isVaultSigned && vaultSignerCount === 0) {
      throw new TypeError('invokeVaultSigned requires at least one account with vaultSigner: true');
    }

    const { segmentStart, maxLength: maxDataLen } = this.compileDataParts(current.data, loop, bindings);
    if (maxDataLen > MAX_CPI_DATA_LENGTH) throw new RangeError('CPI data can exceed 4096 bytes');

    const accountGroup = current.accountGroup !== undefined ? this.groupIndex(current.accountGroup) : NO_INDEX;
    const cpiIndex = this.cpis.length;
    this.cpis.push({
      programAccount,
      accountGroup,
      accountStart,
      accountLen: current.accounts.length,
      segmentStart,
      segmentLen: current.data.length,
      maxDataLen,
    });

    let guard: ExpressionResult | undefined;
    if (current.when) {
      guard = this.compileExpression(current.when, loop, bindings);
      requireType(guard, 'bool', `${current.kind} guard`);
    }
    const guardVreg = guard?.vreg;
    const op = isVaultSigned ? opcode.invokeVaultSigned : opcode.invoke;
    this.pushIr(1, op, {
      reads: guard ? [{ bank: BANK_W64, vreg: guard.vreg }] : [],
      segRange: [segmentStart, current.data.length],
      encode: (phys) => [
        packB4(op, cpiIndex, guardVreg !== undefined ? phys(BANK_W64, guardVreg) : NO_INDEX, 0),
      ],
    });
  }

  compileOutput(
    current: Extract<Step, { kind: 'emit' | 'setReturnData' }>,
    loop: LoopKind | undefined,
    bindings: Bindings,
  ): void {
    if (current.kind === 'emit') {
      const [tag] = current.parts;
      if (tag?.kind !== 'literal' || tag.bytes.length < MIN_EMIT_TAG_LENGTH) {
        throw new TypeError(
          `emit must start with a literal tag of at least ${MIN_EMIT_TAG_LENGTH} bytes, so its log cannot pass for Ballista's run event`,
        );
      }
      if (RUN_EVENT_TAG_FAMILY.every((byte, index) => tag.bytes[index] === byte)) {
        const family = String.fromCharCode(...RUN_EVENT_TAG_FAMILY);
        throw new TypeError(`emit tag cannot start with "${family}": that tag family is reserved for Ballista's run event`);
      }
    }
    if (current.kind === 'setReturnData') {
      if (loop) throw new TypeError('setReturnData is not allowed inside a loop');
      if (this.returnDataSet) throw new TypeError('setReturnData may appear only once per execution path');
      this.returnDataSet = true;
    }
    const { segmentStart, maxLength } = this.compileDataParts(current.parts, loop, bindings);
    if (maxLength > MAX_RETURN_DATA_LENGTH) {
      throw new RangeError(`${current.kind} can encode ${maxLength} bytes; maximum is ${MAX_RETURN_DATA_LENGTH}`);
    }
    const op = current.kind === 'emit' ? opcode.emit : opcode.setReturnData;
    const segLen = current.parts.length;
    this.pushIr(2, op, {
      reads: [],
      segRange: [segmentStart, segLen],
      encode: () => [packB4(op, 0, segLen, 0), packB4(segmentStart & 0xff, (segmentStart >>> 8) & 0xff, 0, 0)],
    });
  }

  compileDataParts(
    parts: readonly DataPart[],
    loop: LoopKind | undefined,
    bindings: Bindings,
  ): { segmentStart: number; maxLength: number } {
    const compiled = parts.map((part) => this.compileDataPart(part, loop, bindings));
    const segmentStart = this.segments.length;
    for (const { segment } of compiled) this.segments.push(segment);
    return { segmentStart, maxLength: compiled.reduce((total, item) => total + item.maxLength, 0) };
  }

  compileDataPart(
    part: DataPart,
    loop: LoopKind | undefined,
    bindings: Bindings,
  ): { segment: IrSegment; maxLength: number } {
    if (part.kind === 'literal') {
      if (part.bytes.length === 0) throw new RangeError('Literal data part cannot be empty');
      const offset = this.addBlob(part.bytes);
      return {
        segment: { kind: dataSegmentKind.literal, vreg: NO_INDEX, bank: undefined, offset, len: part.bytes.length },
        maxLength: part.bytes.length,
      };
    }
    const value = this.compileExpression(part.value, loop, bindings);
    const expectedType: Record<typeof part.encoding, ValueType> = {
      u8: 'u64',
      u16: 'u64',
      u32: 'u64',
      i32: 'i64',
      u64: 'u64',
      i64: 'i64',
      u128: 'u128',
      i128: 'i128',
      pubkey: 'pubkey',
      bool: 'bool',
      bytes: 'bytes',
    };
    requireType(value, expectedType[part.encoding], `${part.encoding} encoding`);
    const widths: Record<typeof part.encoding, number> = {
      u8: 1,
      u16: 2,
      u32: 4,
      i32: 4,
      u64: 8,
      i64: 8,
      u128: 16,
      i128: 16,
      pubkey: 32,
      bool: 1,
      bytes: value.maxLength,
    };
    return {
      segment: {
        kind: dataSegmentKind[part.encoding],
        vreg: value.vreg,
        bank: value.bank,
        offset: 0,
        len: 0,
      },
      maxLength: widths[part.encoding],
    };
  }

  compileExpression(current: Expression, loop: LoopKind | undefined, bindings: Bindings): ExpressionResult {
    switch (current.kind) {
      case 'input': {
        const loaded = this.fixedInputs.get(current.name);
        if (loaded !== undefined) return loaded;
        const index = this.inputIndices.get(current.name);
        if (index === undefined) throw new TypeError(`Unknown input: ${current.name}`);
        const def = this.inputEntries[index]![1];
        const type = inputResultType[def.type];
        const maxLength = def.type === 'bytes' ? def.maxLength : 0;
        const dst = this.allocVreg(type);
        this.pushIr(1, opcode.loadInput, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.loadInput, phys(dst.bank, dst.vreg), index, 0)],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength };
      }

      case 'rowInput': {
        if (loop !== 'rows') throw new TypeError('Row inputs are only valid inside forEach');
        const index = this.rowInputIndices.get(current.name);
        if (index === undefined) throw new TypeError(`Unknown row input: ${current.name}`);
        const def = this.rowInputEntries[index]![1];
        const type = inputResultType[def.type];
        const maxLength = def.type === 'bytes' ? def.maxLength : 0;
        const dst = this.allocVreg(type);
        this.pushIr(1, opcode.loadInput, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.loadInput, phys(dst.bank, dst.vreg), ITERATION_ACCOUNT_BIT | index, 0)],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength };
      }

      case 'variable': {
        const value = bindings.get(current.name);
        if (value === undefined) throw new TypeError(`Unknown variable: ${current.name}`);
        return value;
      }

      case 'literal': {
        const key = literalKey(current.value);
        const loaded = this.hoistedConstants.get(key);
        if (loaded !== undefined) return loaded;
        return this.emitLiteral(current.value);
      }

      case 'accountField': {
        const acctRef = this.encodeAccountReference(current.account, loop);
        const map = {
          key: [accountMetaSub.key, 'pubkey'],
          owner: [accountMetaSub.owner, 'pubkey'],
          lamports: [accountMetaSub.lamports, 'u64'],
          dataLength: [accountMetaSub.dataLen, 'u64'],
          isEmpty: [accountMetaSub.isEmpty, 'bool'],
          isWritable: [accountMetaSub.isWritable, 'bool'],
        } as const;
        const [sub, type] = map[current.field];
        const dst = this.allocVreg(type);
        this.pushIr(1, opcode.accountMeta, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.accountMeta, sub, phys(dst.bank, dst.vreg), acctRef)],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'loopIndex': {
        if (!loop) throw new TypeError('loopIndex is only valid inside a loop');
        const dst = this.allocVreg('u64');
        this.pushIr(1, opcode.accountMeta, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.accountMeta, accountMetaSub.loopIndex, phys(BANK_W64, dst.vreg), 0)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
      }

      case 'accountGroupLength': {
        const groupIdx = this.groupIndex(current.group);
        const dst = this.allocVreg('u64');
        this.pushIr(1, opcode.accountMeta, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.accountMeta, accountMetaSub.groupLen, phys(BANK_W64, dst.vreg), groupIdx)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
      }

      case 'accountData': {
        const acctRef = this.encodeAccountReference(current.account, loop);
        const constraint = this.constraintFor(current.account, loop);
        this.requirePinnedForRead(current.account, constraint);
        const type = readResultType[current.type];
        const kind = readKindCode[current.type];
        const dst = this.allocVreg(type);
        if (typeof current.offset === 'number') {
          if (current.offset < 0 || current.offset > 0xffff) throw new RangeError('Static accountData offset must be u16');
          this.raiseDataFloor(current.account, current.offset + readWidth[current.type]);
          const off = current.offset;
          this.pushIr(2, opcode.readAccount, {
            write: dst,
            reads: [],
            encode: (phys) => [
              packB4(opcode.readAccount, kind, phys(dst.bank, dst.vreg), acctRef),
              packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
            ],
          });
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'accountData offset');
          this.pushIr(2, opcode.readAccount, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: off.vreg }],
            encode: (phys) => [
              packB4(opcode.readAccount, kind | READ_FLAG_DYN_OFFSET, phys(dst.bank, dst.vreg), acctRef),
              packB4(phys(BANK_W64, off.vreg), 0, 0, 0),
            ],
          });
        }
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'accountDataBytes': {
        const acctRef = this.encodeAccountReference(current.account, loop);
        const constraint = this.constraintFor(current.account, loop);
        this.requirePinnedForRead(current.account, constraint);
        if (constraint.writable || constraint.dynamicWritable) {
          throw new TypeError(
            `accountDataBytes reads only read-only accounts; ${current.account.name} is declared writable or dynamicWritable`,
          );
        }
        if (this.hasCpis && !constraint.strictReadonly) {
          throw new TypeError(
            `accountDataBytes in a template with CPIs requires strictReadonly: true on account ${current.account.name}`,
          );
        }
        let subFlags: number = readKindCode.bytes;
        const reads: VRegRef[] = [];
        let dynOffVreg: number | undefined;
        let staticOff = 0;
        if (typeof current.offset === 'number') {
          staticOff = current.offset;
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'accountDataBytes offset');
          subFlags |= READ_FLAG_DYN_OFFSET;
          dynOffVreg = off.vreg;
          reads.push({ bank: BANK_W64, vreg: off.vreg });
        }
        let dynLenVreg: number | undefined;
        let staticLen = 0;
        let maxLength = MAX_RETURN_DATA_LENGTH;
        if (typeof current.length === 'number') {
          staticLen = current.length;
          maxLength = current.length;
        } else {
          const len = this.compileExpression(current.length, loop, bindings);
          requireType(len, 'u64', 'accountDataBytes length');
          subFlags |= READ_FLAG_DYN_LEN;
          dynLenVreg = len.vreg;
          reads.push({ bank: BANK_W64, vreg: len.vreg });
        }
        if (dynOffVreg === undefined && dynLenVreg === undefined) {
          this.raiseDataFloor(current.account, staticOff + staticLen);
        }
        const dst = this.allocVreg('bytes');
        this.pushIr(2, opcode.readAccount, {
          write: dst,
          reads,
          encode: (phys) => {
            const offLo = dynOffVreg !== undefined ? phys(BANK_W64, dynOffVreg) : staticOff & 0xff;
            const offHi = dynOffVreg !== undefined ? 0 : (staticOff >>> 8) & 0xff;
            const lenLo = dynLenVreg !== undefined ? phys(BANK_W64, dynLenVreg) : staticLen & 0xff;
            const lenHi = dynLenVreg !== undefined ? 0 : (staticLen >>> 8) & 0xff;
            return [
              packB4(opcode.readAccount, subFlags, phys(BANK_BYTES, dst.vreg), acctRef),
              packB4(offLo, offHi, lenLo, lenHi),
            ];
          },
        });
        return { bank: BANK_BYTES, vreg: dst.vreg, type: 'bytes', maxLength };
      }

      case 'readBytes': {
        const src = this.compileExpression(current.value, loop, bindings);
        requireType(src, 'bytes', 'readBytes source');
        const type = readResultType[current.type];
        const kind = readKindCode[current.type];
        const dst = this.allocVreg(type);
        if (typeof current.offset === 'number') {
          const off = current.offset;
          this.pushIr(2, opcode.readBytes, {
            write: dst,
            reads: [{ bank: BANK_BYTES, vreg: src.vreg }],
            encode: (phys) => [
              packB4(opcode.readBytes, kind, phys(dst.bank, dst.vreg), phys(BANK_BYTES, src.vreg)),
              packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
            ],
          });
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'readBytes offset');
          this.pushIr(2, opcode.readBytes, {
            write: dst,
            reads: [
              { bank: BANK_BYTES, vreg: src.vreg },
              { bank: BANK_W64, vreg: off.vreg },
            ],
            encode: (phys) => [
              packB4(opcode.readBytes, kind | READ_FLAG_DYN_OFFSET, phys(dst.bank, dst.vreg), phys(BANK_BYTES, src.vreg)),
              packB4(phys(BANK_W64, off.vreg), 0, 0, 0),
            ],
          });
        }
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'sliceBytes': {
        const src = this.compileExpression(current.value, loop, bindings);
        requireType(src, 'bytes', 'sliceBytes source');
        let flags = 0;
        const reads: VRegRef[] = [{ bank: BANK_BYTES, vreg: src.vreg }];
        let dynOffVreg: number | undefined;
        let staticOff = 0;
        if (typeof current.offset === 'number') {
          staticOff = current.offset;
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'sliceBytes offset');
          flags |= SLICE_FLAG_DYN_OFFSET;
          dynOffVreg = off.vreg;
          reads.push({ bank: BANK_W64, vreg: off.vreg });
        }
        let dynLenVreg: number | undefined;
        let staticLen = 0;
        let maxLength = src.maxLength;
        if (typeof current.length === 'number') {
          staticLen = current.length;
          maxLength = Math.min(src.maxLength, current.length);
        } else {
          const len = this.compileExpression(current.length, loop, bindings);
          requireType(len, 'u64', 'sliceBytes length');
          flags |= SLICE_FLAG_DYN_LEN;
          dynLenVreg = len.vreg;
          reads.push({ bank: BANK_W64, vreg: len.vreg });
        }
        const dst = this.allocVreg('bytes');
        this.pushIr(2, opcode.sliceBytes, {
          write: dst,
          reads,
          encode: (phys) => {
            const offLo = dynOffVreg !== undefined ? phys(BANK_W64, dynOffVreg) : staticOff & 0xff;
            const offHi = dynOffVreg !== undefined ? 0 : (staticOff >>> 8) & 0xff;
            const lenLo = dynLenVreg !== undefined ? phys(BANK_W64, dynLenVreg) : staticLen & 0xff;
            const lenHi = dynLenVreg !== undefined ? 0 : (staticLen >>> 8) & 0xff;
            return [
              packB4(opcode.sliceBytes, flags, phys(BANK_BYTES, dst.vreg), phys(BANK_BYTES, src.vreg)),
              packB4(offLo, offHi, lenLo, lenHi),
            ];
          },
        });
        return { bank: BANK_BYTES, vreg: dst.vreg, type: 'bytes', maxLength };
      }

      case 'returnData': {
        // BVM2 lowering: CAPTURE_RETURN_DATA(tmp, last_invoked) + READ_BYTES(dst, tmp, offset, type).
        if (!this.hasInvoked) {
          throw new TypeError('returnData requires a prior unconditional invoke');
        }
        if (current.offset + readWidth[current.type] > MAX_RETURN_DATA_LENGTH) {
          throw new RangeError(`returnData read extends past ${MAX_RETURN_DATA_LENGTH} bytes`);
        }
        const buf = this.allocVreg('bytes');
        this.pushIr(1, opcode.captureReturnData, {
          write: buf,
          reads: [],
          encode: (phys) => [packB4(opcode.captureReturnData, phys(BANK_BYTES, buf.vreg), NO_INDEX, 0)],
        });
        const type = readResultType[current.type];
        const kind = readKindCode[current.type];
        const dst = this.allocVreg(type);
        const off = current.offset;
        this.pushIr(2, opcode.readBytes, {
          write: dst,
          reads: [buf],
          encode: (phys) => [
            packB4(opcode.readBytes, kind, phys(dst.bank, dst.vreg), phys(BANK_BYTES, buf.vreg)),
            packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'bytesLength': {
        const val = this.compileExpression(current.value, loop, bindings);
        requireType(val, 'bytes', 'bytesLength');
        const dst = this.allocVreg('u64');
        this.pushIr(1, opcode.bytesLen, {
          write: dst,
          reads: [{ bank: BANK_BYTES, vreg: val.vreg }],
          encode: (phys) => [packB4(opcode.bytesLen, phys(BANK_W64, dst.vreg), phys(BANK_BYTES, val.vreg), 0)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
      }

      case 'clock': {
        const map = {
          slot: [clockSub.slot, 'u64'],
          unixTimestamp: [clockSub.unixTimestamp, 'i64'],
          epoch: [clockSub.epoch, 'u64'],
        } as const;
        const [sub, type] = map[current.field];
        const dst = this.allocVreg(type);
        this.pushIr(1, opcode.clock, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.clock, sub, phys(BANK_W64, dst.vreg), 0)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'sha256': {
        const { segmentStart, maxLength } = this.compileDataParts(current.parts, loop, bindings);
        if (maxLength > MAX_RETURN_DATA_LENGTH) {
          throw new RangeError(`sha256 input can encode ${maxLength} bytes; maximum is ${MAX_RETURN_DATA_LENGTH}`);
        }
        const segLen = current.parts.length;
        const dst = this.allocVreg('pubkey');
        this.pushIr(2, opcode.sha256, {
          write: dst,
          reads: [],
          segRange: [segmentStart, segLen],
          encode: (phys) => [
            packB4(opcode.sha256, phys(BANK_PK, dst.vreg), segLen, 0),
            packB4(segmentStart & 0xff, (segmentStart >>> 8) & 0xff, 0, 0),
          ],
        });
        return { bank: BANK_PK, vreg: dst.vreg, type: 'pubkey', maxLength: 0 };
      }

      case 'verifyMerkle': {
        const leaf = this.compileExpression(current.leaf, loop, bindings);
        const root = this.compileExpression(current.root, loop, bindings);
        const proof = this.compileExpression(current.proof, loop, bindings);
        requireType(leaf, 'pubkey', 'verifyMerkle leaf');
        requireType(root, 'pubkey', 'verifyMerkle root');
        requireType(proof, 'bytes', 'verifyMerkle proof');
        const flags = current.mode === 'positional' ? MERKLE_FLAG_POSITIONAL : 0;
        const dst = this.allocVreg('bool');
        this.pushIr(2, opcode.verifyMerkle, {
          write: dst,
          reads: [
            { bank: BANK_PK, vreg: leaf.vreg },
            { bank: BANK_PK, vreg: root.vreg },
            { bank: BANK_BYTES, vreg: proof.vreg },
          ],
          encode: (phys) => [
            packB4(opcode.verifyMerkle, flags, phys(BANK_W64, dst.vreg), phys(BANK_PK, leaf.vreg)),
            packB4(phys(BANK_PK, root.vreg), phys(BANK_BYTES, proof.vreg), 0, 0),
          ],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
      }

      case 'pda': {
        const progAccount = this.encodeAccountReference(current.program, loop);
        const progConstraint = this.constraintFor(current.program, loop);
        this.requirePinnedProgram(current.program, progConstraint, 'PDA program');
        if (current.seeds.length < 1 || current.seeds.length > MAX_PDA_SEEDS) {
          throw new RangeError(`PDA derivation requires 1 to ${MAX_PDA_SEEDS} seeds`);
        }
        let bumpRes: ExpressionResult | undefined;
        if (current.bump !== undefined) {
          bumpRes = this.compileExpression(current.bump, loop, bindings);
          requireType(bumpRes, 'u64', 'PDA bump');
        }
        const seeds = current.seeds.map((seed) => {
          const val = this.compileExpression(seed, loop, bindings);
          const seedLen = val.type === 'bytes' ? val.maxLength : fixedValueLength(val.type);
          if (seedLen > MAX_PDA_SEED_LENGTH) {
            throw new RangeError(`PDA seed can exceed ${MAX_PDA_SEED_LENGTH} bytes`);
          }
          return val;
        });
        const segmentStart = this.segments.length;
        for (const s of seeds) this.segments.push(this.compileSeedSegment(s));
        const segLen = seeds.length;
        const dst = this.allocVreg('pubkey');
        const op = bumpRes ? opcode.createPda : opcode.derivePda;
        const bumpVreg = bumpRes?.vreg;
        this.pushIr(2, op, {
          write: dst,
          reads: bumpRes ? [{ bank: BANK_W64, vreg: bumpRes.vreg }] : [],
          segRange: [segmentStart, segLen],
          encode: (phys) => [
            packB4(op, 0, phys(BANK_PK, dst.vreg), progAccount),
            packB4(
              segmentStart & 0xff,
              (segmentStart >>> 8) & 0xff,
              segLen,
              bumpVreg !== undefined ? phys(BANK_W64, bumpVreg) : 0,
            ),
          ],
        });
        return { bank: BANK_PK, vreg: dst.vreg, type: 'pubkey', maxLength: 0 };
      }

      case 'not': {
        const val = this.compileExpression(current.value, loop, bindings);
        requireType(val, 'bool', 'not');
        const dst = this.allocVreg('bool');
        this.pushIr(1, opcode.alu64, {
          write: dst,
          reads: [{ bank: BANK_W64, vreg: val.vreg }],
          encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, val.vreg), 0, alu64Sub.boolNot)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
      }

      case 'neg': {
        const val = this.compileExpression(current.value, loop, bindings);
        if (val.type === 'i64') {
          const dst = this.allocVreg('i64');
          this.pushIr(1, opcode.alu64, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, val.vreg), 0, alu64Sub.negI64)],
          });
          return { bank: BANK_W64, vreg: dst.vreg, type: 'i64', maxLength: 0 };
        }
        if (val.type === 'i128') {
          const dst = this.allocVreg('i128');
          this.pushIr(1, opcode.alu128, {
            write: dst,
            reads: [{ bank: BANK_W128, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu128, phys(BANK_W128, dst.vreg), phys(BANK_W128, val.vreg), 0, alu128Sub.negI128)],
          });
          return { bank: BANK_W128, vreg: dst.vreg, type: 'i128', maxLength: 0 };
        }
        throw new TypeError(`neg requires i64 or i128; received ${val.type}`);
      }

      case 'abs': {
        const val = this.compileExpression(current.value, loop, bindings);
        if (val.type === 'i64') {
          const dst = this.allocVreg('u64');
          this.pushIr(1, opcode.alu64, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, val.vreg), 0, alu64Sub.absI64)],
          });
          return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
        }
        if (val.type === 'i128') {
          const dst = this.allocVreg('u128');
          this.pushIr(1, opcode.alu128, {
            write: dst,
            reads: [{ bank: BANK_W128, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu128, phys(BANK_W128, dst.vreg), phys(BANK_W128, val.vreg), 0, alu128Sub.absI128)],
          });
          return { bank: BANK_W128, vreg: dst.vreg, type: 'u128', maxLength: 0 };
        }
        throw new TypeError(`abs requires i64 or i128; received ${val.type}`);
      }

      case 'multiplyDivide': {
        const left = this.compileExpression(current.left, loop, bindings);
        const right = this.compileExpression(current.right, loop, bindings);
        const divisor = this.compileExpression(current.divisor, loop, bindings);
        if (left.type !== right.type || left.type !== divisor.type || !isUnsigned(left.type)) {
          throw new TypeError('multiplyDivide requires three u64 or three u128 operands');
        }
        const is128 = left.type === 'u128';
        const bank = is128 ? BANK_W128 : BANK_W64;
        const flags = (current.rounding === 'up' ? MUL_DIV_FLAG_ROUND_UP : 0) | (is128 ? MUL_DIV_FLAG_IS_U128 : 0);
        const dst = this.allocVreg(left.type);
        this.pushIr(2, opcode.mulDiv, {
          write: dst,
          reads: [
            { bank, vreg: left.vreg },
            { bank, vreg: right.vreg },
            { bank, vreg: divisor.vreg },
          ],
          encode: (phys) => [
            packB4(opcode.mulDiv, flags, phys(bank, dst.vreg), phys(bank, left.vreg)),
            packB4(phys(bank, right.vreg), phys(bank, divisor.vreg), 0, 0),
          ],
        });
        return { bank, vreg: dst.vreg, type: left.type, maxLength: 0 };
      }

      case 'powerOfTen': {
        const exp = this.compileExpression(current.exponent, loop, bindings);
        requireType(exp, 'u64', 'powerOfTen');
        const is64 = current.type === 'u64';
        const dst = this.allocVreg(is64 ? 'u64' : 'u128');
        this.pushIr(1, opcode.pow10, {
          write: dst,
          reads: [{ bank: BANK_W64, vreg: exp.vreg }],
          encode: (phys) => [
            packB4(opcode.pow10, is64 ? POW10_FLAG_U64 : POW10_FLAG_U128, phys(dst.bank, dst.vreg), phys(BANK_W64, exp.vreg)),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type: is64 ? 'u64' : 'u128', maxLength: 0 };
      }

      case 'signedDelta': {
        const after = this.compileExpression(current.after, loop, bindings);
        const before = this.compileExpression(current.before, loop, bindings);
        if (after.type !== before.type) throw new TypeError('signedDelta requires matching operand types');
        let mode: number;
        let outType: 'i64' | 'i128';
        if (after.type === 'u64') {
          if (current.target === 'i64') {
            mode = signedDeltaMode.u64ToI64;
            outType = 'i64';
          } else {
            mode = signedDeltaMode.u64ToI128;
            outType = 'i128';
          }
        } else if (after.type === 'i64') {
          if (current.target === 'i64') throw new TypeError('signedDelta(i64, i64) outputs i128');
          mode = signedDeltaMode.i64ToI128;
          outType = 'i128';
        } else if (after.type === 'u128') {
          if (current.target === 'i64') throw new TypeError('signedDelta(u128, u128) outputs i128');
          mode = signedDeltaMode.u128ToI128;
          outType = 'i128';
        } else {
          throw new TypeError(`signedDelta requires u64, i64, or u128 operands; received ${after.type}`);
        }
        const dst = this.allocVreg(outType);
        this.pushIr(1, opcode.signedDelta, {
          write: dst,
          reads: [
            { bank: after.bank, vreg: after.vreg },
            { bank: before.bank, vreg: before.vreg },
          ],
          encode: (phys) => [
            packR3(
              opcode.signedDelta,
              phys(dst.bank, dst.vreg),
              phys(after.bank, after.vreg),
              phys(before.bank, before.vreg),
              mode,
            ),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type: outType, maxLength: 0 };
      }

      case 'cast': {
        const val = this.compileExpression(current.value, loop, bindings);
        if (!isNumeric(val.type)) throw new TypeError('cast requires a numeric expression');
        if (val.type === current.to) return val;
        const dst = this.allocVreg(current.to);
        if (val.type === 'u64' && current.to === 'i64') {
          this.pushIr(1, opcode.alu64, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, val.vreg), 0, alu64Sub.castU64ToI64)],
          });
        } else if (val.type === 'i64' && current.to === 'u64') {
          this.pushIr(1, opcode.alu64, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, val.vreg), 0, alu64Sub.castI64ToU64)],
          });
        } else {
          const castMap: Record<string, number> = {
            'u64->u128': alu128Sub.castU64ToU128,
            'i64->u128': alu128Sub.castI64ToU128,
            'u64->i128': alu128Sub.castU64ToI128,
            'i64->i128': alu128Sub.castI64ToI128,
            'u128->u64': alu128Sub.castU128ToU64,
            'u128->i64': alu128Sub.castU128ToI64,
            'i128->i64': alu128Sub.castI128ToI64,
            'i128->u64': alu128Sub.castI128ToU64,
            'u128->i128': alu128Sub.castU128ToI128,
            'i128->u128': alu128Sub.castI128ToU128,
          };
          const sub = castMap[`${val.type}->${current.to}`]!;
          this.pushIr(1, opcode.alu128, {
            write: dst,
            reads: [{ bank: val.bank, vreg: val.vreg }],
            encode: (phys) => [packR3(opcode.alu128, phys(dst.bank, dst.vreg), phys(val.bank, val.vreg), 0, sub)],
          });
        }
        return { bank: dst.bank, vreg: dst.vreg, type: current.to, maxLength: 0 };
      }

      case 'select': {
        const cond = this.compileExpression(current.condition, loop, bindings);
        const ifTrue = this.compileExpression(current.ifTrue, loop, bindings);
        const ifFalse = this.compileExpression(current.ifFalse, loop, bindings);
        requireType(cond, 'bool', 'select condition');
        requireType(ifFalse, ifTrue.type, 'select branches');
        const dst = this.allocVreg(ifTrue.type);
        this.pushIr(2, opcode.select, {
          write: dst,
          reads: [
            { bank: BANK_W64, vreg: cond.vreg },
            { bank: ifTrue.bank, vreg: ifTrue.vreg },
            { bank: ifFalse.bank, vreg: ifFalse.vreg },
          ],
          encode: (phys) => [
            packB4(opcode.select, dst.bank, phys(dst.bank, dst.vreg), phys(BANK_W64, cond.vreg)),
            packB4(phys(ifTrue.bank, ifTrue.vreg), phys(ifFalse.bank, ifFalse.vreg), 0, 0),
          ],
        });
        return {
          bank: dst.bank,
          vreg: dst.vreg,
          type: ifTrue.type,
          maxLength: Math.max(ifTrue.maxLength, ifFalse.maxLength),
        };
      }

      case 'instructionCount':
      case 'currentInstructionIndex': {
        const sysvar = this.encodeSysvar(current.sysvar);
        const sub = current.kind === 'instructionCount' ? ixMetaSub.count : ixMetaSub.currentIdx;
        const dst = this.allocVreg('u64');
        this.pushIr(2, opcode.ixMeta, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.ixMeta, sub, phys(BANK_W64, dst.vreg), sysvar), 0],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
      }

      case 'instruction': {
        const sysvar = this.encodeSysvar(current.sysvar);
        const ix = this.compileExpression(current.index, loop, bindings);
        requireType(ix, 'u64', 'instruction index');
        const map = {
          program: [ixMetaSub.program, 'pubkey'],
          accountCount: [ixMetaSub.acctCount, 'u64'],
          dataLength: [ixMetaSub.dataLen, 'u64'],
        } as const;
        const [sub, type] = map[current.field];
        const dst = this.allocVreg(type);
        this.pushIr(2, opcode.ixMeta, {
          write: dst,
          reads: [{ bank: BANK_W64, vreg: ix.vreg }],
          encode: (phys) => [
            packB4(opcode.ixMeta, sub, phys(dst.bank, dst.vreg), sysvar),
            packB4(phys(BANK_W64, ix.vreg), 0, 0, 0),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'instructionAccount': {
        const sysvar = this.encodeSysvar(current.sysvar);
        const ix = this.compileExpression(current.index, loop, bindings);
        const pos = this.compileExpression(current.position, loop, bindings);
        requireType(ix, 'u64', 'instruction index');
        requireType(pos, 'u64', 'instruction account position');
        const sub = current.field === 'key' ? ixMetaSub.acctKey : ixMetaSub.acctFlags;
        const type = current.field === 'key' ? 'pubkey' : 'u64';
        const dst = this.allocVreg(type);
        this.pushIr(2, opcode.ixMeta, {
          write: dst,
          reads: [
            { bank: BANK_W64, vreg: ix.vreg },
            { bank: BANK_W64, vreg: pos.vreg },
          ],
          encode: (phys) => [
            packB4(opcode.ixMeta, sub, phys(dst.bank, dst.vreg), sysvar),
            packB4(phys(BANK_W64, ix.vreg), phys(BANK_W64, pos.vreg), 0, 0),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'instructionData': {
        const sysvar = this.encodeSysvar(current.sysvar);
        const ix = this.compileExpression(current.index, loop, bindings);
        const off = this.compileExpression(current.offset, loop, bindings);
        requireType(ix, 'u64', 'instruction index');
        requireType(off, 'u64', 'instructionData offset');
        const kind = readKindCode[current.type];
        const type = readResultType[current.type];
        const dst = this.allocVreg(type);
        this.pushIr(2, opcode.ixRead, {
          write: dst,
          reads: [
            { bank: BANK_W64, vreg: ix.vreg },
            { bank: BANK_W64, vreg: off.vreg },
          ],
          encode: (phys) => [
            packB4(opcode.ixRead, kind, phys(dst.bank, dst.vreg), sysvar),
            packB4(phys(BANK_W64, ix.vreg), phys(BANK_W64, off.vreg), 0, 0),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'instructionDataBytes': {
        const sysvar = this.encodeSysvar(current.sysvar);
        const ix = this.compileExpression(current.index, loop, bindings);
        const off = this.compileExpression(current.offset, loop, bindings);
        requireType(ix, 'u64', 'instruction index');
        requireType(off, 'u64', 'instructionDataBytes offset');
        const reads: VRegRef[] = [
          { bank: BANK_W64, vreg: ix.vreg },
          { bank: BANK_W64, vreg: off.vreg },
        ];
        let subFlags: number = readKindCode.bytes;
        let dynLenVreg: number | undefined;
        let staticLen = 0;
        let maxLength = MAX_RETURN_DATA_LENGTH;
        if (typeof current.length === 'number') {
          staticLen = current.length;
          maxLength = current.length;
        } else {
          const len = this.compileExpression(current.length, loop, bindings);
          requireType(len, 'u64', 'instructionDataBytes length');
          subFlags |= READ_FLAG_DYN_LEN;
          dynLenVreg = len.vreg;
          reads.push({ bank: BANK_W64, vreg: len.vreg });
        }
        const dst = this.allocVreg('bytes');
        this.pushIr(2, opcode.ixRead, {
          write: dst,
          reads,
          encode: (phys) => {
            const lenLo = dynLenVreg !== undefined ? phys(BANK_W64, dynLenVreg) : staticLen & 0xff;
            const lenHi = dynLenVreg !== undefined ? 0 : (staticLen >>> 8) & 0xff;
            return [
              packB4(opcode.ixRead, subFlags, phys(BANK_BYTES, dst.vreg), sysvar),
              packB4(phys(BANK_W64, ix.vreg), phys(BANK_W64, off.vreg), lenLo, lenHi),
            ];
          },
        });
        return { bank: BANK_BYTES, vreg: dst.vreg, type: 'bytes', maxLength };
      }

      case 'grantMeta': {
        const map = {
          owner: [accountMetaSub.grantOwner, 'pubkey'],
          delegate: [accountMetaSub.grantDelegate, 'pubkey'],
          caller: [accountMetaSub.grantCaller, 'pubkey'],
          readySlot: [accountMetaSub.grantReadySlot, 'u64'],
          expiryTs: [accountMetaSub.grantExpiryTs, 'i64'],
          runsUsed: [accountMetaSub.grantRunsUsed, 'u64'],
          maxRuns: [accountMetaSub.grantMaxRuns, 'u64'],
        } as const;
        const [sub, type] = map[current.field];
        const dst = this.allocVreg(type);
        this.pushIr(1, opcode.accountMeta, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.accountMeta, sub, phys(dst.bank, dst.vreg), 0)],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'readBoundParam': {
        const type = readResultType[current.type];
        const kind = readKindCode[current.type];
        const dst = this.allocVreg(type);
        if (typeof current.offset === 'number') {
          if (current.offset < 0 || current.offset + readWidth[current.type] > MAX_BOUND_PARAMS_BYTES) {
            throw new RangeError(
              `readBoundParam ${current.type} at offset ${current.offset} exceeds ${MAX_BOUND_PARAMS_BYTES} bytes`,
            );
          }
          const off = current.offset;
          this.pushIr(2, opcode.readBoundParam, {
            write: dst,
            reads: [],
            encode: (phys) => [
              packB4(opcode.readBoundParam, kind, phys(dst.bank, dst.vreg), 0),
              packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
            ],
          });
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'readBoundParam offset');
          this.pushIr(2, opcode.readBoundParam, {
            write: dst,
            reads: [{ bank: BANK_W64, vreg: off.vreg }],
            encode: (phys) => [
              packB4(opcode.readBoundParam, kind | READ_FLAG_DYN_OFFSET, phys(dst.bank, dst.vreg), 0),
              packB4(phys(BANK_W64, off.vreg), 0, 0, 0),
            ],
          });
        }
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'readBoundParamBytes': {
        let subFlags: number = readKindCode.bytes;
        const reads: VRegRef[] = [];
        let dynOffVreg: number | undefined;
        let staticOff = 0;
        if (typeof current.offset === 'number') {
          if (current.offset < 0 || current.offset > MAX_BOUND_PARAMS_BYTES) {
            throw new RangeError(`readBoundParamBytes offset ${current.offset} out of range`);
          }
          staticOff = current.offset;
        } else {
          const off = this.compileExpression(current.offset, loop, bindings);
          requireType(off, 'u64', 'readBoundParamBytes offset');
          subFlags |= READ_FLAG_DYN_OFFSET;
          dynOffVreg = off.vreg;
          reads.push({ bank: BANK_W64, vreg: off.vreg });
        }
        let dynLenVreg: number | undefined;
        let staticLen = 0;
        let maxLength = MAX_BOUND_PARAMS_BYTES;
        if (typeof current.length === 'number') {
          if (current.length < 1 || current.length > MAX_BOUND_PARAMS_BYTES) {
            throw new RangeError(`readBoundParamBytes length ${current.length} must be 1..=${MAX_BOUND_PARAMS_BYTES}`);
          }
          staticLen = current.length;
          maxLength = current.length;
        } else {
          const len = this.compileExpression(current.length, loop, bindings);
          requireType(len, 'u64', 'readBoundParamBytes length');
          subFlags |= READ_FLAG_DYN_LEN;
          dynLenVreg = len.vreg;
          reads.push({ bank: BANK_W64, vreg: len.vreg });
        }
        if (dynOffVreg === undefined && dynLenVreg === undefined && staticOff + staticLen > MAX_BOUND_PARAMS_BYTES) {
          throw new RangeError(
            `readBoundParamBytes [${staticOff}..${staticOff + staticLen}] exceeds ${MAX_BOUND_PARAMS_BYTES} bytes`,
          );
        }
        const dst = this.allocVreg('bytes');
        this.pushIr(2, opcode.readBoundParam, {
          write: dst,
          reads,
          encode: (phys) => {
            const offLo = dynOffVreg !== undefined ? phys(BANK_W64, dynOffVreg) : staticOff & 0xff;
            const offHi = dynOffVreg !== undefined ? 0 : (staticOff >>> 8) & 0xff;
            const lenLo = dynLenVreg !== undefined ? phys(BANK_W64, dynLenVreg) : staticLen & 0xff;
            const lenHi = dynLenVreg !== undefined ? 0 : (staticLen >>> 8) & 0xff;
            return [
              packB4(opcode.readBoundParam, subFlags, phys(BANK_BYTES, dst.vreg), 0),
              packB4(offLo, offHi, lenLo, lenHi),
            ];
          },
        });
        return { bank: BANK_BYTES, vreg: dst.vreg, type: 'bytes', maxLength };
      }

      case 'readGrantState': {
        const width = readWidth[current.type];
        if (!Number.isInteger(current.offset) || current.offset < 0 || current.offset + width > MAX_GRANT_STATE_LENGTH) {
          throw new RangeError(
            `readGrantState ${current.type} at offset ${current.offset} exceeds ${MAX_GRANT_STATE_LENGTH} bytes`,
          );
        }
        const type = readResultType[current.type];
        const kind = readKindCode[current.type];
        const dst = this.allocVreg(type);
        const off = current.offset;
        this.pushIr(2, opcode.readGrantState, {
          write: dst,
          reads: [],
          encode: (phys) => [
            packB4(opcode.readGrantState, kind, phys(dst.bank, dst.vreg), 0),
            packB4(off & 0xff, (off >>> 8) & 0xff, 0, 0),
          ],
        });
        return { bank: dst.bank, vreg: dst.vreg, type, maxLength: 0 };
      }

      case 'dutchBounty': {
        const min = this.compileExpression(current.min, loop, bindings);
        const max = this.compileExpression(current.max, loop, bindings);
        const duration = this.compileExpression(current.duration, loop, bindings);
        requireType(min, 'u64', 'dutchBounty min');
        requireType(max, 'u64', 'dutchBounty max');
        requireType(duration, 'u64', 'dutchBounty duration');
        const reads: VRegRef[] = [
          { bank: BANK_W64, vreg: min.vreg },
          { bank: BANK_W64, vreg: max.vreg },
          { bank: BANK_W64, vreg: duration.vreg },
        ];
        let flags = 0;
        let readyVreg: number | undefined;
        if (current.readySlot !== undefined) {
          const ready = this.compileExpression(current.readySlot, loop, bindings);
          requireType(ready, 'u64', 'dutchBounty readySlot');
          flags = DUTCH_FLAG_EXPLICIT_READY_SLOT;
          readyVreg = ready.vreg;
          reads.push({ bank: BANK_W64, vreg: ready.vreg });
        }
        const dst = this.allocVreg('u64');
        this.pushIr(2, opcode.dutchBounty, {
          write: dst,
          reads,
          encode: (phys) => [
            packB4(opcode.dutchBounty, flags, phys(BANK_W64, dst.vreg), phys(BANK_W64, min.vreg)),
            packB4(
              phys(BANK_W64, max.vreg),
              phys(BANK_W64, duration.vreg),
              readyVreg !== undefined ? phys(BANK_W64, readyVreg) : 0,
              0,
            ),
          ],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'u64', maxLength: 0 };
      }

      case 'binary':
        return this.compileBinary(current, loop, bindings);
    }
  }

  compileBinary(
    current: Extract<Expression, { kind: 'binary' }>,
    loop: LoopKind | undefined,
    bindings: Bindings,
  ): ExpressionResult {
    const left = this.compileExpression(current.left, loop, bindings);
    const op = current.op;

    // Check if RHS is an unhoisted IMM-eligible literal.
    const immLit = isImmRhsLiteral(op, current.right);
    const useImm = immLit !== undefined && !this.hoistedConstants.has(literalKey(immLit));

    if (op === 'and' || op === 'or') {
      const right = this.compileExpression(current.right, loop, bindings);
      requireType(left, 'bool', op);
      requireType(right, 'bool', op);
      const sub = op === 'and' ? alu64Sub.boolAnd : alu64Sub.boolOr;
      const dst = this.allocVreg('bool');
      this.pushIr(1, opcode.alu64, {
        write: dst,
        reads: [
          { bank: BANK_W64, vreg: left.vreg },
          { bank: BANK_W64, vreg: right.vreg },
        ],
        encode: (phys) => [packR3(opcode.alu64, phys(BANK_W64, dst.vreg), phys(BANK_W64, left.vreg), phys(BANK_W64, right.vreg), sub)],
      });
      return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
    }

    if (op === 'shiftLeft' || op === 'shiftRight') {
      if (!isUnsigned(left.type)) throw new TypeError(`${op} requires a u64 or u128 value`);
      const is128 = left.type === 'u128';
      const opCode = is128 ? opcode.alu128 : opcode.alu64;
      const sub = is128
        ? (op === 'shiftLeft' ? alu128Sub.shlU128 : alu128Sub.shrU128)
        : (op === 'shiftLeft' ? alu64Sub.shlU64 : alu64Sub.shrU64);
      const dst = this.allocVreg(left.type);
      if (useImm && immLit.type === 'u64') {
        const immWord = Number(immLit.value) >>> 0;
        this.pushIr(2, opCode, {
          write: dst,
          reads: [{ bank: left.bank, vreg: left.vreg }],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), 0, sub | ALU_FLAG_IMM_RHS),
            immWord,
          ],
        });
      } else {
        const right = this.compileExpression(current.right, loop, bindings);
        requireType(right, 'u64', `${op} amount`);
        this.pushIr(1, opCode, {
          write: dst,
          reads: [
            { bank: left.bank, vreg: left.vreg },
            { bank: BANK_W64, vreg: right.vreg },
          ],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), phys(BANK_W64, right.vreg), sub),
          ],
        });
      }
      return { bank: dst.bank, vreg: dst.vreg, type: left.type, maxLength: 0 };
    }

    if (op === 'bitAnd' || op === 'bitOr' || op === 'bitXor') {
      if (!isUnsigned(left.type)) throw new TypeError(`${op} requires matching u64 or u128 operands`);
      const is128 = left.type === 'u128';
      const opCode = is128 ? opcode.alu128 : opcode.alu64;
      const subMap64 = { bitAnd: alu64Sub.bitAndU64, bitOr: alu64Sub.bitOrU64, bitXor: alu64Sub.bitXorU64 } as const;
      const subMap128 = { bitAnd: alu128Sub.bitAndU128, bitOr: alu128Sub.bitOrU128, bitXor: alu128Sub.bitXorU128 } as const;
      const sub = is128 ? subMap128[op] : subMap64[op];
      const dst = this.allocVreg(left.type);
      if (useImm && immLit.type === left.type) {
        const immWord = Number(immLit.value) >>> 0;
        this.pushIr(2, opCode, {
          write: dst,
          reads: [{ bank: left.bank, vreg: left.vreg }],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), 0, sub | ALU_FLAG_IMM_RHS),
            immWord,
          ],
        });
      } else {
        const right = this.compileExpression(current.right, loop, bindings);
        if (left.type !== right.type) throw new TypeError(`${op} requires matching u64 or u128 operands`);
        this.pushIr(1, opCode, {
          write: dst,
          reads: [
            { bank: left.bank, vreg: left.vreg },
            { bank: right.bank, vreg: right.vreg },
          ],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), phys(right.bank, right.vreg), sub),
          ],
        });
      }
      return { bank: dst.bank, vreg: dst.vreg, type: left.type, maxLength: 0 };
    }

    if (['add', 'subtract', 'multiply', 'divide', 'min', 'max', 'remainder'].includes(op)) {
      if (!isNumeric(left.type)) throw new TypeError(`${op} requires matching numeric types`);
      const is128 = left.type === 'u128' || left.type === 'i128';
      const isSigned = left.type === 'i64' || left.type === 'i128';
      const opCode = is128 ? opcode.alu128 : opcode.alu64;
      const baseIndex = ({ add: 0, subtract: 1, multiply: 2, divide: 3, remainder: 4, min: 5, max: 6 } as const)[
        op as 'add' | 'subtract' | 'multiply' | 'divide' | 'remainder' | 'min' | 'max'
      ];
      const sub = (isSigned ? 12 : 0) + baseIndex;
      const dst = this.allocVreg(left.type);
      if (useImm && immLit.type === left.type) {
        const immWord = Number(BigInt.asUintN(32, immLit.value)) >>> 0;
        this.pushIr(2, opCode, {
          write: dst,
          reads: [{ bank: left.bank, vreg: left.vreg }],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), 0, sub | ALU_FLAG_IMM_RHS),
            immWord,
          ],
        });
      } else {
        const right = this.compileExpression(current.right, loop, bindings);
        if (left.type !== right.type) throw new TypeError(`${op} requires matching numeric types`);
        this.pushIr(1, opCode, {
          write: dst,
          reads: [
            { bank: left.bank, vreg: left.vreg },
            { bank: right.bank, vreg: right.vreg },
          ],
          encode: (phys) => [
            packR3(opCode, phys(dst.bank, dst.vreg), phys(left.bank, left.vreg), phys(right.bank, right.vreg), sub),
          ],
        });
      }
      return { bank: dst.bank, vreg: dst.vreg, type: left.type, maxLength: 0 };
    }

    // Comparison ops: equal, notEqual, lessThan, lessThanOrEqual, greaterThan, greaterThanOrEqual.
    const ccMap = {
      equal: cmpCondition.eq,
      notEqual: cmpCondition.ne,
      lessThan: cmpCondition.lt,
      lessThanOrEqual: cmpCondition.lte,
      greaterThan: cmpCondition.gt,
      greaterThanOrEqual: cmpCondition.gte,
    } as const;
    const cc = ccMap[op as keyof typeof ccMap];
    const isEquality = op === 'equal' || op === 'notEqual';

    if (left.type === 'pubkey' || left.type === 'bytes') {
      const right = this.compileExpression(current.right, loop, bindings);
      if (left.type !== right.type) throw new TypeError(`${op} requires matching types`);
      if (!isEquality) throw new TypeError(`${op} requires numeric operands`);
      const sub = (left.type === 'bytes' ? EQ_FIXED_FLAG_BYTES : 0) | (op === 'notEqual' ? EQ_FIXED_FLAG_NE : 0);
      const dst = this.allocVreg('bool');
      this.pushIr(1, opcode.eqFixed, {
        write: dst,
        reads: [
          { bank: left.bank, vreg: left.vreg },
          { bank: right.bank, vreg: right.vreg },
        ],
        encode: (phys) => [
          packR3(opcode.eqFixed, phys(BANK_W64, dst.vreg), phys(left.bank, left.vreg), phys(right.bank, right.vreg), sub),
        ],
      });
      return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
    }

    if (left.type === 'bool') {
      const right = this.compileExpression(current.right, loop, bindings);
      if (right.type !== 'bool') throw new TypeError(`${op} requires matching types`);
      if (!isEquality) throw new TypeError(`${op} requires numeric operands`);
      const sub = cc | CMP_FLAG_BOOL;
      const dst = this.allocVreg('bool');
      this.pushIr(1, opcode.cmp64, {
        write: dst,
        reads: [
          { bank: BANK_W64, vreg: left.vreg },
          { bank: BANK_W64, vreg: right.vreg },
        ],
        encode: (phys) => [
          packR3(opcode.cmp64, phys(BANK_W64, dst.vreg), phys(BANK_W64, left.vreg), phys(BANK_W64, right.vreg), sub),
        ],
      });
      return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
    }

    // Numeric comparison (u64/i64 -> cmp64, u128/i128 -> cmp128).
    const is128 = left.type === 'u128' || left.type === 'i128';
    const isSigned = left.type === 'i64' || left.type === 'i128';
    const opCode = is128 ? opcode.cmp128 : opcode.cmp64;
    const sub = cc | (isSigned ? CMP_FLAG_SIGNED : 0);
    const dst = this.allocVreg('bool');
    if (useImm && immLit.type === left.type) {
      const immWord = Number(BigInt.asUintN(32, immLit.value)) >>> 0;
      this.pushIr(2, opCode, {
        write: dst,
        reads: [{ bank: left.bank, vreg: left.vreg }],
        encode: (phys) => [
          packR3(opCode, phys(BANK_W64, dst.vreg), phys(left.bank, left.vreg), 0, sub | CMP_FLAG_IMM_RHS),
          immWord,
        ],
      });
    } else {
      const right = this.compileExpression(current.right, loop, bindings);
      if (left.type !== right.type) throw new TypeError(`${op} requires matching types`);
      this.pushIr(1, opCode, {
        write: dst,
        reads: [
          { bank: left.bank, vreg: left.vreg },
          { bank: right.bank, vreg: right.vreg },
        ],
        encode: (phys) => [
          packR3(opCode, phys(BANK_W64, dst.vreg), phys(left.bank, left.vreg), phys(right.bank, right.vreg), sub),
        ],
      });
    }
    return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
  }

  emitLiteral(value: Literal): ExpressionResult {
    const dst = this.allocVreg(value.type);
    switch (value.type) {
      case 'bool': {
        const bit = value.value ? 1 : 0;
        this.pushIr(1, opcode.const, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.const, constKind.bool, phys(BANK_W64, dst.vreg), bit)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: 'bool', maxLength: 0 };
      }
      case 'u64':
      case 'i64': {
        const poolIdx = this.addConstU64(BigInt.asUintN(64, value.value));
        const kind = value.type === 'u64' ? constKind.u64 : constKind.i64;
        this.pushIr(1, opcode.const, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.const, kind, phys(BANK_W64, dst.vreg), poolIdx)],
        });
        return { bank: BANK_W64, vreg: dst.vreg, type: value.type, maxLength: 0 };
      }
      case 'pubkey': {
        const pkIdx = this.addPubkey(value.value);
        this.pushIr(1, opcode.const, {
          write: dst,
          reads: [],
          encode: (phys) => [packB4(opcode.const, constKind.pubkey, phys(BANK_PK, dst.vreg), pkIdx)],
        });
        return { bank: BANK_PK, vreg: dst.vreg, type: 'pubkey', maxLength: 0 };
      }
      case 'u128':
      case 'i128': {
        const offset = this.addBlob(encodeBigint(value.value, 16));
        const kind = value.type === 'u128' ? constKind.u128 : constKind.i128;
        this.pushIr(2, opcode.const, {
          write: dst,
          reads: [],
          encode: (phys) => [
            packB4(opcode.const, kind, phys(BANK_W128, dst.vreg), 0),
            packB4(offset & 0xff, (offset >>> 8) & 0xff, 16, 0),
          ],
        });
        return { bank: BANK_W128, vreg: dst.vreg, type: value.type, maxLength: 0 };
      }
      case 'bytes': {
        const offset = this.addBlob(value.value);
        const len = value.value.length;
        this.pushIr(2, opcode.const, {
          write: dst,
          reads: [],
          encode: (phys) => [
            packB4(opcode.const, constKind.bytes, phys(BANK_BYTES, dst.vreg), 0),
            packB4(offset & 0xff, (offset >>> 8) & 0xff, len & 0xff, (len >>> 8) & 0xff),
          ],
        });
        return { bank: BANK_BYTES, vreg: dst.vreg, type: 'bytes', maxLength: len };
      }
    }
  }

  compileSeedSegment(value: ExpressionResult): IrSegment {
    const kindMap: Record<ValueType, number> = {
      bool: dataSegmentKind.bool,
      u64: dataSegmentKind.u64,
      i64: dataSegmentKind.i64,
      u128: dataSegmentKind.u128,
      i128: dataSegmentKind.i128,
      pubkey: dataSegmentKind.pubkey,
      bytes: dataSegmentKind.bytes,
    };
    return { kind: kindMap[value.type], vreg: value.vreg, bank: value.bank, offset: 0, len: 0 };
  }

  /**
   * Unconditional per-bank linear-scan register allocator with two-zone loop partitioning:
   * - Zone 0 (`0 .. carryLimit[B]`): values that are carried in a loop OR live across a loop body.
   * - Zone 1 (`carryLimit[B] .. counts[B]`): loop-local scratch values and root values that do not
   *   cross any loop body.
   *
   * Eliminates `BVM1`'s 2.5 KiB loop snapshot completely while staying 100% compliant with the
   * `BVM2` verifier's `carry_limit_*` rules.
   */
  allocateRegisters(): {
    counts: Record<RegisterBank, number>;
    carryLimits: Record<RegisterBank, number>;
    phys: (bank: RegisterBank, vreg: number) => number;
  } {
    const banks: RegisterBank[] = [BANK_W64, BANK_W128, BANK_PK, BANK_BYTES];
    const counts: Record<RegisterBank, number> = { 0: 0, 1: 0, 2: 0, 3: 0 };
    const carryLimits: Record<RegisterBank, number> = { 0: 0, 1: 0, 2: 0, 3: 0 };
    const assigned: Record<RegisterBank, number[]> = { 0: [], 1: [], 2: [], 3: [] };

    for (const bank of banks) {
      const vcount = this.nextVreg[bank];
      if (vcount === 0) continue;

      const first = new Array<number>(vcount).fill(Number.POSITIVE_INFINITY);
      const last = new Array<number>(vcount).fill(-1);
      const touch = (vreg: number, pc: number) => {
        if (pc < first[vreg]!) first[vreg] = pc;
        if (pc > last[vreg]!) last[vreg] = pc;
      };

      for (const inst of this.ir) {
        for (const r of inst.reads) {
          if (r.bank === bank) touch(r.vreg, inst.pc);
        }
        if (inst.segRange) {
          const [start, len] = inst.segRange;
          for (let s = start; s < start + len; s += 1) {
            const seg = this.segments[s]!;
            if (seg.bank === bank) touch(seg.vreg, inst.pc);
          }
        }
        if (inst.write && inst.write.bank === bank) touch(inst.write.vreg, inst.pc);
      }

      // Outer variables assigned inside if/else stay live through ENDIF so sibling branches never alias them.
      for (const span of this.ifAssignSpans) {
        for (const ref of span.assigned) {
          if (ref.bank === bank) touch(ref.vreg, span.endifPc);
        }
      }

      // Partition into Zone 0 (carried or live across any loop body) vs Zone 1 (loop-local / non-crossing).
      const isZone0 = new Array<boolean>(vcount).fill(false);
      for (const loop of this.loopSpans) {
        for (const ref of loop.carried) {
          if (ref.bank === bank) {
            isZone0[ref.vreg] = true;
            touch(ref.vreg, loop.startPc);
            touch(ref.vreg, loop.endPc);
          }
        }
        for (let v = 0; v < vcount; v += 1) {
          if (first[v]! < loop.startPc && last[v]! >= loop.bodyStartPc) {
            isZone0[v] = true;
            if (last[v]! < loop.endPc) last[v] = loop.endPc;
          }
        }
      }

      // Re-scan loops in case extending one loop's range caused a vreg to cross a later loop.
      for (const loop of this.loopSpans) {
        for (let v = 0; v < vcount; v += 1) {
          if (first[v]! < loop.startPc && last[v]! >= loop.bodyStartPc) {
            isZone0[v] = true;
            if (last[v]! < loop.endPc) last[v] = loop.endPc;
          }
        }
      }

      const map = new Array<number>(vcount).fill(NO_INDEX);

      const linearScan = (vregs: number[], offset: number): number => {
        vregs.sort((x, y) => first[x]! - first[y]! || x - y);
        const busyUntil: number[] = [];
        for (const v of vregs) {
          let slot = busyUntil.findIndex((end) => end < first[v]!);
          if (slot < 0) slot = busyUntil.length;
          busyUntil[slot] = last[v]!;
          map[v] = offset + slot;
        }
        return busyUntil.length;
      };

      const zone0Vregs: number[] = [];
      const zone1Vregs: number[] = [];
      for (let v = 0; v < vcount; v += 1) {
        if (last[v]! < 0) continue;
        if (isZone0[v]) zone0Vregs.push(v);
        else zone1Vregs.push(v);
      }

      const zone0Count = linearScan(zone0Vregs, 0);
      const zone1Count = linearScan(zone1Vregs, zone0Count);
      const total = zone0Count + zone1Count;
      const limit = BANK_LIMITS[bank];
      if (total > limit) {
        const busiest = this.busiestSourceEntry(first, last);
        throw new RangeError(
          `Template uses more than ${limit} ${BANK_NAMES[bank]} registers: ${total} values are live at once at ${busiest.path}${busiest.label ? ` (${busiest.label})` : ''}`,
        );
      }
      carryLimits[bank] = this.loopSpans.length > 0 ? zone0Count : 0;
      counts[bank] = total;
      assigned[bank] = map;
    }

    return {
      counts,
      carryLimits,
      phys: (bank, vreg) => {
        const target = assigned[bank][vreg];
        if (target === undefined || target === NO_INDEX) {
          throw new Error(`Internal register allocation error: unassigned ${BANK_NAMES[bank]} vreg ${vreg}`);
        }
        return target;
      },
    };
  }

  busiestSourceEntry(first: readonly number[], last: readonly number[]): SourceMapEntry {
    let bestEntry = this.sourceMap[0] ?? { pc: 0, path: 'template' };
    let bestCount = -1;
    for (const entry of this.sourceMap) {
      let live = 0;
      for (let v = 0; v < first.length; v += 1) {
        if (first[v]! <= entry.pc && entry.pc <= last[v]!) live += 1;
      }
      if (live > bestCount || (live === bestCount && !bestEntry.path.startsWith('steps') && entry.path.startsWith('steps'))) {
        bestCount = live;
        bestEntry = entry;
      }
    }
    return bestEntry;
  }

  groupIndex(group: string): number {
    const index = this.accountGroupIndices.get(group);
    if (index === undefined) throw new TypeError(`Unknown account group: ${group}`);
    return index;
  }

  requirePinnedProgram(reference: AccountReference, constraint: AccountConstraint, role: string): void {
    if (!constraint.executable) throw new TypeError(`${role} account must require executable=true`);
    if (!constraint.address && !constraint.unsafeUnpinned) {
      throw new TypeError(
        `${role} account ${reference.name} must pin an address; set unsafeUnpinned: true to accept any program`,
      );
    }
  }

  encodeSysvar(reference: AccountReference): number {
    const constraint = reference.kind === 'account' ? this.constraintFor(reference, undefined) : undefined;
    if (!constraint?.address || !equalBytes(constraint.address, INSTRUCTIONS_SYSVAR_ADDRESS_BYTES)) {
      throw new TypeError(
        `Account ${reference.name} must be a fixed account pinned to the Instructions sysvar (INSTRUCTIONS_SYSVAR_ADDRESS_BYTES)`,
      );
    }
    return this.encodeAccountReference(reference, undefined);
  }

  requirePinnedForRead(reference: AccountReference, constraint: AccountConstraint): void {
    const hasOwner = constraint.owner !== undefined || (constraint.owners !== undefined && constraint.owners.length > 0);
    if (!hasOwner && !constraint.address && !constraint.unsafeUnpinned) {
      throw new TypeError(
        `Account ${reference.name} is read as data but pins neither owner nor address; set unsafeUnpinned: true to read untrusted data`,
      );
    }
  }

  raiseDataFloor(reference: AccountReference, end: number): void {
    const key = reference.kind === 'account' ? fixedKey(reference.name) : rowKey(reference.name);
    this.requiredDataLength.set(key, Math.max(this.requiredDataLength.get(key) ?? 0, end));
  }

  encodeAccountReference(reference: AccountReference, loop: LoopKind | undefined): number {
    if (reference.kind === 'account') {
      const index = this.fixedIndices.get(reference.name);
      if (index === undefined) throw new TypeError(`Unknown fixed account: ${reference.name}`);
      return index;
    }
    if (loop !== 'rows') throw new TypeError('Iteration accounts are only valid inside forEach');
    const index = this.batchIndices.get(reference.name);
    if (index === undefined) throw new TypeError(`Unknown batch account: ${reference.name}`);
    return ITERATION_ACCOUNT_BIT | index;
  }

  constraintFor(reference: AccountReference, loop: LoopKind | undefined): AccountConstraint {
    if (reference.kind === 'account') {
      const index = this.fixedIndices.get(reference.name);
      if (index === undefined) throw new TypeError(`Unknown fixed account: ${reference.name}`);
      return this.fixedEntries[index]![1];
    }
    if (loop !== 'rows') throw new TypeError('Iteration accounts are only valid inside forEach');
    const index = this.batchIndices.get(reference.name);
    if (index === undefined) throw new TypeError(`Unknown batch account: ${reference.name}`);
    return this.batchEntries[index]![1];
  }

  addConstU64(value: bigint): number {
    const existing = this.constU64Indices.get(value);
    if (existing !== undefined) return existing;
    const idx = this.constsU64.length;
    if (idx >= MAX_CONSTS_U64) throw new RangeError(`Template uses more than ${MAX_CONSTS_U64} u64 constants`);
    this.constsU64.push(value);
    this.constU64Indices.set(value, idx);
    return idx;
  }

  addPubkey(value: Uint8Array): number {
    if (value.length !== 32) throw new RangeError('Pubkeys must contain 32 bytes');
    const key = toHex(value);
    const existing = this.pubkeyIndices.get(key);
    if (existing !== undefined) return existing;
    const index = this.pubkeys.length;
    if (index >= MAX_PUBKEYS) throw new RangeError(`Template contains more than ${MAX_PUBKEYS} pubkey constants`);
    this.pubkeys.push(value.slice());
    this.pubkeyIndices.set(key, index);
    return index;
  }

  addBlob(value: Uint8Array): number {
    const offset = this.blob.length;
    this.blob.push(...value);
    if (this.blob.length > 0xffff) throw new RangeError('Template blob exceeds 65535 bytes');
    return offset;
  }
}

export function compileTemplate(
  input: TemplateInput | Template,
  options: ComputeManifestOptions = {},
): CompiledTemplate {
  const parsed = TemplateSchema.parse(input);
  const expanded = expandInlineModules(parsed);
  // Re-validate merged template limits (accounts, inputs, groups, loops, if depth).
  const validated = TemplateSchema.parse(expanded);
  return new Compiler(validated).compile(options);
}

function fixedKey(name: string): string {
  return `account:${name}`;
}

function rowKey(name: string): string {
  return `row:${name}`;
}

function requireType(value: ExpressionResult, expected: ValueType, context: string): void {
  if (value.type !== expected) throw new TypeError(`${context} requires ${expected}; received ${value.type}`);
}

function isNumeric(type: ValueType): boolean {
  return type === 'u64' || type === 'i64' || type === 'u128' || type === 'i128';
}

function isUnsigned(type: ValueType): boolean {
  return type === 'u64' || type === 'u128';
}

function fixedValueLength(type: Exclude<ValueType, 'bytes'>): number {
  return { bool: 1, u64: 8, i64: 8, u128: 16, i128: 16, pubkey: 32 }[type];
}

function encodeBigint(value: bigint, byteLength: number): Uint8Array {
  const writer = new Writer();
  writer.bigint(value, byteLength);
  return writer.finish();
}

function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  return left.length === right.length && left.every((byte, index) => byte === right[index]);
}

function toHex(value: Uint8Array): string {
  return [...value].map((byte) => byte.toString(16).padStart(2, '0')).join('');
}
