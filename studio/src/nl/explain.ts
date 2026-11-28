/**
 * Deterministic Template → Natural-Language signing explainer.
 *
 * Works from verified bytecode (compiled from a `StudioGraph`, or pasted raw) plus the verifier's
 * PC-addressed findings, the protocol registry and optional graph naming, producing an executive
 * summary, a trust & capability scorecard, severity-tiered red flags (mapped to canvas nodes), a
 * numbered plain-English walkthrough and a Lighthouse post-condition section.
 */

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_WRITABLE,
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  type Bank,
  CAP_ALL_PROGRAMS_PINNED,
  CAP_ALL_READS_DISCRIMINATED,
  CAP_ALL_READS_PINNED,
  CAP_DELEGATES_SIGNER_TO_CPI,
  CAP_IMMUTABLE,
  CAP_NO_CLOCK,
  CAP_NO_CLOCK_BRANCH,
  CAP_NO_DYNAMIC_WRITABLE,
  CAP_NO_SELF_REENTRY,
  CAP_NO_UNSCANNED_GROUPS,
  CAP_SAFETY_MASK,
  CAP_STRICT_READONLY_COMPLETE,
  CAP_USES_INTROSPECTION,
  CAP_ZERO_CPI,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  DATA_KIND_NAMES,
  DATA_LITERAL,
  ED25519_PROGRAM_ADDRESS,
  INLINE_COMFORT_BYTES,
  INPUT_TYPE_NAMES,
  ITERATION_ACCOUNT_BIT,
  MAX_EXPANDED_CPIS,
  MAX_INLINE_PAYLOAD_LEN,
  MAX_TEMPLATE_PAYLOAD_LEN,
  MAX_WORST_CASE_VM_CU,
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
  OP_ELSE,
  OP_EMIT,
  OP_EQ_FIXED,
  OP_FOREACH,
  OP_GUARD_SIGNER_GROUP,
  OP_IF,
  OP_INVOKE,
  OP_IX_META,
  OP_IX_READ,
  OP_LOAD_INPUT,
  OP_MOVE,
  OP_MUL_DIV,
  OP_POW10,
  OP_READ_ACCOUNT,
  OP_READ_BYTES,
  OP_REPEAT,
  OP_REQUIRE,
  OP_REVALIDATE_ACCOUNT,
  OP_SELECT,
  OP_SET_RETURN_DATA,
  OP_SHA256,
  OP_SIGNED_DELTA,
  OP_SLICE_BYTES,
  OP_VERIFY_MERKLE,
  PC_KIND_NAMES,
  READ_BYTES,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_KIND_MASK,
  READ_KIND_NAMES,
  SINGLE_TX_CREATE_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  TOKEN_2022_PROGRAM_ADDRESS,
  TOKEN_PROGRAM_ADDRESS,
} from '../bvm2/constants.js';
import { encodeBase58, hexEncode, sha256, utf8Decode } from '../bvm2/crypto.js';
import { instructionOperands, regKey } from '../bvm2/operands.js';
import { parseBytesText } from '../bvm2/textbytes.js';
import { decodePostConditionTrailer, encodePostConditionTrailer, type PostCondition, postConditionRecordSize } from '../bvm2/trailer.js';
import { type VerifyResult, verifyProgram } from '../bvm2/verify.js';
import { type CapabilityManifest, detectTemplatePayload, type ParsedInstruction, type ParsedProgram, unpackB4, unpackR3 } from '../bvm2/wire.js';
import { type CompileNaming, type CompileResult, compileGraphToBvm2 } from '../graph/compiler.js';
import { analyzeVariables } from '../graph/decompiler.js';
import type { StudioGraph } from '../graph/types.js';
import { accountFacts, accountFlagLabels, accountPinLabels, type AccountFacts, describeAccountRole, short, suggestAccountNames, suggestInputNames } from './naming.js';
import { fieldAt, identifyInstruction, knownProgram } from './registry.js';
import type {
  AccountExplanation,
  ExecutionMode,
  ExplainInput,
  ExplainOptions,
  Mutability,
  NaturalLanguageReport,
  PostConditionExplanation,
  RiskWarning,
  ScoreCard,
  Severity,
  SquadsReadiness,
  WalkthroughKind,
  WalkthroughStep,
} from './types.js';

// --- formatting helpers ----------------------------------------------------------------------------

export function fmtInt(v: bigint | number): string {
  const s = BigInt(v).toString();
  const neg = s.startsWith('-');
  const digits = neg ? s.slice(1) : s;
  const grouped = digits.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  return neg ? `-${grouped}` : grouped;
}

/** Shown as an INFO remediation / Squads note: post-conditions are an optional extra on clean templates. */
export const LIGHTHOUSE_OPTIONAL = 'Optional: attach a Lighthouse post-condition trailer (PC_SOL_MAX_DEBIT / PC_TOKEN_MIN_DELTA) to enforce an extra balance floor.';

const hex8 = (n: number) => `0x${(n >>> 0).toString(16).padStart(8, '0')}`;
const code = (s: string) => `\`${s}\``;
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`;
/** `1 lamport`, `5,000 lamports`, `1 base unit` … (singular only for exactly 1). */
const units = (n: bigint, w: string) => `${fmtInt(n)} ${w}${n === 1n ? '' : 's'}`;

function list(items: string[]): string {
  if (items.length <= 1) return items.join('');
  if (items.length === 2) return `${items[0]} and ${items[1]}`;
  return `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`;
}

export function executionMode(bytes: number): { mode: ExecutionMode; label: string } {
  if (bytes <= INLINE_COMFORT_BYTES) return { mode: 'inline', label: `RunInline-ready (${bytes} B ≤ ${INLINE_COMFORT_BYTES} B): can ship ephemerally inside the transaction — zero rent` };
  if (bytes <= SINGLE_TX_CREATE_BYTES) return { mode: 'single-tx', label: `Single-transaction CreateTemplate (${bytes} B ≤ ${SINGLE_TX_CREATE_BYTES} B)${bytes <= MAX_INLINE_PAYLOAD_LEN ? '; still RunInline-capable' : ''}` };
  if (bytes <= MAX_TEMPLATE_PAYLOAD_LEN) return { mode: 'chunked', label: `Chunked upload (Begin → WriteChunk × n → Finalize; ${bytes} B ≤ ${fmtInt(MAX_TEMPLATE_PAYLOAD_LEN)} B)` };
  return { mode: 'too-large', label: `Too large (${bytes} B > ${fmtInt(MAX_TEMPLATE_PAYLOAD_LEN)} B)` };
}

// --- context ------------------------------------------------------------------------------------------

interface Ctx {
  p: ParsedProgram;
  verify: VerifyResult;
  manifest?: CapabilityManifest;
  acctNames: string[];
  inputNames: string[];
  groupNames: string[];
  facts: AccountFacts[];
  pcNodes: Map<number, string[]>;
  pcLabels: Record<number, string>;
  graph?: StudioGraph;
  cpiInstructionNames: (string | undefined)[];
  vars: { varDefPcs: Set<number>; assignPcs: Set<number> };
  varNames: Map<string, string>;
  postConditions: PostCondition[];
  trailerBytes?: Uint8Array;
  mutability: Mutability;
}

function nodesFor(ctx: Ctx, pcs: number[]): string[] {
  const out = new Set<string>();
  for (const pc of pcs) for (const n of ctx.pcNodes.get(pc) ?? []) out.add(n);
  return [...out];
}

function acctName(ctx: Ctx, ref: number): string {
  const idx = (ref & ITERATION_ACCOUNT_BIT) !== 0 ? ctx.p.header.fixedAccountCount + (ref & ~ITERATION_ACCOUNT_BIT) : ref;
  return ctx.acctNames[idx] ?? `a${ref}`;
}

function acctIndex(ctx: Ctx, ref: number): number {
  return (ref & ITERATION_ACCOUNT_BIT) !== 0 ? ctx.p.header.fixedAccountCount + (ref & ~ITERATION_ACCOUNT_BIT) : ref;
}

function runtimeAccountName(ctx: Ctx, index: number): string {
  const h = ctx.p.header;
  if (index < h.fixedAccountCount) return ctx.acctNames[index] ?? `#${index}`;
  if (h.batchStride > 0) {
    const r = index - h.fixedAccountCount;
    const row = Math.floor(r / h.batchStride);
    const j = r % h.batchStride;
    return `${ctx.acctNames[h.fixedAccountCount + j] ?? `r${j}`}[row ${row}]`;
  }
  return `#${index}`;
}

function programLabel(ctx: Ctx, ref: number): { name: string; pinned: boolean; address?: string } {
  const f = ctx.facts[acctIndex(ctx, ref)];
  if (f?.address) {
    const k = knownProgram(f.address);
    return { name: k ? k.name : `program ${short(f.address)}`, pinned: true, address: f.address };
  }
  return { name: `caller-chosen program ${code(acctName(ctx, ref))}`, pinned: false };
}

// --- symbolic value descriptions ---------------------------------------------------------------------

class Describer {
  regs = new Map<string, string>();
  constructor(readonly ctx: Ctx) {}

  get(bank: Bank, reg: number): string {
    return this.regs.get(`${bank}:${reg}`) ?? `${'wqkb'[bank]}${reg}`;
  }

  clip(s: string): string {
    return s.length > 180 ? `${s.slice(0, 177)}…` : s;
  }

  constText(inst: ParsedInstruction): string {
    const w1 = inst.words[1] ?? 0;
    const [, f1, , f3] = unpackB4(inst.words[0]!);
    const p = this.ctx.p;
    if (f1 === CONST_BOOL) return f3 !== 0 ? 'true' : 'false';
    if (f1 === CONST_U64) return fmtInt(p.constsU64[f3] ?? 0n);
    if (f1 === CONST_I64) return fmtInt(BigInt.asIntN(64, p.constsU64[f3] ?? 0n));
    if (f1 === CONST_PUBKEY) {
      const addr = encodeBase58(p.pubkeys[f3] ?? new Uint8Array(32));
      const k = knownProgram(addr);
      return k ? `the ${k.name} address` : `pinned key ${code(short(addr))}`;
    }
    const off = w1 & 0xffff;
    const len = (w1 >>> 16) & 0xffff;
    const bytes = p.blob.slice(off, off + len);
    if (f1 === CONST_U128 || f1 === CONST_I128) {
      let v = 0n;
      for (let i = bytes.length - 1; i >= 0; i -= 1) v = (v << 8n) | BigInt(bytes[i]!);
      if (f1 === CONST_I128) v = BigInt.asIntN(128, v);
      return v > 1n << 64n ? `0x${v.toString(16)}` : fmtInt(v);
    }
    if (f1 === CONST_BYTES) return `bytes ${code(`0x${hexEncode(bytes).slice(0, 24)}${len > 12 ? '…' : ''}`)} (${len} B)`;
    return 'a constant';
  }

  readField(ref: number, off: number, kind: number, dyn: string | undefined): string {
    const ctx = this.ctx;
    const name = code(acctName(ctx, ref));
    const facts = ctx.facts[acctIndex(ctx, ref)];
    if (!dyn && facts?.layout) {
      const f = fieldAt(facts.layout, off);
      if (f) {
        const layoutName = facts.layout.key === 'splTokenAccount' ? 'token account' : facts.layout.key === 'splMint' ? 'mint' : facts.layout.name;
        return `${name}'s ${f.description} (${layoutName} ${code(f.name)})`;
      }
    }
    const kindName = READ_KIND_NAMES[kind] ?? 'value';
    return `the ${kindName} at offset ${dyn ?? off} of ${name}`;
  }

  /** A field label attached to the graph block that produced `pc` (e.g. `route.platformFeeBps`). */
  nodeFieldLabel(pc: number): string | undefined {
    const g = this.ctx.graph;
    if (!g) return undefined;
    for (const id of this.ctx.pcNodes.get(pc) ?? []) {
      const n = g.nodes.find((x) => x.id === id);
      if (n?.config.fieldLabel) return n.config.fieldLabel;
    }
    return undefined;
  }

  /** Returns the description of the value produced by `inst`. */
  describe(inst: ParsedInstruction): string {
    const op0 = inst.words[0]! & 0xff;
    if (op0 === OP_READ_BYTES || op0 === OP_IX_READ) {
      const fl = this.nodeFieldLabel(inst.pc);
      if (fl) return code(fl);
    }
    return this.describeRaw(inst);
  }

  describeRaw(inst: ParsedInstruction): string {
    const w0 = inst.words[0]!;
    const w1 = inst.words[1] ?? 0;
    const [op, f1, f2, f3] = unpackB4(w0);
    const { a, b, sub } = unpackR3(w0);
    const [w10, w11, w12, w13] = unpackB4(w1);
    const W = (r: number) => this.get(BANK_W64, r);
    const Q = (r: number) => this.get(BANK_W128, r);
    const K = (r: number) => this.get(BANK_PK, r);
    const B = (r: number) => this.get(BANK_BYTES, r);
    const ctx = this.ctx;
    switch (op) {
      case OP_LOAD_INPUT: {
        const isRow = (f2 & ITERATION_ACCOUNT_BIT) !== 0;
        const idx = isRow ? ctx.p.header.fixedInputCount + (f2 & ~ITERATION_ACCOUNT_BIT) : f2;
        return `${isRow ? 'row input' : 'input'} ${code(ctx.inputNames[idx] ?? `i${f2}`)}`;
      }
      case OP_CONST:
        return this.constText(inst);
      case OP_MOVE:
        return this.get(f1 as Bank, f3);
      case OP_ALU_64: {
        const s = sub & 0x1f;
        const imm = (sub & 0x20) !== 0;
        const rhs = imm ? fmtInt(s >= 12 && s <= 18 ? w1 | 0 : w1 >>> 0) : W(b);
        const sym = ['+', '−', '×', '÷', 'mod', 'min', 'max', '<<', '>>', '&', '|', '^', '+', '−', '×', '÷', 'mod', 'min', 'max'][s];
        if (s === 5 || s === 6 || s === 17 || s === 18) return `${sym}(${W(a)}, ${rhs})`;
        if (s <= 18) return `(${W(a)} ${sym} ${rhs})`;
        if (s === 19) return `(${W(a)} and ${W(b)})`;
        if (s === 20) return `(${W(a)} or ${W(b)})`;
        if (s === 21) return `not ${W(a)}`;
        if (s === 22 || s === 23) return W(a);
        if (s === 24) return `−${W(a)}`;
        return `|${W(a)}|`;
      }
      case OP_ALU_128: {
        const s = sub & 0x1f;
        const imm = (sub & 0x20) !== 0;
        if (s >= 19 && s <= 22) return W(a);
        if (s >= 23 && s <= 28) return Q(a);
        if (s === 29) return `−${Q(a)}`;
        if (s === 30) return `|${Q(a)}|`;
        const rhs = imm ? fmtInt(s >= 12 ? w1 | 0 : w1 >>> 0) : s === 7 || s === 8 ? W(b) : Q(b);
        const sym = ['+', '−', '×', '÷', 'mod', 'min', 'max', '<<', '>>', '&', '|', '^', '+', '−', '×', '÷', 'mod', 'min', 'max'][s];
        if (s === 5 || s === 6 || s === 17 || s === 18) return `${sym}(${Q(a)}, ${rhs})`;
        return `(${Q(a)} ${sym} ${rhs})`;
      }
      case OP_MUL_DIV: {
        const is128 = (f1 & 2) !== 0;
        const R = is128 ? Q : W;
        return `${R(f3)} × ${R(w10)} ÷ ${R(w11)}${(f1 & 1) !== 0 ? ' (rounded up)' : ''}`;
      }
      case OP_POW10:
        return `10^${W(f3)}`;
      case OP_SIGNED_DELTA: {
        const R = sub === 3 ? Q : W;
        return `the exact change ${R(a)} − ${R(b)}`;
      }
      case OP_CMP_64:
      case OP_CMP_128: {
        const sym = ['=', '≠', '<', '≤', '>', '≥'][sub & 7];
        const imm = (sub & 0x20) !== 0;
        const signed = (sub & 8) !== 0;
        const R = op === OP_CMP_64 ? W : Q;
        const rhs = imm ? fmtInt(signed ? w1 | 0 : w1 >>> 0) : R(b);
        return `${R(a)} ${sym} ${rhs}`;
      }
      case OP_EQ_FIXED: {
        const R = (sub & 1) !== 0 ? B : K;
        return `${R(a)} ${(sub & 2) !== 0 ? 'differs from' : 'equals'} ${R(b)}`;
      }
      case OP_SELECT:
        return `(${W(f3)} ? ${this.get(f1 as Bank, w10)} : ${this.get(f1 as Bank, w11)})`;
      case OP_ACCOUNT_META: {
        if (f1 === 6) return 'the current row index';
        if (f1 === 7) return `the number of accounts in group ${code(ctx.groupNames[f3] ?? `g${f3}`)}`;
        const field = ['address', 'owner program', 'SOL balance (lamports)', 'data length', 'emptiness', 'writability'][f1] ?? 'metadata';
        return `${code(acctName(ctx, f3))}'s ${field}`;
      }
      case OP_READ_ACCOUNT: {
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        if (kind === READ_BYTES) {
          const len = (f1 & READ_FLAG_DYN_LEN) !== 0 ? W(w12) : `${w12 | (w13 << 8)}`;
          return `${len} bytes at offset ${dynOff ? W(w10) : w10 | (w11 << 8)} of ${code(acctName(ctx, f3))}`;
        }
        return this.readField(f3, w10 | (w11 << 8), kind, dynOff ? W(w10) : undefined);
      }
      case OP_READ_BYTES:
        return `the ${READ_KIND_NAMES[f1 & READ_KIND_MASK]} at offset ${(f1 & READ_FLAG_DYN_OFFSET) !== 0 ? W(w10) : w10 | (w11 << 8)} of ${B(f3)}`;
      case OP_SLICE_BYTES:
        return `a slice of ${B(f3)}`;
      case OP_BYTES_LEN:
        return `the length of ${B(f2)}`;
      case OP_CAPTURE_RETURN_DATA:
        return f2 === NO_INDEX ? 'the return data of the last CPI' : `the return data of ${programLabel(ctx, f2).name}`;
      case OP_SHA256:
        return `SHA-256(${this.parts(w10 | (w11 << 8), f2).join(' ‖ ')})`;
      case OP_VERIFY_MERKLE:
        return `${B(w11)} proves ${K(f3)} is in the ${(f1 & 1) !== 0 ? 'positional' : 'sorted-pair'} Merkle tree ${K(w10)}`;
      case OP_DERIVE_PDA:
      case OP_CREATE_PDA:
        return `the PDA of ${programLabel(ctx, f3).name} for seeds [${this.parts(w10 | (w11 << 8), w12).join(', ')}]`;
      case OP_CLOCK:
        return ['the current slot', 'the current unix time', 'the current epoch'][f1] ?? 'the clock';
      case OP_IX_META: {
        if (f1 === 0) return 'the number of instructions in this transaction';
        if (f1 === 1) return 'this instruction’s index in the transaction';
        const ix = `instruction #${W(w10)}`;
        if (f1 === 2) return `the program called by ${ix}`;
        if (f1 === 3) return `the account count of ${ix}`;
        if (f1 === 4) return `account #${W(w11)} of ${ix}`;
        if (f1 === 5) return `the signer/writable flags of account #${W(w11)} of ${ix}`;
        return `the data length of ${ix}`;
      }
      case OP_IX_READ: {
        const kind = f1 & READ_KIND_MASK;
        return `the ${READ_KIND_NAMES[kind]} at data offset ${W(w11)} of instruction #${W(w10)}`;
      }
      default:
        return 'a value';
    }
  }

  parts(start: number, len: number): string[] {
    const out: string[] = [];
    for (let i = start; i < start + len; i += 1) {
      const s = this.ctx.p.segments[i];
      if (!s) continue;
      if (s.kind === DATA_LITERAL) {
        const bytes = this.ctx.p.blob.slice(s.offset, s.offset + s.len);
        out.push(literalText(bytes));
      } else {
        const enc = DATA_KIND_NAMES[s.kind] ?? 'value';
        const bank: Bank = enc === 'u128' || enc === 'i128' ? BANK_W128 : enc === 'pubkey' ? BANK_PK : enc === 'bytes' ? BANK_BYTES : BANK_W64;
        out.push(`${this.get(bank, s.register)} as ${enc}`);
      }
    }
    return out;
  }
}

function literalText(bytes: Uint8Array): string {
  const printable = bytes.length >= 3 && bytes.every((b) => b >= 0x20 && b < 0x7f);
  if (printable) return `"${utf8Decode(bytes)}"`;
  return code(`0x${hexEncode(bytes).slice(0, 18)}${bytes.length > 9 ? '…' : ''}`);
}

// --- walkthrough --------------------------------------------------------------------------------------

class Walker {
  readonly d: Describer;
  readonly insts: ParsedInstruction[];
  readonly pcToIdx = new Map<number, number>();
  constructor(readonly ctx: Ctx) {
    this.d = new Describer(ctx);
    this.insts = ctx.p.instructions;
    this.insts.forEach((inst, i) => this.pcToIdx.set(inst.pc, i));
  }

  step(kind: WalkthroughKind, text: string, pc?: number, extra: Partial<WalkthroughStep> = {}): WalkthroughStep {
    return { number: '', kind, text, pc, nodeIds: pc !== undefined ? nodesFor(this.ctx, [pc]) : undefined, ...extra };
  }

  label(pc: number): string | undefined {
    const l = this.ctx.pcLabels[pc];
    if (!l) return undefined;
    // Ignore default/mechanical block names.
    if (/^(Require|If \/ Else|Invoke CPI|Emit log|Set return data|Break If|Guard signer group|Assign|For Each Row|Repeat)$/i.test(l)) return undefined;
    return l;
  }

  /** Whether register `key` written at `pc` is next read only after an intervening INVOKE (a snapshot). */
  isSnapshot(pc: number, key: string): boolean {
    const start = this.pcToIdx.get(pc);
    if (start === undefined) return false;
    let sawInvoke = false;
    for (let i = start + 1; i < this.insts.length; i += 1) {
      const inst = this.insts[i]!;
      const ops = instructionOperands(this.ctx.p, inst);
      if (ops.reads.some((r) => regKey(r) === key)) return sawInvoke;
      if (ops.write && regKey(ops.write) === key) return false;
      if (inst.op === OP_INVOKE) sawInvoke = true;
    }
    return false;
  }

  walk(startIdx: number, endIdx: number, out: WalkthroughStep[], inLoop: boolean): void {
    const ctx = this.ctx;
    const f = ctx.verify.findings;
    let idx = startIdx;
    while (idx < endIdx) {
      const inst = this.insts[idx]!;
      const [op, f1, f2, f3] = unpackB4(inst.words[0]!);
      const pc = inst.pc;
      if (op === OP_IF) {
        const cond = this.d.get(BANK_W64, f1);
        const targetIdx = this.pcToIdx.get(pc + (f2 | (f3 << 8)) - 1)!;
        const target = this.insts[targetIdx]!;
        let endifIdx = targetIdx;
        const thenSteps: WalkthroughStep[] = [];
        const elseSteps: WalkthroughStep[] = [];
        const saved = new Map(this.d.regs);
        this.walk(idx + 1, targetIdx, thenSteps, inLoop);
        this.d.regs = new Map(saved);
        if ((target.words[0]! & 0xff) === OP_ELSE) {
          const [, , lo, hi] = unpackB4(target.words[0]!);
          endifIdx = this.pcToIdx.get(target.pc + (lo | (hi << 8)) - 1)!;
          this.walk(targetIdx + 1, endifIdx, elseSteps, inLoop);
          this.d.regs = new Map(saved);
        }
        const tainted = f.clockTaintedPcs.includes(pc);
        const label = this.label(pc);
        const children = [...thenSteps];
        if (elseSteps.length > 0) children.push(this.step('branch', '**Otherwise:**', target.pc, { children: elseSteps }));
        out.push(
          this.step('branch', `If ${cond}:${tainted ? ' (clock-dependent: simulation may take the other branch)' : ''}`, pc, {
            children,
            severity: tainted ? 'CRITICAL' : undefined,
          }),
        );
        idx = endifIdx + 1;
        continue;
      }
      if (op === OP_FOREACH || op === OP_REPEAT) {
        const h = ctx.p.header;
        const bodyWords = op === OP_FOREACH ? f2 | (f3 << 8) : (inst.words[1] ?? 0) & 0xffff;
        const bodyEndIdx = this.pcToIdx.get(pc + inst.words.length + bodyWords) ?? this.insts.length;
        const body: WalkthroughStep[] = [];
        this.walk(idx + 1, bodyEndIdx, body, true);
        let text: string;
        if (op === OP_FOREACH) {
          const rows = ctx.acctNames.slice(h.fixedAccountCount).map(code);
          text = `For each batch row (${h.batchMinIterations}–${h.batchMaxIterations} rows; each row supplies ${list(rows)}):`;
        } else {
          const tainted = f.clockTaintedPcs.includes(pc);
          text = `Repeat ${this.d.get(BANK_W64, f1)} times (max ${f2})${tainted ? ' (clock-dependent count)' : ''}:`;
        }
        out.push(this.step('loop', text, pc, { children: body }));
        idx = bodyEndIdx;
        continue;
      }
      this.instruction(inst, out, inLoop);
      idx += 1;
    }
  }

  instruction(inst: ParsedInstruction, out: WalkthroughStep[], inLoop: boolean): void {
    const ctx = this.ctx;
    const f = ctx.verify.findings;
    const w0 = inst.words[0]!;
    const w1 = inst.words[1] ?? 0;
    const w2 = inst.words[2] ?? 0;
    const [op, f1, f2, f3] = unpackB4(w0);
    const pc = inst.pc;
    const ops = instructionOperands(ctx.p, inst);
    const label = this.label(pc);
    const titled = (t: string) => (label ? `**${label}** — ${t}` : t);
    if (ops.write) {
      const key = regKey(ops.write);
      const desc = this.d.clip(this.d.describe(inst));
      const varName = ctx.varNames.get(`pc:${pc}`);
      if (ctx.vars.assignPcs.has(pc)) {
        const name = this.d.regs.get(key) ?? 'the running value';
        out.push(this.step('math', `Update ${name} ← ${desc}.`, pc));
        return;
      }
      if (ctx.vars.varDefPcs.has(pc)) {
        const name = `the running value ${code(varName ?? `var@${pc}`)}`;
        out.push(this.step('math', `Initialize ${name} = ${desc}.`, pc));
        this.d.regs.set(key, name);
        return;
      }
      if (op === OP_READ_ACCOUNT && this.isSnapshot(pc, key)) {
        out.push(this.step('read', titled(`Record ${desc} before the call below.`), pc));
      } else if (op === OP_CLOCK) {
        // Folded into the consuming step.
      } else if (op === OP_CAPTURE_RETURN_DATA) {
        out.push(this.step('read', titled(`Capture ${desc}.`), pc));
      }
      this.d.regs.set(key, op === OP_SIGNED_DELTA ? (label ? code(label) : 'the measured change') : desc);
      return;
    }
    switch (op) {
      case OP_REQUIRE: {
        const cond = this.d.get(BANK_W64, f1);
        out.push(this.step('guard', titled(`Require ${cond}.`), pc));
        return;
      }
      case OP_BREAK_IF: {
        const tainted = f.clockTaintedPcs.includes(pc);
        out.push(this.step('loop', titled(`Stop the loop if ${this.d.get(BANK_W64, f1)}.${tainted ? ' Clock-dependent.' : ''}`), pc, { severity: tainted ? 'CRITICAL' : undefined }));
        return;
      }
      case OP_REVALIDATE_ACCOUNT:
        out.push(this.step('security', titled(`Re-check ${code(acctName(ctx, f1))}'s owner, length and discriminator pins.`), pc));
        return;
      case OP_GUARD_SIGNER_GROUP: {
        const mask = (BigInt(w2 >>> 0) << 32n) | BigInt(w1 >>> 0);
        const allowed: string[] = [];
        for (let bit = 0; bit < 64; bit += 1) if (((mask >> BigInt(bit)) & 1n) !== 0n) allowed.push(code(ctx.acctNames[bit] ?? `#${bit}`));
        const group = code(ctx.groupNames[f2] ?? `g${f2}`);
        const signer = code(acctName(ctx, f3));
        const extras = [(f1 & 1) !== 0 ? 'members sorted and unique' : '', (f1 & 2) !== 0 ? `the signer's own SOL account may be writable` : ''].filter(Boolean);
        out.push(
          this.step(
            'security',
            titled(`Guard group ${group}: no writable member may be ${signer} or a token account / mint ${signer} owns, delegates or can close${allowed.length ? ` (except ${list(allowed)})` : ''}${extras.length ? `; ${extras.join('; ')}` : ''}.`),
            pc,
          ),
        );
        return;
      }
      case OP_INVOKE: {
        const cpi = ctx.p.cpis[f1];
        if (!cpi) return;
        const prog = programLabel(ctx, cpi.programAccount);
        const firstSeg = ctx.p.segments[cpi.segmentStart];
        const literal = firstSeg && firstSeg.kind === DATA_LITERAL && cpi.segmentLen > 0 ? ctx.p.blob.slice(firstSeg.offset, firstSeg.offset + firstSeg.len) : undefined;
        const ix = identifyInstruction(prog.address, literal) ?? (ctx.cpiInstructionNames[f1] ? { name: ctx.cpiInstructionNames[f1]!, description: '' } : undefined);
        const accts = ctx.p.cpiAccounts.slice(cpi.accountStart, cpi.accountStart + cpi.accountLen).map((r) => {
          const flags = [(r.flags & ACCOUNT_SIGNER) !== 0 ? 'signer' : '', (r.flags & ACCOUNT_WRITABLE) !== 0 ? 'writable' : '', (r.flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0 ? 'writable if passed writable' : ''].filter(Boolean);
          return `${code(acctName(ctx, r.account))}${flags.length ? ` (${flags.join(', ')})` : ''}`;
        });
        if (cpi.accountGroup !== NO_INDEX) accts.push(`every account in group ${code(ctx.groupNames[cpi.accountGroup] ?? `g${cpi.accountGroup}`)}`);
        const parts = this.d.parts(cpi.segmentStart, cpi.segmentLen);
        const dataParts = ix && literal && parts.length > 0 ? parts.slice(1) : parts;
        const ixText = ix ? ` · ${code(ix.name)}${ix.description ? ` (${ix.description})` : ''}` : '';
        const when = f2 !== NO_INDEX ? ` — only if ${this.d.get(BANK_W64, f2)}` : '';
        const unpinned = !prog.pinned;
        const unscanned = f.unscannedInvokePcs.includes(pc);
        const sev: Severity | undefined = unpinned || unscanned || f.clockTaintedPcs.includes(pc) ? 'CRITICAL' : undefined;
        const text = `Call **${prog.name}**${ixText}${when} with ${accts.length ? list(accts) : 'no accounts'}${dataParts.length ? `; data: ${list(dataParts)}` : ''}.${unpinned ? ' The program is not pinned: the transaction builder picks it.' : ''}${unscanned ? ' The forwarded group is unguarded.' : ''}`;
        out.push(this.step('cpi', titled(text), pc, { severity: sev }));
        return;
      }
      case OP_EMIT: {
        const parts = this.d.parts(w1 & 0xffff, f2);
        out.push(this.step('output', titled(`Log ${parts[0] ?? '?'}${parts.length > 1 ? ` with ${list(parts.slice(1))}` : ''}.`), pc));
        return;
      }
      case OP_SET_RETURN_DATA:
        out.push(this.step('output', titled(`Return ${list(this.d.parts(w1 & 0xffff, f2))} as this instruction’s return data.`), pc));
        return;
      default:
        void inLoop;
        void f3;
        return;
    }
  }
}

function numberSteps(steps: WalkthroughStep[], prefix = ''): void {
  steps.forEach((s, i) => {
    s.number = prefix ? `${prefix}.${i + 1}` : `${i + 1}`;
    if (s.children) numberSteps(s.children, s.number);
  });
}

// --- post-conditions --------------------------------------------------------------------------------

export function explainPostCondition(pc: PostCondition, accountName: string): string {
  const acct = code(accountName);
  switch (pc.kind) {
    case 'solMinDelta':
      return pc.minDelta >= 0n
        ? `${acct}’s SOL balance must end **at least ${units(pc.minDelta, 'lamport')} higher** (≈ ${Number(pc.minDelta) / 1e9} SOL) than before the run.`
        : `${acct} may lose **at most ${units(-pc.minDelta, 'lamport')}** (≈ ${Number(-pc.minDelta) / 1e9} SOL) of SOL during the run.`;
    case 'solMaxDebit':
      return `${acct} may be debited **at most ${units(pc.maxDebit, 'lamport')}** (≈ ${Number(pc.maxDebit) / 1e9} SOL); any larger outflow reverts the transaction.`;
    case 'tokenMinDelta':
      return pc.minDelta >= 0n
        ? `Token account ${acct} must be **credited at least ${units(pc.minDelta, 'base unit')}** (it may start empty / uncreated).`
        : `Token account ${acct} may decrease by **at most ${units(-pc.minDelta, 'base unit')}**.`;
    case 'tokenMaxDebit':
      return `**At most ${units(pc.maxDebit, 'base unit')}** may leave token account ${acct}; a larger debit reverts everything.`;
    case 'tokenAuthorityUnchanged':
      return `Token account ${acct}’s **owner, delegate, state, delegated amount and close authority are locked** — the run cannot hand control of it to anyone else.`;
    case 'accountOwnerIs': {
      const owner = encodeBase58(pc.expectedOwner);
      return `${acct} must be **owned by ${knownProgram(owner)?.name ?? code(short(owner))}** after the run.`;
    }
    case 'accountDataEq':
      return `Bytes ${pc.offset}..${pc.offset + pc.expected.length} of ${acct} must equal ${code(`0x${hexEncode(pc.expected).slice(0, 32)}${pc.expected.length > 16 ? '…' : ''}`)} after the run.`;
  }
}

// --- main ----------------------------------------------------------------------------------------------

function normalize(input: ExplainInput): ExplainOptions {
  if (input instanceof Uint8Array || typeof input === 'string') return { bytes: input };
  if ('meta' in input && 'nodes' in input) return { graph: input };
  return input;
}

function emptyReport(title: string, error: string): NaturalLanguageReport {
  return {
    title,
    ok: false,
    error,
    executiveSummary: `Cannot explain this template: ${error}`,
    signers: [],
    pinnedPrograms: [],
    unpinnedPrograms: [],
    payloadBytes: 0,
    executionMode: 'inline',
    executionModeLabel: '—',
    immutable: false,
    mutability: 'unknown',
    preChecks: 0,
    postChecks: 0,
    capFlagsHex: hex8(0),
    payloadHashHex: '',
    calleeSetHashHex: '',
    scorecard: [],
    squads: { status: 'UNSAFE', requiredCapFlags: 0, requiredCapFlagsHex: hex8(0), payloadHashHex: '', reasons: [error] },
    warnings: [],
    walkthrough: [],
    accounts: [],
    postConditions: [],
    counts: { critical: 0, high: 0, medium: 0, info: 0 },
  };
}

/** Explains a `StudioGraph` or raw `BVM2` bytes as a structured natural-language signing report. */
export function explainTemplate(input: ExplainInput): NaturalLanguageReport {
  const opts = normalize(input);
  const title = opts.title ?? opts.graph?.meta.name ?? 'Pasted BVM2 Template';
  let bytes: Uint8Array | undefined;
  let compile: CompileResult | undefined;
  let naming: Partial<CompileNaming> | undefined = opts.naming;
  let nodePcMap = opts.nodePcMap;
  let templateFlags = opts.templateFlags;
  let postConditions = opts.postConditions;
  let trailerBytes: Uint8Array | undefined;
  let header = opts.header;

  if (opts.graph) {
    compile = opts.compile ?? compileGraphToBvm2(opts.graph);
    if (!compile.bytes || !compile.ok) {
      const first = compile.errors[0]?.message ?? 'compilation failed';
      const r = emptyReport(title, first);
      r.warnings = compile.errors.map((e, i) => ({ id: `compile-${i}`, severity: 'HIGH' as Severity, title: 'Compile error', detail: e.message, remediation: 'Fix the highlighted block.', nodeIds: e.nodeId ? [e.nodeId] : undefined }));
      r.mutability = opts.graph.meta.immutable ? 'immutable' : 'closable';
      r.immutable = opts.graph.meta.immutable;
      r.counts.high = r.warnings.length;
      return r;
    }
    bytes = compile.bytes;
    naming = { ...compile.naming, ...naming };
    nodePcMap = nodePcMap ?? compile.nodePcMap;
    templateFlags = templateFlags ?? compile.templateFlags;
    postConditions = postConditions ?? compile.postConditions;
    trailerBytes = compile.trailerBytes;
  } else if (opts.bytes !== undefined) {
    const raw = typeof opts.bytes === 'string' ? parseBytesText(opts.bytes) : { bytes: opts.bytes, encoding: 'hex' as const };
    if (raw.encoding === 'invalid' || raw.encoding === 'empty') return emptyReport(title, raw.error ?? 'no bytes supplied');
    const det = detectTemplatePayload(raw.bytes);
    bytes = det.program;
    header = header ?? det.header;
  }
  if (!bytes) return emptyReport(title, 'no template supplied');
  if (header && templateFlags === undefined) templateFlags = header.flags & TEMPLATE_FLAG_IMMUTABLE;
  // Bare bytecode carries no CreateTemplate flags: never fabricate CAP_IMMUTABLE.
  const mutability: Mutability = templateFlags === undefined ? 'unknown' : (templateFlags & TEMPLATE_FLAG_IMMUTABLE) !== 0 ? 'immutable' : 'closable';
  if (opts.trailer !== undefined && !postConditions) {
    const t = typeof opts.trailer === 'string' ? parseBytesText(opts.trailer).bytes : opts.trailer;
    if (t.length > 0) {
      try {
        postConditions = decodePostConditionTrailer(t);
        trailerBytes = t;
      } catch {
        // ignore malformed trailer in explanation
      }
    }
  }
  if (postConditions && postConditions.length > 0 && !trailerBytes) {
    try {
      trailerBytes = encodePostConditionTrailer(postConditions);
    } catch {
      // ignore
    }
  }

  const verify = compile?.verify ?? verifyProgram(bytes, { templateFlags: templateFlags ?? 0 });
  if (!verify.ok || !verify.parsed) {
    const r = emptyReport(title, verify.error?.message ?? 'bytecode failed verification');
    r.payloadBytes = bytes.length;
    r.warnings = [{ id: 'verify', severity: 'CRITICAL', title: 'Fails BVM2 verification', detail: `Ballista rejects this payload (${verify.error?.name ?? 'error'}${verify.error?.pc !== undefined ? ` at pc ${verify.error.pc}` : ''}). It cannot be created or run.`, remediation: 'Recompile from source.', pcs: verify.error?.pc !== undefined ? [verify.error.pc] : undefined }];
    r.counts.critical = 1;
    return r;
  }
  const p = verify.parsed;
  const manifest = opts.manifest ?? verify.manifest!;
  const facts = p.accounts.map((_, i) => accountFacts(p, i));
  const suggested = suggestAccountNames(p);
  const acctNames = naming?.fixedAccounts && naming.rowAccounts && naming.fixedAccounts.length + naming.rowAccounts.length === p.accounts.length ? [...naming.fixedAccounts, ...naming.rowAccounts] : suggested;
  const inputNames = naming?.fixedInputs && naming.rowInputs && naming.fixedInputs.length + naming.rowInputs.length === p.inputs.length ? [...naming.fixedInputs, ...naming.rowInputs] : suggestInputNames(p);
  const groupNames = naming?.groups?.length === p.header.accountGroupCount ? naming.groups : Array.from({ length: p.header.accountGroupCount }, (_, i) => `group${i}`);
  const pcNodes = new Map<number, string[]>();
  for (const [node, pcs] of Object.entries(nodePcMap ?? {})) for (const pc of pcs) pcNodes.set(pc, [...(pcNodes.get(pc) ?? []), node]);
  const varNames = new Map<string, string>();
  if (opts.graph) {
    for (const [nodeId, pcs] of Object.entries(nodePcMap ?? {})) {
      const n = opts.graph.nodes.find((x) => x.id === nodeId);
      if (n?.kind === 'let' && n.config.name) for (const pc of pcs) varNames.set(`pc:${pc}`, n.config.name);
    }
  }
  const ctx: Ctx = {
    p,
    verify,
    manifest,
    acctNames,
    inputNames,
    groupNames,
    facts,
    pcNodes,
    pcLabels: naming?.pcLabels ?? {},
    graph: opts.graph,
    cpiInstructionNames: (naming?.cpis ?? []).map((c) => c.instruction),
    vars: analyzeVariables(p),
    varNames,
    postConditions: postConditions ?? [],
    trailerBytes,
    mutability,
  };
  return buildReport(ctx, title);
}

function buildReport(ctx: Ctx, title: string): NaturalLanguageReport {
  const { p, manifest, verify } = ctx;
  const m = manifest!;
  const f = verify.findings;
  const caps = m.capFlags;
  const has = (bit: number) => (caps & bit) !== 0;
  const hasTrailer = ctx.postConditions.length > 0;
  const payloadHashHex = hexEncode(sha256(p.bytes));
  const mode = executionMode(p.bytes.length);

  // Accounts.
  const accounts: AccountExplanation[] = ctx.facts.map((fa, i) => ({
    slot: fa.slot,
    name: ctx.acctNames[i] ?? fa.slot,
    role: describeAccountRole(fa, ctx.acctNames[i]),
    flags: accountFlagLabels(fa.flags),
    pins: accountPinLabels(fa),
    knownAs: knownProgram(fa.address)?.name ?? fa.layout?.name,
  }));
  const signerIdx = ctx.facts.map((fa, i) => ((fa.flags & ACCOUNT_SIGNER) !== 0 ? i : -1)).filter((i) => i >= 0);
  const signers = signerIdx.map((i) => ctx.acctNames[i]!);

  // Programs.
  const pinnedPrograms: { name: string; address: string }[] = [];
  const unpinnedPrograms: string[] = [];
  for (const c of p.cpis) {
    const pl = programLabel(ctx, c.programAccount);
    if (pl.pinned && pl.address) {
      if (!pinnedPrograms.some((x) => x.address === pl.address)) pinnedPrograms.push({ name: pl.name, address: pl.address });
    } else {
      const n = acctName(ctx, c.programAccount);
      if (!unpinnedPrograms.includes(n)) unpinnedPrograms.push(n);
    }
  }

  // --- warnings ---
  const warnings: RiskWarning[] = [];
  const warn = (w: Omit<RiskWarning, 'nodeIds'> & { pcs?: number[]; nodeIds?: string[] }) => {
    const nodeIds = w.nodeIds ?? (w.pcs ? nodesFor(ctx, w.pcs) : undefined);
    warnings.push({ ...w, nodeIds: nodeIds && nodeIds.length > 0 ? nodeIds : undefined });
  };
  if (!has(CAP_ALL_PROGRAMS_PINNED)) {
    warn({
      id: 'unpinned-cpi',
      severity: 'CRITICAL',
      title: 'Unpinned program',
      detail: `${list(unpinnedPrograms.map(code)) || 'A called program'} has no address pin, so whoever builds the transaction chooses the code that runs — and it receives the forwarded accounts and signer.`,
      remediation: 'Pin every called program with an `address` constraint.',
      pcs: [...f.unpinnedCpiPcs, ...f.unpinnedPdaPcs],
    });
  }
  if (f.clockTaintedPcs.length > 0) {
    warn({
      id: 'clock-branch',
      severity: 'CRITICAL',
      title: 'Clock-dependent branch',
      detail: `${plural(f.clockTaintedPcs.length, 'branch')} depend${f.clockTaintedPcs.length === 1 ? 's' : ''} on the clock. Simulation can take one path and the chain another, moments later.`,
      remediation: 'Use the clock only inside Require (deadlines, freshness), never to choose a path.',
      pcs: f.clockTaintedPcs,
    });
  }
  if (f.unscannedInvokePcs.length > 0) {
    warn({
      id: 'unscanned-group',
      severity: 'CRITICAL',
      title: 'Unscanned account group',
      detail: 'A caller-sized account group reaches a call alongside your signer with no guard. The builder can add your own token accounts as writable members, and the callee can move them.',
      remediation: 'Add a Guard Signer Group block for that group and signer before the call.',
      pcs: f.unscannedInvokePcs,
    });
  }
  if (f.allowSignerWritableInvokePcs.length > 0) {
    // The group is still guarded (token accounts and mints are scanned); only the signer's own SOL
    // account may be writable. That is informational, not a downgrade.
    warn({
      id: 'signer-writable-group',
      severity: 'INFO',
      title: 'Route group allows the signer’s SOL account',
      detail: 'Route group scans all signer token accounts and mints; signer SOL account may appear writable for fees/WSOL — add PC_SOL_MAX_DEBIT to cap SOL spend.',
      remediation: 'Optional: attach a PC_SOL_MAX_DEBIT post-condition on the signer to cap SOL spend.',
      pcs: f.allowSignerWritableInvokePcs,
    });
  }
  if (!has(CAP_NO_SELF_REENTRY)) {
    warn({
      id: 'self-reentry',
      severity: 'CRITICAL',
      title: f.selfCpiPcs.length > 0 ? 'Calls Ballista itself' : 'Possible self-reentry',
      detail: f.selfCpiPcs.length > 0 ? 'A call re-enters Ballista and runs another template with the forwarded signer.' : 'An unpinned program could be Ballista itself, running another template with your signer.',
      remediation: 'Pin called programs; require CAP_NO_SELF_REENTRY in RunChecked.',
      pcs: f.selfCpiPcs.length > 0 ? f.selfCpiPcs : f.unpinnedCpiPcs,
    });
  }
  if (f.unpinnedReadPcs.length > 0) {
    const names = [...new Set(f.unpinnedReadPcs.map((pc) => acctName(ctx, unpackB4(p.code[pc]!)[3])))];
    warn({
      id: 'unpinned-read',
      severity: 'HIGH',
      title: 'Unpinned account read',
      detail: `Data read from ${list(names.map(code))} is trusted, but the account has no address, owner or discriminator pin. Anyone can supply fake data.`,
      remediation: 'Pin the account by owner and discriminator, or by address.',
      pcs: f.unpinnedReadPcs,
    });
  }
  const ownerOnlyReads = f.undiscriminatedReadPcs.filter((pc) => !f.unpinnedReadPcs.includes(pc));
  const confusable = ownerOnlyReads.filter((pc) => {
    const fa = ctx.facts[acctIndex(ctx, unpackB4(p.code[pc]!)[3])];
    const isToken = !!fa && fa.owners.length > 0 && fa.owners.every((o) => o === TOKEN_PROGRAM_ADDRESS || o === TOKEN_2022_PROGRAM_ADDRESS) && fa.minDataLen >= 82;
    return !isToken;
  });
  if (confusable.length > 0) {
    warn({
      id: 'type-confusion',
      severity: 'MEDIUM',
      title: 'Read pinned by owner only',
      detail: 'Another account type owned by the same program could be substituted.',
      remediation: 'Add the 8-byte Anchor discriminator pin.',
      pcs: confusable,
    });
  }
  if (ctx.mutability === 'closable') {
    warn({
      id: 'mutable',
      severity: 'MEDIUM',
      title: 'Closable template',
      detail: 'The creator can close it and publish different code at the same address. Saved approvals would then run the new code.',
      remediation: 'Create it immutable, or run it via RunChecked with the payload hash and CAP_IMMUTABLE.',
    });
  }
  // A "clean" template: every callee pinned, every read pinned, no clock-driven path and every
  // forwarded group guarded. Post-conditions are then an optional extra, not a missing control.
  const clean = has(CAP_ALL_PROGRAMS_PINNED) && f.unpinnedReadPcs.length === 0 && f.unscannedInvokePcs.length === 0 && f.clockTaintedPcs.length === 0;
  if (!has(CAP_NO_DYNAMIC_WRITABLE) && !hasTrailer) {
    warn(
      clean
        ? {
            id: 'dynamic-writable',
            severity: 'INFO',
            title: 'Caller-chosen writable accounts (guarded)',
            detail: 'Some writable accounts are chosen at run time. Every forwarded group is guarded, so none can be a token account or mint the signer owns, delegates or can close.',
            remediation: LIGHTHOUSE_OPTIONAL,
            pcs: f.groupForwardPcs,
          }
        : {
            id: 'dynamic-writable',
            severity: 'MEDIUM',
            title: 'Caller-chosen writable accounts, no post-conditions',
            detail: 'Some writable accounts are chosen at run time alongside unpinned reads or callees. Nothing bounds how their balances change.',
            remediation: 'Attach post-conditions (token max debit / min delta, authority unchanged).',
            pcs: f.groupForwardPcs,
          },
    );
  }
  if (has(CAP_DELEGATES_SIGNER_TO_CPI) && !hasTrailer) {
    const to = list(pinnedPrograms.map((x) => x.name)) || 'another program';
    warn(
      clean
        ? {
            id: 'signer-delegation',
            severity: 'INFO',
            title: 'Signer passed to a pinned call',
            detail: `${list(signers.map(code))} signs a call to ${to}. Normal for transfers and swaps: the callee is pinned and every forwarded group is guarded.`,
            remediation: LIGHTHOUSE_OPTIONAL,
            pcs: f.signerDelegationPcs,
          }
        : {
            id: 'signer-delegation',
            severity: 'MEDIUM',
            title: 'Signer passed to a call, no post-conditions',
            detail: `${list(signers.map(code))} signs a call to ${to}. With unpinned reads or callees, nothing else bounds the outcome.`,
            remediation: 'Add post-conditions, e.g. token max debit on the source and min delta on the destination.',
            pcs: f.signerDelegationPcs,
          },
    );
  }
  if (has(CAP_USES_INTROSPECTION)) {
    warn({ id: 'introspection', severity: 'INFO', title: 'Reads other instructions', detail: 'Behavior depends on what else is in the transaction (e.g. an Ed25519 signature check).', remediation: 'Review the whole transaction.' });
  }
  if (!has(CAP_NO_CLOCK) && f.clockTaintedPcs.length === 0) {
    warn({ id: 'clock', severity: 'INFO', title: 'Time-dependent checks', detail: 'The clock only appears in requirements: it can make the run fail, not change what it does.', remediation: 'Submit promptly after simulating.', pcs: f.clockPcs });
  }
  if (mode.mode === 'chunked') warn({ id: 'size', severity: 'INFO', title: 'Needs a chunked upload', detail: `${p.bytes.length} B exceeds one CreateTemplate transaction.`, remediation: 'Upload with BeginTemplate → WriteTemplateChunk → FinalizeTemplate.' });
  const order: Severity[] = ['CRITICAL', 'HIGH', 'MEDIUM', 'INFO'];
  warnings.sort((a, b) => order.indexOf(a.severity) - order.indexOf(b.severity));
  const counts = {
    critical: warnings.filter((w) => w.severity === 'CRITICAL').length,
    high: warnings.filter((w) => w.severity === 'HIGH').length,
    medium: warnings.filter((w) => w.severity === 'MEDIUM').length,
    info: warnings.filter((w) => w.severity === 'INFO').length,
  };

  // --- Squads readiness ---
  // Recommend pinning every guarantee the template actually has; for bare bytecode also demand
  // CAP_IMMUTABLE so RunChecked enforces what the bytes cannot show.
  const requiredCapFlags = ((caps & CAP_SAFETY_MASK) | (ctx.mutability === 'unknown' ? CAP_IMMUTABLE : 0)) >>> 0;
  const squadsReasons: string[] = [];
  let squadsStatus = 'READY' as SquadsReadiness['status'];
  const caution = (reason: string) => {
    if (squadsStatus === 'READY') squadsStatus = 'CAUTION';
    squadsReasons.push(reason);
  };
  if (counts.critical > 0) {
    squadsStatus = 'UNSAFE';
    squadsReasons.push(`${plural(counts.critical, 'critical issue')}. Do not route through a multisig.`);
  }
  if (ctx.mutability === 'closable') caution('Closable: pin expectedPayloadHash in RunChecked or recreate it immutable.');
  if (ctx.mutability === 'unknown') caution('Bare bytecode — verify CAP_IMMUTABLE on-chain via RunChecked.');
  if (counts.high > 0) caution('Unpinned account reads.');
  if (!has(CAP_STRICT_READONLY_COMPLETE)) caution('Some read-only accounts are not strict read-only.');
  if (confusable.length > 0) caution('A non-token read is pinned by owner only: add the 8-byte discriminator.');
  if (squadsStatus === 'READY') {
    squadsReasons.unshift(`Run via RunChecked with requiredCapFlags ${hex8(requiredCapFlags)} and the payload hash.`);
    // Post-conditions never gate readiness of a clean template; they are an optional extra floor.
    if (!hasTrailer && (has(CAP_DELEGATES_SIGNER_TO_CPI) || !has(CAP_NO_DYNAMIC_WRITABLE))) squadsReasons.push(LIGHTHOUSE_OPTIONAL);
  }
  const squadsFinal = squadsStatus as SquadsReadiness['status'];
  const squads: SquadsReadiness = { status: squadsFinal, requiredCapFlags, requiredCapFlagsHex: hex8(requiredCapFlags), payloadHashHex, reasons: squadsReasons };

  // --- scorecard ---
  const readPcs = Object.keys(f.instructionCu).map(Number).filter((pc) => (p.code[pc]! & 0xff) === OP_READ_ACCOUNT);
  const writableCount = ctx.facts.filter((fa) => (fa.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0).length;
  const nonWritable = ctx.facts.filter((fa) => (fa.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) === 0);
  const sroCount = nonWritable.filter((fa) => (fa.flags & ACCOUNT_STRICT_READONLY) !== 0).length;
  const looseGuard = f.allowSignerWritableInvokePcs.length > 0 && f.unscannedInvokePcs.length === 0;
  const scorecard: ScoreCard[] = [
    {
      id: 'immutability',
      title: 'Immutability',
      status: ctx.mutability === 'immutable' ? 'pass' : ctx.mutability === 'closable' ? 'warn' : 'info',
      value: ctx.mutability === 'immutable' ? 'Immutable' : ctx.mutability === 'closable' ? 'Closable' : 'Unknown (bare bytecode)',
      detail: ctx.mutability === 'immutable' ? 'Code at this address never changes.' : ctx.mutability === 'closable' ? 'The creator can close and replace it.' : 'Set by CreateTemplate flags; check CAP_IMMUTABLE on-chain.',
    },
    {
      id: 'program-pinning',
      title: 'Program pinning',
      status: p.cpis.length === 0 ? 'pass' : has(CAP_ALL_PROGRAMS_PINNED) ? 'pass' : 'fail',
      value: p.cpis.length === 0 ? 'No calls' : unpinnedPrograms.length ? `${unpinnedPrograms.length} unpinned` : `${pinnedPrograms.length} pinned`,
      detail: p.cpis.length === 0 ? 'Calls no other program.' : unpinnedPrograms.length ? `Caller picks ${list(unpinnedPrograms.map(code))}.` : `Calls only ${list(pinnedPrograms.map((x) => x.name))}.`,
      nodeIds: nodesFor(ctx, f.unpinnedCpiPcs),
    },
    {
      id: 'read-pinning',
      title: 'Account reads',
      status: readPcs.length === 0 ? 'pass' : !has(CAP_ALL_READS_PINNED) ? 'fail' : has(CAP_ALL_READS_DISCRIMINATED) ? 'pass' : confusable.length > 0 ? 'warn' : 'info',
      value: readPcs.length === 0 ? 'None' : `${readPcs.length - f.unpinnedReadPcs.length}/${readPcs.length} pinned · ${readPcs.length - f.undiscriminatedReadPcs.length}/${readPcs.length} discriminated`,
      detail: readPcs.length === 0 ? 'Reads no account data.' : has(CAP_ALL_READS_DISCRIMINATED) ? 'Every read is address-pinned or discriminated.' : has(CAP_ALL_READS_PINNED) ? 'All pinned; token accounts are typed by owner and length.' : 'Some reads trust unconstrained accounts.',
      nodeIds: nodesFor(ctx, f.unpinnedReadPcs),
    },
    {
      id: 'clock',
      title: 'Clock',
      status: has(CAP_NO_CLOCK) ? 'pass' : has(CAP_NO_CLOCK_BRANCH) ? 'info' : 'fail',
      value: has(CAP_NO_CLOCK) ? 'Not used' : has(CAP_NO_CLOCK_BRANCH) ? 'Checks only' : 'Drives a branch',
      detail: has(CAP_NO_CLOCK) ? 'Behavior cannot depend on time.' : has(CAP_NO_CLOCK_BRANCH) ? 'Time can fail a requirement, not change the path.' : 'The path depends on time.',
      nodeIds: nodesFor(ctx, f.clockTaintedPcs),
    },
    {
      id: 'anti-drain',
      title: 'Account-group guard',
      status: p.header.accountGroupCount === 0 || has(CAP_NO_UNSCANNED_GROUPS) || looseGuard ? 'pass' : 'fail',
      value: p.header.accountGroupCount === 0 ? 'No groups' : has(CAP_NO_UNSCANNED_GROUPS) ? 'Scanned' : looseGuard ? 'Scanned (SOL fee-payer allowed)' : 'Unscanned',
      detail: p.header.accountGroupCount === 0 ? 'No caller-sized account groups.' : has(CAP_NO_UNSCANNED_GROUPS) ? 'Groups cannot carry the signer’s writable accounts.' : looseGuard ? 'Every signer token account and mint is scanned; only the signer’s SOL account may be writable (fees, WSOL).' : 'A group reaches a call next to the signer unguarded.',
      nodeIds: nodesFor(ctx, f.unscannedInvokePcs.length ? f.unscannedInvokePcs : looseGuard ? f.allowSignerWritableInvokePcs : f.guardPcs),
    },
    {
      id: 'delegation',
      title: 'Signer delegation',
      status: has(CAP_DELEGATES_SIGNER_TO_CPI) ? (hasTrailer ? 'pass' : 'info') : 'pass',
      value: has(CAP_DELEGATES_SIGNER_TO_CPI) ? list(signers.map(code)) : 'None',
      detail: has(CAP_DELEGATES_SIGNER_TO_CPI) ? `Signs ${plural(f.signerDelegationPcs.length, 'call')}${hasTrailer ? ', bounded by post-conditions' : ''}.` : 'No call receives a signer.',
      nodeIds: nodesFor(ctx, f.signerDelegationPcs),
    },
    {
      id: 'strict-readonly',
      title: 'Strict read-only',
      status: has(CAP_STRICT_READONLY_COMPLETE) ? 'pass' : 'warn',
      value: `${sroCount}/${nonWritable.length}`,
      detail: has(CAP_STRICT_READONLY_COMPLETE) ? 'No call can write a read-only account.' : 'Some read-only accounts could be written through an alias.',
    },
    {
      id: 'self-reentry',
      title: 'Self-reentry',
      status: has(CAP_NO_SELF_REENTRY) ? 'pass' : 'fail',
      value: has(CAP_NO_SELF_REENTRY) ? 'Safe' : 'At risk',
      detail: has(CAP_NO_SELF_REENTRY) ? 'Cannot call back into Ballista.' : 'A call may re-enter Ballista.',
    },
    {
      id: 'squads',
      title: 'Squads v4',
      status: squadsFinal === 'READY' ? 'pass' : squadsFinal === 'CAUTION' ? 'warn' : 'fail',
      value: squadsFinal,
      detail: `requiredCapFlags ${hex8(requiredCapFlags)}`,
    },
    {
      id: 'cu',
      title: 'Worst-case VM CU',
      status: m.worstCaseVmCu <= 200_000 ? 'pass' : 'warn',
      value: `${fmtInt(m.worstCaseVmCu)} / ${fmtInt(MAX_WORST_CASE_VM_CU)} CU`,
      detail: 'Static bound; excludes the callees’ own compute.',
      meter: m.worstCaseVmCu / MAX_WORST_CASE_VM_CU,
    },
    {
      id: 'cpis',
      title: 'Max calls',
      status: 'info',
      value: `${m.maxExpandedCpis} / ${MAX_EXPANDED_CPIS}`,
      detail: `Widest call: ${m.maxCpiAccounts} accounts, ${m.maxCpiDataLen} B data.`,
      meter: m.maxExpandedCpis / MAX_EXPANDED_CPIS,
    },
    {
      id: 'slots',
      title: 'Signer / writable slots',
      status: 'info',
      value: `${m.maxSignerSlots} · ${m.maxWritableSlots}`,
      detail:
        p.header.batchStride === 0
          ? `${plural(writableCount, 'declared writable slot')} across fixed accounts (no batch rows).`
          : `${plural(writableCount, 'declared writable slot')}; row slots repeat for up to ${p.header.batchMaxIterations} batch iteration${p.header.batchMaxIterations === 1 ? '' : 's'}.`,
    },
    {
      id: 'size',
      title: 'Execution mode',
      status: mode.mode === 'too-large' ? 'fail' : 'info',
      value: `${fmtInt(p.bytes.length)} B · ${mode.mode === 'inline' ? 'RunInline' : mode.mode === 'single-tx' ? '1-tx create' : mode.mode === 'chunked' ? 'Chunked' : 'Too large'}`,
      detail: mode.label,
      meter: Math.min(1, p.bytes.length / SINGLE_TX_CREATE_BYTES),
    },
  ];

  // --- walkthrough ---
  const walker = new Walker(ctx);
  const setup: WalkthroughStep[] = accounts.map((a) => ({
    number: '',
    kind: 'setup',
    text: `${code(a.name)} (${a.slot}) — ${a.role}${a.flags.length ? `; ${a.flags.join(', ')}` : ''}${a.pins.length ? `; pinned: ${a.pins.join(', ')}` : '; no pins'}.`,
  }));
  const inputSteps: WalkthroughStep[] = p.inputs.map((inp, i) => ({
    number: '',
    kind: 'input',
    text: `${code(ctx.inputNames[i] ?? `i${i}`)}: ${INPUT_TYPE_NAMES[inp.inputType] ?? '?'}${inp.inputType === 10 ? ` (≤ ${inp.maxLen} B)` : ''}${i < p.header.fixedInputCount ? '' : ', per row'}.`,
  }));
  for (let g = 0; g < p.header.accountGroupCount; g += 1) inputSteps.push({ number: '', kind: 'input', text: `Account group ${code(ctx.groupNames[g] ?? `g${g}`)}: a caller-sized list of extra accounts.` });
  const body: WalkthroughStep[] = [];
  walker.walk(0, p.instructions.length, body, false);
  const walkthrough: WalkthroughStep[] = [
    { number: '', kind: 'setup', text: `Accounts: ${p.header.fixedAccountCount} fixed${p.header.batchStride ? `, ${p.header.batchStride} per row` : ''}.`, children: setup },
  ];
  if (inputSteps.length > 0) walkthrough.push({ number: '', kind: 'input', text: 'Inputs (chosen by the caller):', children: inputSteps });
  walkthrough.push(...body);
  if (hasTrailer) {
    walkthrough.push({
      number: '',
      kind: 'trailer',
      text: `Post-conditions, checked after the run (any failure reverts):`,
      children: ctx.postConditions.map((pc) => ({ number: '', kind: 'trailer' as const, text: explainPostCondition(pc, runtimeAccountName(ctx, pc.account)) })),
    });
  }
  if ((p.header.flags & 1) !== 0) walkthrough.push({ number: '', kind: 'output', text: 'Emit the 48-byte `BEV2` run event.' });
  numberSteps(walkthrough);

  // --- post-condition explanations ---
  const postConditions: PostConditionExplanation[] = ctx.postConditions.map((pc, i) => ({
    index: i,
    kind: pc.kind,
    wireKind: PC_KIND_NAMES[{ solMinDelta: 1, solMaxDebit: 2, tokenMinDelta: 3, tokenMaxDebit: 4, tokenAuthorityUnchanged: 5, accountOwnerIs: 6, accountDataEq: 7 }[pc.kind]] ?? pc.kind,
    account: runtimeAccountName(ctx, pc.account),
    text: explainPostCondition(pc, runtimeAccountName(ctx, pc.account)),
    recordBytes: postConditionRecordSize(pc),
  }));

  // --- executive summary ---
  const firstInvoke = p.instructions.find((i) => i.op === OP_INVOKE)?.pc;
  const requirePcs = p.instructions.filter((i) => i.op === OP_REQUIRE).map((i) => i.pc);
  const preChecks = firstInvoke === undefined ? requirePcs.length : requirePcs.filter((pc) => pc < firstInvoke).length;
  const postChecks = requirePcs.length - preChecks;
  const callees = [...pinnedPrograms.map((x) => x.name), ...unpinnedPrograms.map((n) => `an unpinned program (${code(n)})`)];
  const calls = list(callees);
  let checks: string;
  if (p.cpis.length === 0) checks = `It enforces ${plural(requirePcs.length, 'check')} and calls no other program.`;
  else if (requirePcs.length === 0) checks = `It calls ${calls}${p.instructions.some((i) => i.op === OP_IF) ? ' conditionally' : ''}, with no require checks.`;
  else if (postChecks === 0) checks = `It checks ${plural(preChecks, 'condition')} before calling ${calls}.`;
  else if (preChecks === 0) checks = `It calls ${calls}, then checks ${plural(postChecks, 'condition')}.`;
  else checks = `It checks ${preChecks} condition${preChecks === 1 ? '' : 's'} before and ${postChecks} after calling ${calls}.`;
  const who = signers.length > 0 ? `${list(signers.map(code))} sign${signers.length === 1 ? 's' : ''}` : 'No signer';
  const first =
    ctx.mutability === 'unknown'
      ? `${who}. Mutability is not encoded in bare bytecode (depends on CreateTemplate flags).`
      : `${who} this ${ctx.mutability === 'immutable' ? 'immutable' : '**closable**'} template${p.header.batchStride > 0 ? `, up to ${p.header.batchMaxIterations} batch rows` : ''}.`;
  const sizeText = `${fmtInt(p.bytes.length)} B (${mode.mode === 'inline' ? 'RunInline' : mode.mode === 'single-tx' ? 'one-transaction create' : mode.mode === 'chunked' ? 'chunked upload' : 'too large'}), at most ${fmtInt(m.worstCaseVmCu)} CU.`;
  const trailerText = hasTrailer ? ` ${plural(ctx.postConditions.length, 'post-condition')} attached (${ctx.trailerBytes?.length ?? 0} B).` : '';
  const verdict = counts.critical > 0 ? ` **${plural(counts.critical, 'critical issue')} — do not sign.**` : '';
  const executiveSummary = `${first} ${checks} ${sizeText}${trailerText}${verdict}`;

  return {
    title,
    ok: true,
    executiveSummary,
    signers,
    pinnedPrograms,
    unpinnedPrograms,
    payloadBytes: p.bytes.length,
    executionMode: mode.mode,
    executionModeLabel: mode.label,
    immutable: ctx.mutability === 'immutable',
    mutability: ctx.mutability,
    preChecks,
    postChecks,
    manifest: m,
    capFlagsHex: hex8(caps),
    payloadHashHex,
    calleeSetHashHex: hexEncode(m.calleeSetHash),
    scorecard,
    squads,
    warnings,
    walkthrough,
    accounts,
    postConditions,
    trailerBytes: ctx.trailerBytes?.length,
    trailerHex: ctx.trailerBytes ? hexEncode(ctx.trailerBytes) : undefined,
    counts,
  };
}

/** Renders a report as GitHub-flavored Markdown. */
export function formatReportMarkdown(r: NaturalLanguageReport): string {
  const lines: string[] = [`# ${r.title}`, ''];
  if (!r.ok) {
    lines.push(`> **Cannot explain:** ${r.error ?? 'unknown error'}`, '');
  }
  lines.push('## Executive Summary', '', r.executiveSummary, '');
  if (r.ok) {
    lines.push(`- Payload: **${r.payloadBytes} B** — ${r.executionModeLabel}`, `- Capability flags: \`${r.capFlagsHex}\``, `- Payload hash: \`${r.payloadHashHex}\``, `- Callee set hash: \`${r.calleeSetHashHex}\``, '');
    lines.push('## Trust & Capability Scorecard', '', '| Check | Status | Value | Detail |', '|---|---|---|---|');
    for (const c of r.scorecard) lines.push(`| ${c.title} | ${c.status.toUpperCase()} | ${c.value} | ${c.detail.replace(/\|/g, '\\|')} |`);
    lines.push('', `### Squads v4 Readiness: ${r.squads.status}`, '', `- RunChecked \`requiredCapFlags\`: \`${r.squads.requiredCapFlagsHex}\``, `- \`expectedPayloadHash\`: \`${r.squads.payloadHashHex}\``, ...r.squads.reasons.map((x) => `- ${x}`), '');
  }
  lines.push('## Red-Flag Warnings', '');
  if (r.warnings.length === 0) lines.push('_No warnings._', '');
  for (const w of r.warnings) lines.push(`- **[${w.severity}] ${w.title}** — ${w.detail}`, `  - _Fix:_ ${w.remediation}`);
  lines.push('', '## Execution Walkthrough', '');
  const walk = (steps: typeof r.walkthrough, depth: number) => {
    for (const s of steps) {
      lines.push(`${'  '.repeat(depth)}${s.number}. ${s.severity ? `[${s.severity}] ` : ''}${s.text}`);
      if (s.children) walk(s.children, depth + 1);
    }
  };
  walk(r.walkthrough, 0);
  if (r.postConditions.length > 0) {
    lines.push('', `## Lighthouse Post-Condition Trailer (${r.trailerBytes ?? 0} B)`, '');
    for (const pc of r.postConditions) lines.push(`${pc.index + 1}. \`${pc.wireKind}\` on \`${pc.account}\` — ${pc.text}`);
  }
  return `${lines.join('\n')}\n`;
}

