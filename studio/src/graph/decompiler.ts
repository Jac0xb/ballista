/**
 * `decompileBvm2ToGraph` — reconstructs an editable, auto-laid-out `StudioGraph` from any valid
 * `BVM2` bytecode (optionally wrapped in a 128-byte `TemplateAccountHeader`, plus an optional
 * post-condition trailer).
 *
 * Two passes over the structured code:
 * 1. **Variable analysis** — a register written inside a loop/branch while an outer value of the
 *    same type is still live (loop-carried `r < carry_limit`, or read after the branch joins) is a
 *    *variable*: its outer definition becomes a `Variable` block and the inner writes `Assign` blocks.
 * 2. **Graph construction** — every instruction becomes a block; stateful reads (account data,
 *    lamports, return data) and anything depending on a variable are placed in the control chain so
 *    they evaluate at exactly the original point, while pure values float next to their consumers.
 */

import {
  BANK_BYTES,
  BANK_PK,
  BANK_W128,
  BANK_W64,
  type Bank,
  CLOCK_NAMES,
  CONST_BOOL,
  CONST_BYTES,
  CONST_I128,
  CONST_I64,
  CONST_PUBKEY,
  CONST_U128,
  CONST_U64,
  DATA_KIND_NAMES,
  DATA_LITERAL,
  DUTCH_FLAG_EXPLICIT_READY_SLOT,
  EQ_FIXED_FLAG_BYTES,
  EQ_FIXED_FLAG_NE,
  GUARD_FLAG_ALLOW_SIGNER_WRITABLE,
  GUARD_FLAG_REQUIRE_SORTED_UNIQUE,
  INPUT_TYPE_NAMES,
  ITERATION_ACCOUNT_BIT,
  MERKLE_FLAG_POSITIONAL,
  META_GRANT_OWNER,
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
  POW10_FLAG_U64,
  PROGRAM_FLAG_EMIT_EVENT,
  READ_BYTES,
  READ_FLAG_DYN_LEN,
  READ_FLAG_DYN_OFFSET,
  READ_KIND_MASK,
  READ_KIND_NAMES,
  type ReadTypeName,
  type RegType,
  regTypeBank,
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  TEMPLATE_FLAG_IMMUTABLE,
} from '../bvm2/constants.js';
import { encodeBase58, hexEncode } from '../bvm2/crypto.js';
import { instructionOperands, regKey } from '../bvm2/operands.js';
import { decodePostConditionTrailer, type PostCondition } from '../bvm2/trailer.js';
import { detectTemplatePayload, type ParsedInstruction, type ParsedProgram, parseProgram, type TemplateAccountHeader, unpackB4, unpackR3 } from '../bvm2/wire.js';
import { accountFacts, describeAccountRole, suggestAccountNames, suggestInputNames } from '../nl/naming.js';
import { fieldAt, identifyInstruction, knownProgram } from '../nl/registry.js';
import { GraphBuilder, type PartSpec } from './builder.js';
import type { AccountMetaField, CompareOp, CpiAccountConfig, GrantMetaField, MathOp, NodeConfig, StudioGraph, ValueType } from './types.js';

export interface DecompileOptions {
  header?: TemplateAccountHeader;
  trailer?: Uint8Array;
  postConditions?: PostCondition[];
  name?: string;
  id?: string;
  description?: string;
  /** Used when no header is supplied (defaults to `true`). */
  immutable?: boolean;
  /** Optional human names (e.g. from a compile result) overriding the heuristics. */
  accountNames?: string[];
  inputNames?: string[];
  groupNames?: string[];
}

interface RegInfo {
  node: string;
  depth: number;
  loop: number;
  type: RegType;
  defPc: number;
  isVar: boolean;
  varDep: boolean;
}

interface Ctx {
  depth: number;
  loop: number;
  scopeEnds: number[];
  regs: Map<string, RegInfo>;
}

const ALU64_OPS: Record<number, MathOp> = {
  0: 'add', 1: 'sub', 2: 'mul', 3: 'div', 4: 'rem', 5: 'min', 6: 'max', 7: 'shl', 8: 'shr', 9: 'bitAnd', 10: 'bitOr', 11: 'bitXor',
  12: 'add', 13: 'sub', 14: 'mul', 15: 'div', 16: 'rem', 17: 'min', 18: 'max', 19: 'and', 20: 'or', 21: 'not', 22: 'cast', 23: 'cast', 24: 'neg', 25: 'abs',
};
const ALU128_OPS: Record<number, MathOp> = {
  0: 'add', 1: 'sub', 2: 'mul', 3: 'div', 4: 'rem', 5: 'min', 6: 'max', 7: 'shl', 8: 'shr', 9: 'bitAnd', 10: 'bitOr', 11: 'bitXor',
  12: 'add', 13: 'sub', 14: 'mul', 15: 'div', 16: 'rem', 17: 'min', 18: 'max', 29: 'neg', 30: 'abs',
};
const ALU128_CAST_TO: Record<number, 'u64' | 'i64' | 'u128' | 'i128'> = {
  19: 'u128', 20: 'u128', 21: 'i128', 22: 'i128', 23: 'u64', 24: 'i64', 25: 'i64', 26: 'u64', 27: 'i128', 28: 'u128',
};
const OP_SYMBOL: Partial<Record<MathOp, string>> = { add: '+', sub: '−', mul: '×', div: '÷', rem: '%', shl: '<<', shr: '>>', bitAnd: '&', bitOr: '|', bitXor: '^', and: 'and', or: 'or' };
const CMP_OPS: CompareOp[] = ['eq', 'ne', 'lt', 'lte', 'gt', 'gte'];
const CMP_SYMBOL: Record<CompareOp, string> = { eq: '=', ne: '≠', lt: '<', lte: '≤', gt: '>', gte: '≥' };
const META_FIELDS: AccountMetaField[] = ['key', 'owner', 'lamports', 'dataLen', 'isEmpty', 'isWritable', 'loopIndex', 'groupLen'];
const GRANT_META_FIELDS: GrantMetaField[] = ['owner', 'delegate', 'caller', 'readySlot', 'expiryTs', 'runsUsed', 'maxRuns'];

class Decompiler {
  readonly insts: ParsedInstruction[];
  readonly pcToIdx = new Map<number, number>();
  readonly acctNames: string[];
  readonly inputNames: string[];
  readonly groupNames: string[];
  readonly carry: number[];
  varDefPcs = new Set<number>();
  assignPcs = new Set<number>();
  building = false;
  b!: GraphBuilder;
  loopCounter = 0;
  varCounter = 0;
  readonly nodePcMap: Record<string, number[]> = {};

  constructor(
    readonly p: ParsedProgram,
    readonly options: DecompileOptions,
  ) {
    this.insts = p.instructions;
    this.insts.forEach((inst, i) => this.pcToIdx.set(inst.pc, i));
    this.acctNames = options.accountNames?.length === p.accounts.length ? options.accountNames : suggestAccountNames(p);
    this.inputNames = options.inputNames?.length === p.inputs.length ? options.inputNames : suggestInputNames(p);
    this.groupNames = options.groupNames?.length === p.header.accountGroupCount ? options.groupNames : Array.from({ length: p.header.accountGroupCount }, (_, i) => `group${i}`);
    const h = p.header;
    this.carry = [h.carryLimitW64, h.carryLimitW128, h.carryLimitPk, h.carryLimitBytes];
  }

  acctRef(ref: number): string {
    const idx = (ref & ITERATION_ACCOUNT_BIT) !== 0 ? this.p.header.fixedAccountCount + (ref & ~ITERATION_ACCOUNT_BIT) : ref;
    return this.acctNames[idx] ?? `a${ref}`;
  }

  inputRef(ref: number): string {
    const idx = (ref & ITERATION_ACCOUNT_BIT) !== 0 ? this.p.header.fixedInputCount + (ref & ~ITERATION_ACCOUNT_BIT) : ref;
    return this.inputNames[idx] ?? `input${ref}`;
  }

  // --- liveness helper ---

  liveAfter(endPc: number, key: string): boolean {
    const start = this.pcToIdx.get(endPc);
    if (start === undefined) return false;
    for (let i = start; i < this.insts.length; i += 1) {
      const ops = instructionOperands(this.p, this.insts[i]!);
      if (ops.reads.some((r) => regKey(r) === key)) return true;
      if (ops.write && regKey(ops.write) === key) return false;
    }
    return false;
  }

  isAssign(existing: RegInfo | undefined, ctx: Ctx, bank: Bank, reg: number, type: RegType | undefined): boolean {
    if (!existing || existing.type !== type) return false;
    if (ctx.loop >= 0 && existing.loop !== ctx.loop && reg < (this.carry[bank] ?? 0)) return true;
    if (existing.depth < ctx.depth) {
      const key = `${bank}:${reg}`;
      for (let d = existing.depth + 1; d <= ctx.depth; d += 1) {
        const end = ctx.scopeEnds[d];
        if (end !== undefined && this.liveAfter(end, key)) return true;
      }
    }
    return false;
  }

  // --- structured walk ---

  walk(startIdx: number, endIdx: number, ctx: Ctx): void {
    let idx = startIdx;
    while (idx < endIdx) {
      const inst = this.insts[idx]!;
      const [op, f1, f2, f3] = unpackB4(inst.words[0]!);
      if (op === OP_IF) {
        const skip = f2 | (f3 << 8);
        const targetIdx = this.pcToIdx.get(inst.pc + skip - 1)!;
        const target = this.insts[targetIdx]!;
        let elseRange: [number, number] | undefined;
        let endifIdx = targetIdx;
        if ((target.words[0]! & 0xff) === OP_ELSE) {
          const [, , lo, hi] = unpackB4(target.words[0]!);
          endifIdx = this.pcToIdx.get(target.pc + (lo | (hi << 8)) - 1)!;
          elseRange = [targetIdx + 1, endifIdx];
        }
        const endifPc = this.insts[endifIdx]!.pc;
        const branchCtx = (): Ctx => {
          const scopeEnds = [...ctx.scopeEnds];
          scopeEnds[ctx.depth + 1] = endifPc;
          return { depth: ctx.depth + 1, loop: ctx.loop, scopeEnds, regs: new Map(ctx.regs) };
        };
        if (this.building) {
          const cond = this.prod(BANK_W64, f1, ctx);
          const condNode = this.b.graph.nodes.find((n) => n.id === cond);
          const ifId = this.b.ifElse(
            cond,
            () => this.walk(idx + 1, targetIdx, branchCtx()),
            elseRange ? () => this.walk(elseRange![0], elseRange![1], branchCtx()) : undefined,
            `If ${condNode ? condNode.label : 'condition'}`,
          );
          this.mark(ifId, inst.pc, target.pc, this.insts[endifIdx]!.pc);
        } else {
          this.walk(idx + 1, targetIdx, branchCtx());
          if (elseRange) this.walk(elseRange[0], elseRange[1], branchCtx());
        }
        idx = endifIdx + 1;
        continue;
      }
      if (op === OP_FOREACH || op === OP_REPEAT) {
        const bodyWords = op === OP_FOREACH ? f2 | (f3 << 8) : (inst.words[1] ?? 0) & 0xffff;
        const bodyEndPc = inst.pc + inst.words.length + bodyWords;
        const bodyEndIdx = this.pcToIdx.get(bodyEndPc) ?? this.insts.length;
        this.loopCounter += 1;
        const loopId = this.loopCounter;
        const regs = new Map<string, RegInfo>();
        for (const [k, v] of ctx.regs) {
          const [bank, reg] = k.split(':').map(Number) as [number, number];
          if (reg < (this.carry[bank] ?? 0)) regs.set(k, v);
        }
        const scopeEnds = [...ctx.scopeEnds];
        scopeEnds[ctx.depth + 1] = bodyEndPc;
        const bodyCtx: Ctx = { depth: ctx.depth + 1, loop: loopId, scopeEnds, regs };
        if (this.building) {
          const run = () => this.walk(idx + 1, bodyEndIdx, bodyCtx);
          const id = op === OP_FOREACH ? this.b.forEach(run, 'For each batch row') : this.b.repeat(this.prod(BANK_W64, f1, ctx), f2, run, `Repeat (≤ ${f2} passes)`);
          this.mark(id, inst.pc);
        } else this.walk(idx + 1, bodyEndIdx, bodyCtx);
        idx = bodyEndIdx;
        continue;
      }
      this.step(inst, ctx);
      idx += 1;
    }
  }

  mark(nodeId: string, ...pcs: number[]): void {
    (this.nodePcMap[nodeId] ??= []).push(...pcs);
  }

  step(inst: ParsedInstruction, ctx: Ctx): void {
    const ops = instructionOperands(this.p, inst);
    if (!ops.write) {
      if (this.building) this.statement(inst, ctx);
      return;
    }
    const { bank, reg } = ops.write;
    const key = `${bank}:${reg}`;
    const type = ops.write.type ?? ctx.regs.get(regKey(ops.reads[ops.reads.length - 1] ?? ops.reads[0]!))?.type ?? ctx.regs.get(regKey(ops.reads[0]!))?.type;
    const existing = ctx.regs.get(key);
    if (!this.building) {
      if (this.isAssign(existing, ctx, bank, reg, type)) {
        this.varDefPcs.add(existing!.defPc);
        this.assignPcs.add(inst.pc);
      } else {
        ctx.regs.set(key, { node: '', depth: ctx.depth, loop: ctx.loop, type: type ?? 'u64', defPc: inst.pc, isVar: false, varDep: false });
      }
      return;
    }
    if (this.assignPcs.has(inst.pc) && existing?.isVar) {
      const value = this.value(inst, ctx, true);
      const id = this.b.assign(existing.node, value.node, `Assign ${this.varName(existing.node)}`);
      this.mark(id, inst.pc);
      return;
    }
    const value = this.value(inst, ctx, false);
    if (this.varDefPcs.has(inst.pc)) {
      this.varCounter += 1;
      const name = `var${this.varCounter}`;
      const letId = this.b.let(name, value.node, `let ${name}`);
      this.mark(letId, inst.pc);
      ctx.regs.set(key, { node: letId, depth: ctx.depth, loop: ctx.loop, type: type ?? 'u64', defPc: inst.pc, isVar: true, varDep: true });
    } else {
      ctx.regs.set(key, { node: value.node, depth: ctx.depth, loop: ctx.loop, type: type ?? 'u64', defPc: inst.pc, isVar: false, varDep: value.varDep });
    }
  }

  varName(letId: string): string {
    return this.b.graph.nodes.find((n) => n.id === letId)?.config.name ?? 'variable';
  }

  prod(bank: Bank, reg: number, ctx: Ctx): string {
    const info = ctx.regs.get(`${bank}:${reg}`);
    if (info) return info.node;
    // Defensive placeholder (only reachable for exotic join-defined registers).
    const t: ValueType = bank === BANK_W64 ? 'u64' : bank === BANK_W128 ? 'u128' : bank === BANK_PK ? 'pubkey' : 'bytes';
    return this.b.c(t, t === 'pubkey' ? encodeBase58(new Uint8Array(32)) : t === 'bytes' ? '' : 0, `unknown ${'wqkb'[bank]}${reg}`);
  }

  dep(ctx: Ctx, ...refs: { bank: Bank; reg: number }[]): boolean {
    return refs.some((r) => {
      const info = ctx.regs.get(regKey(r));
      return !!info && (info.isVar || info.varDep);
    });
  }

  constNode(type: ValueType, value: bigint | number | string, label?: string): string {
    return this.b.c(type, value, label);
  }

  fieldLabel(acctRef: number, offset: number): string | undefined {
    const idx = (acctRef & ITERATION_ACCOUNT_BIT) !== 0 ? this.p.header.fixedAccountCount + (acctRef & ~ITERATION_ACCOUNT_BIT) : acctRef;
    if (idx >= this.p.accounts.length) return undefined;
    const facts = accountFacts(this.p, idx);
    const f = fieldAt(facts.layout, offset);
    if (!f || !facts.layout) return undefined;
    const prefix = facts.layout.key === 'splTokenAccount' ? 'TokenAccount' : facts.layout.key === 'splMint' ? 'Mint' : (facts.anchorName ?? facts.layout.name.replace(/\s+/g, ''));
    return `${prefix}.${f.name}`;
  }

  /** Builds the value node for a register-writing instruction. */
  value(inst: ParsedInstruction, ctx: Ctx, forAssign: boolean): { node: string; varDep: boolean } {
    const w0 = inst.words[0]!;
    const w1 = inst.words[1] ?? 0;
    const [op, f1, f2, f3] = unpackB4(w0);
    const { dst, a, b, sub } = unpackR3(w0);
    const [w10, w11, w12, w13] = unpackB4(w1);
    const ops = instructionOperands(this.p, inst);
    const varDep = this.dep(ctx, ...ops.reads);
    const W = (r: number) => this.prod(BANK_W64, r, ctx);
    const Q = (r: number) => this.prod(BANK_W128, r, ctx);
    const K = (r: number) => this.prod(BANK_PK, r, ctx);
    const B = (r: number) => this.prod(BANK_BYTES, r, ctx);
    // Pure values float unless they depend on a variable (then they must evaluate in place).
    const place = (kind: Parameters<GraphBuilder['value']>[0], config: NodeConfig, inputs: Record<string, string | undefined>, label: string, stateful = false) => {
      const chain = !forAssign && (stateful || varDep);
      const id = chain ? this.b.snap(kind, config, inputs, label) : this.b.value(kind, config, inputs, label);
      this.mark(id, inst.pc);
      return { node: id, varDep: varDep || stateful };
    };
    switch (op) {
      case OP_LOAD_INPUT: {
        const name = this.inputRef(f2);
        return place('loadInput', { input: name }, {}, `Input: ${name}`);
      }
      case OP_CONST: {
        if (f1 === CONST_BOOL) return place('const', { valueType: 'bool', value: f3 !== 0 ? 'true' : 'false' }, {}, `bool ${f3 !== 0}`);
        if (f1 === CONST_U64 || f1 === CONST_I64) {
          const raw = this.p.constsU64[f3] ?? 0n;
          const v = f1 === CONST_I64 ? BigInt.asIntN(64, raw) : raw;
          const t = f1 === CONST_I64 ? 'i64' : 'u64';
          return place('const', { valueType: t, value: v.toString() }, {}, `${t} ${v}`);
        }
        if (f1 === CONST_PUBKEY) {
          const pk = this.p.pubkeys[f3] ?? new Uint8Array(32);
          const addr = encodeBase58(pk);
          return place('const', { valueType: 'pubkey', value: addr }, {}, knownProgram(addr)?.name ?? `pubkey ${addr.slice(0, 6)}…`);
        }
        const off = w1 & 0xffff;
        const len = (w1 >>> 16) & 0xffff;
        const bytes = this.p.blob.slice(off, off + len);
        if (f1 === CONST_U128 || f1 === CONST_I128) {
          let v = 0n;
          for (let i = bytes.length - 1; i >= 0; i -= 1) v = (v << 8n) | BigInt(bytes[i]!);
          if (f1 === CONST_I128) v = BigInt.asIntN(128, v);
          const t = f1 === CONST_I128 ? 'i128' : 'u128';
          return place('const', { valueType: t, value: v.toString() }, {}, `${t} ${v.toString().length > 14 ? `${v.toString().slice(0, 12)}…` : v}`);
        }
        if (f1 === CONST_BYTES) return place('const', { valueType: 'bytes', value: hexEncode(bytes) }, {}, `bytes (${len} B)`);
        return place('const', { valueType: 'u64', value: '0' }, {}, 'const');
      }
      case OP_MOVE: {
        const src = ctx.regs.get(`${f1}:${f3}`);
        const srcNode = this.prod(f1 as Bank, f3, ctx);
        if (forAssign || this.varDefPcs.has(inst.pc) || !src?.isVar) return { node: srcNode, varDep: src?.varDep ?? false };
        // Snapshot a variable's current value.
        this.varCounter += 1;
        const id = this.b.let(`snap${this.varCounter}`, srcNode, `snapshot of ${this.varName(srcNode)}`);
        this.mark(id, inst.pc);
        return { node: id, varDep: true };
      }
      case OP_ALU_64: {
        const s = sub & 0x1f;
        const imm = (sub & 0x20) !== 0;
        const mop = ALU64_OPS[s] ?? 'add';
        const signed = s >= 12 && s <= 18;
        const rhs = s >= 21 || imm ? undefined : W(b);
        const cfg: NodeConfig = { op: mop };
        if (s < 21 && imm) cfg.rhsValue = String(signed ? w1 | 0 : w1 >>> 0);
        if (s === 22) cfg.castTo = 'i64';
        if (s === 23) cfg.castTo = 'u64';
        const label = s >= 21 ? `${mop}` : `${OP_SYMBOL[mop] ?? mop}`;
        return place('math', cfg, { a: W(a), b: rhs }, label === 'cast' ? `cast → ${cfg.castTo}` : `math ${label}`);
      }
      case OP_ALU_128: {
        const s = sub & 0x1f;
        const imm = (sub & 0x20) !== 0;
        if (s >= 19 && s <= 28) {
          const castTo = ALU128_CAST_TO[s]!;
          const src = s <= 22 ? W(a) : Q(a);
          return place('math', { op: 'cast', castTo }, { a: src }, `cast → ${castTo}`);
        }
        const mop = ALU128_OPS[s] ?? 'add';
        const signed = s >= 12 && s <= 18;
        let rhs: string | undefined;
        const cfg128: NodeConfig = { op: mop };
        if (s < 29) {
          if (imm) cfg128.rhsValue = String(signed ? w1 | 0 : w1 >>> 0);
          else rhs = s === 7 || s === 8 ? W(b) : Q(b);
        }
        return place('math', cfg128, { a: Q(a), b: rhs }, `math ${OP_SYMBOL[mop] ?? mop}`);
      }
      case OP_MUL_DIV: {
        const is128 = (f1 & 2) !== 0;
        const R = is128 ? Q : W;
        return place('math', { op: 'mulDiv', rounding: (f1 & MUL_DIV_FLAG_ROUND_UP) !== 0 ? 'up' : 'down' }, { a: R(f3), b: R(w10), c: R(w11) }, `a × b ÷ c${(f1 & 1) !== 0 ? ' (⌈⌉)' : ''}`);
      }
      case OP_POW10:
        return place('math', { op: 'pow10', pow10Type: f1 === POW10_FLAG_U64 ? 'u64' : 'u128' }, { a: W(f3) }, '10^x');
      case OP_SIGNED_DELTA: {
        const R = sub === 3 ? Q : W;
        return place('math', { op: 'signedDelta', deltaTarget: sub === 0 ? 'i64' : 'i128' }, { a: R(a), b: R(b) }, 'Δ after − before');
      }
      case OP_CMP_64:
      case OP_CMP_128: {
        const cc = CMP_OPS[sub & 7] ?? 'eq';
        const signed = (sub & 8) !== 0;
        const imm = (sub & 0x20) !== 0;
        const isW = op === OP_CMP_64;
        const lhs = isW ? W(a) : Q(a);
        const cmpCfg: NodeConfig = { op: cc };
        if (imm) cmpCfg.rhsValue = String(signed ? w1 | 0 : w1 >>> 0);
        const rhs = imm ? undefined : isW ? W(b) : Q(b);
        return place('compare', cmpCfg, { a: lhs, b: rhs }, `compare ${CMP_SYMBOL[cc]}`);
      }
      case OP_EQ_FIXED: {
        const isBytes = (sub & EQ_FIXED_FLAG_BYTES) !== 0;
        const cc: CompareOp = (sub & EQ_FIXED_FLAG_NE) !== 0 ? 'ne' : 'eq';
        const R = isBytes ? B : K;
        return place('compare', { op: cc }, { a: R(a), b: R(b) }, `compare ${CMP_SYMBOL[cc]}`);
      }
      case OP_SELECT: {
        const bank = f1 as Bank;
        return place('select', {}, { cond: W(f3), a: this.prod(bank, w10, ctx), b: this.prod(bank, w11, ctx) }, 'select');
      }
      case OP_ACCOUNT_META: {
        if (f1 >= META_GRANT_OWNER) {
          const grantField = GRANT_META_FIELDS[f1 - META_GRANT_OWNER] ?? 'owner';
          return place('grantMeta', { grantField }, {}, `grant.${grantField}`);
        }
        const field = META_FIELDS[f1] ?? 'lamports';
        const cfg: NodeConfig = { field };
        let label: string;
        if (field === 'groupLen') {
          cfg.group = this.groupNames[f3] ?? `group${f3}`;
          label = `${cfg.group} length`;
        } else if (field === 'loopIndex') label = 'loop index';
        else {
          cfg.account = this.acctRef(f3);
          label = `${cfg.account}.${field}`;
        }
        const stateful = field === 'lamports' || field === 'dataLen' || field === 'isEmpty' || field === 'owner';
        return place('accountMeta', cfg, {}, label, stateful);
      }
      case OP_READ_BOUND_PARAM: {
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
        const off = w10 | (w11 << 8);
        const len = w12 | (w13 << 8);
        const readType = (READ_KIND_NAMES[kind] ?? 'u64') as ReadTypeName | 'bytes';
        const cfg: NodeConfig = { offset: dynOff ? 0 : off, readType };
        if (kind === READ_BYTES && !dynLen) cfg.length = len;
        const inputs: Record<string, string | undefined> = {};
        if (dynOff) inputs.offset = W(w10);
        if (kind === READ_BYTES && dynLen) inputs.length = W(w12);
        return place('readBoundParam', cfg, inputs, `boundParam @${dynOff ? 'dyn' : off} (${readType})`);
      }
      case OP_READ_GRANT_STATE: {
        const off = w10 | (w11 << 8);
        const readType = (READ_KIND_NAMES[f1] ?? 'u64') as ReadTypeName;
        return place('readGrantState', { offset: off, readType }, {}, `grantState @${off} (${readType})`, true);
      }
      case OP_DUTCH_BOUNTY: {
        const explicitReadySlot = (f1 & DUTCH_FLAG_EXPLICIT_READY_SLOT) !== 0;
        const inputs: Record<string, string | undefined> = { min: W(f3), max: W(w10), duration: W(w11) };
        if (explicitReadySlot) inputs.readySlot = W(w12);
        return place('dutchBounty', { explicitReadySlot }, inputs, 'Dutch bounty');
      }
      case OP_READ_ACCOUNT: {
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
        const off = w10 | (w11 << 8);
        const len = w12 | (w13 << 8);
        const account = this.acctRef(f3);
        const readType = (READ_KIND_NAMES[kind] ?? 'u64') as ReadTypeName | 'bytes';
        const cfg: NodeConfig = { account, offset: dynOff ? 0 : off, readType };
        if (kind === READ_BYTES && !dynLen) cfg.length = len;
        const fieldLabel = dynOff ? undefined : this.fieldLabel(f3, off);
        if (fieldLabel) cfg.fieldLabel = fieldLabel;
        const inputs: Record<string, string | undefined> = {};
        if (dynOff) inputs.offset = W(w10);
        if (kind === READ_BYTES && dynLen) inputs.length = W(w12);
        return place('readAccount', cfg, inputs, fieldLabel ? `${account} · ${fieldLabel.split('.').pop()}` : `${account} @${dynOff ? 'dyn' : off} (${readType})`, true);
      }
      case OP_READ_BYTES: {
        const kind = f1 & READ_KIND_MASK;
        const dynOff = (f1 & READ_FLAG_DYN_OFFSET) !== 0;
        const readType = (READ_KIND_NAMES[kind] ?? 'u64') as ReadTypeName;
        return place('readBytes', { readType, offset: dynOff ? 0 : w10 | (w11 << 8) }, { bytes: B(f3), offset: dynOff ? W(w10) : undefined }, `read ${readType} from bytes`);
      }
      case OP_SLICE_BYTES: {
        const dynOff = (f1 & 1) !== 0;
        const dynLen = (f1 & 2) !== 0;
        return place(
          'sliceBytes',
          { offset: dynOff ? 0 : w10 | (w11 << 8), length: dynLen ? 0 : w12 | (w13 << 8) },
          { bytes: B(f3), offset: dynOff ? W(w10) : undefined, length: dynLen ? W(w12) : undefined },
          'slice bytes',
        );
      }
      case OP_BYTES_LEN:
        return place('bytesLen', {}, { bytes: B(f2) }, 'bytes length');
      case OP_CAPTURE_RETURN_DATA: {
        const id = this.b.snap('captureReturnData', { expectedProgram: f2 === NO_INDEX ? '' : this.acctRef(f2) }, {}, 'Capture return data');
        this.mark(id, inst.pc);
        return { node: id, varDep: true };
      }
      case OP_SHA256: {
        const { parts, inputs } = this.b.parts(this.partSpecs(w10 | (w11 << 8), f2, ctx));
        return place('sha256', { parts }, inputs, 'SHA-256');
      }
      case OP_VERIFY_MERKLE:
        return place('verifyMerkle', { merkleMode: (f1 & MERKLE_FLAG_POSITIONAL) !== 0 ? 'positional' : 'sorted' }, { leaf: K(f3), root: K(w10), proof: B(w11) }, 'Verify Merkle proof');
      case OP_DERIVE_PDA:
      case OP_CREATE_PDA: {
        const { parts, inputs } = this.b.parts(this.partSpecs(w10 | (w11 << 8), w12, ctx));
        const withBump = op === OP_CREATE_PDA;
        if (withBump) inputs.bump = W((w1 >>> 24) & 0xff);
        return place('derivePda', { program: this.acctRef(f3), parts, withBump }, inputs, withBump ? 'Create PDA (bump)' : 'Derive PDA');
      }
      case OP_CLOCK: {
        const field = (['slot', 'unixTimestamp', 'epoch'] as const)[f1] ?? 'slot';
        return place('clock', { clockField: field }, {}, `Clock · ${CLOCK_NAMES[f1]?.toLowerCase().replace('_', ' ') ?? field}`);
      }
      case OP_IX_META: {
        const opName = (['count', 'currentIndex', 'program', 'accountCount', 'accountKey', 'accountFlags', 'dataLength'] as const)[f1] ?? 'count';
        const inputs: Record<string, string | undefined> = {};
        if (f1 >= 2) inputs.index = W(w10);
        if (f1 === 4 || f1 === 5) inputs.position = W(w11);
        return place('ixIntrospect', { sysvar: this.acctRef(f3), op: opName }, inputs, `ix ${opName}`);
      }
      case OP_IX_READ: {
        const kind = f1 & READ_KIND_MASK;
        const dynLen = (f1 & READ_FLAG_DYN_LEN) !== 0;
        const readType = (READ_KIND_NAMES[kind] ?? 'u64') as ReadTypeName | 'bytes';
        const cfg: NodeConfig = { sysvar: this.acctRef(f3), op: 'read', readType };
        if (kind === READ_BYTES && !dynLen) cfg.length = w12 | (w13 << 8);
        const inputs: Record<string, string | undefined> = { index: W(w10), offset: W(w11) };
        if (kind === READ_BYTES && dynLen) inputs.length = W(w12);
        return place('ixIntrospect', cfg, inputs, `ix read ${readType}`);
      }
      default:
        return { node: this.constNode('u64', 0, `unsupported op ${op} @${inst.pc}`), varDep: false };
    }
  }

  partSpecs(start: number, len: number, ctx: Ctx): PartSpec[] {
    const out: PartSpec[] = [];
    for (let i = start; i < start + len; i += 1) {
      const s = this.p.segments[i];
      if (!s) continue;
      if (s.kind === DATA_LITERAL) out.push({ lit: this.p.blob.slice(s.offset, s.offset + s.len) });
      else {
        const enc = DATA_KIND_NAMES[s.kind] ?? 'u64';
        const spec = enc === 'u128' || enc === 'i128' ? BANK_W128 : enc === 'pubkey' ? BANK_PK : enc === 'bytes' ? BANK_BYTES : BANK_W64;
        out.push({ enc, value: this.prod(spec, s.register, ctx) });
      }
    }
    return out;
  }

  statement(inst: ParsedInstruction, ctx: Ctx): void {
    const w0 = inst.words[0]!;
    const w1 = inst.words[1] ?? 0;
    const w2 = inst.words[2] ?? 0;
    const [op, f1, f2, f3] = unpackB4(w0);
    const [w10, w11] = unpackB4(w1);
    let id: string | undefined;
    switch (op) {
      case OP_REQUIRE: {
        const cond = this.prod(BANK_W64, f1, ctx);
        const label = this.b.graph.nodes.find((n) => n.id === cond)?.label ?? 'condition';
        id = this.b.require(cond, `Require ${label}`);
        break;
      }
      case OP_BREAK_IF:
        id = this.b.breakIf(this.prod(BANK_W64, f1, ctx), 'Break if');
        break;
      case OP_REVALIDATE_ACCOUNT:
        id = this.b.stmt('revalidateAccount', { account: this.acctRef(f1) }, {}, `Revalidate ${this.acctRef(f1)}`);
        break;
      case OP_GUARD_SIGNER_GROUP: {
        const mask = (BigInt(w2 >>> 0) << 32n) | BigInt(w1 >>> 0);
        const allowed: string[] = [];
        const fixed = this.p.header.fixedAccountCount;
        for (let bit = 0; bit < 64; bit += 1) {
          if (((mask >> BigInt(bit)) & 1n) === 0n) continue;
          allowed.push(bit < fixed ? (this.acctNames[bit] ?? `a${bit}`) : (this.acctNames[bit] ?? `r${bit - fixed}`));
        }
        const group = this.groupNames[f2] ?? `group${f2}`;
        id = this.b.guard(group, this.acctRef(f3), allowed, `Guard ${group}`, {
          requireSortedUnique: (f1 & GUARD_FLAG_REQUIRE_SORTED_UNIQUE) !== 0 || undefined,
          allowSignerWritable: (f1 & GUARD_FLAG_ALLOW_SIGNER_WRITABLE) !== 0 || undefined,
        });
        break;
      }
      case OP_INVOKE:
      case OP_INVOKE_VAULT_SIGNED: {
        const isVault = op === OP_INVOKE_VAULT_SIGNED;
        const cpi = this.p.cpis[f1]!;
        const program = this.acctRef(cpi.programAccount);
        const accounts: CpiAccountConfig[] = this.p.cpiAccounts.slice(cpi.accountStart, cpi.accountStart + cpi.accountLen).map((r) => {
          const c: CpiAccountConfig = { account: this.acctRef(r.account) };
          if ((r.flags & ACCOUNT_SIGNER) !== 0) c.signer = true;
          if ((r.flags & ACCOUNT_VAULT_SIGNER) !== 0) c.vaultSigner = true;
          if ((r.flags & ACCOUNT_WRITABLE) !== 0) c.writable = true;
          if ((r.flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) c.dynamicWritable = true;
          return c;
        });
        const parts = this.partSpecs(cpi.segmentStart, cpi.segmentLen, ctx);
        const progIdx = (cpi.programAccount & ITERATION_ACCOUNT_BIT) !== 0 ? this.p.header.fixedAccountCount + (cpi.programAccount & ~ITERATION_ACCOUNT_BIT) : cpi.programAccount;
        const progFacts = accountFacts(this.p, progIdx);
        const first = parts[0];
        const ix = identifyInstruction(progFacts.address, first && 'lit' in first ? (first.lit as Uint8Array) : undefined);
        const progLabel = knownProgram(progFacts.address)?.short ?? program;
        const spec = {
          program,
          accounts,
          data: parts,
          group: cpi.accountGroup !== NO_INDEX ? (this.groupNames[cpi.accountGroup] ?? `group${cpi.accountGroup}`) : undefined,
          when: f2 !== NO_INDEX ? this.prod(BANK_W64, f2, ctx) : undefined,
          instruction: ix?.name,
          label: `${progLabel} · ${ix?.name ?? `cpi${f1}`}`,
        };
        id = isVault ? this.b.invokeVault(spec) : this.b.invoke(spec);
        break;
      }
      case OP_WRITE_GRANT_STATE: {
        const off = w10 | (w11 << 8);
        const readType = (READ_KIND_NAMES[f1] ?? 'u64') as ReadTypeName;
        const ty = instructionOperands(this.p, inst).reads[0];
        const src = this.prod(ty ? ty.bank : BANK_W64, f2, ctx);
        id = this.b.writeGrantState(off, readType, src, `Write state @${off}`);
        break;
      }
      case OP_EMIT:
        id = this.b.emit(this.partSpecs(w10 | (w11 << 8), f2, ctx), 'Emit log');
        break;
      case OP_SET_RETURN_DATA:
        id = this.b.setReturnData(this.partSpecs(w10 | (w11 << 8), f2, ctx), 'Set return data');
        break;
      default:
        break;
    }
    if (id) this.mark(id, inst.pc);
  }

  run(): { graph: StudioGraph; nodePcMap: Record<string, number[]> } {
    const h = this.p.header;
    const header = this.options.header;
    const immutable = header ? (header.flags & TEMPLATE_FLAG_IMMUTABLE) !== 0 : (this.options.immutable ?? true);
    // Pass 1: variable analysis.
    this.walk(0, this.insts.length, { depth: 0, loop: -1, scopeEnds: [], regs: new Map() });
    // Pass 2: build.
    this.building = true;
    this.loopCounter = 0;
    this.b = new GraphBuilder({
      id: this.options.id ?? 'decompiled',
      name: this.options.name ?? 'Decompiled Template',
      description: this.options.description ?? `Decompiled from ${this.p.bytes.length} bytes of BVM2 bytecode.`,
      immutable,
      emitEvent: (h.flags & PROGRAM_FLAG_EMIT_EVENT) !== 0,
    });
    this.p.accounts.forEach((c, i) => {
      const facts = accountFacts(this.p, i);
      const spec = {
        signer: (c.flags & ACCOUNT_SIGNER) !== 0,
        vaultSigner: (c.flags & ACCOUNT_VAULT_SIGNER) !== 0,
        writable: (c.flags & ACCOUNT_WRITABLE) !== 0,
        executable: (c.flags & ACCOUNT_EXECUTABLE) !== 0,
        dynamicWritable: (c.flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0,
        strictReadonly: (c.flags & ACCOUNT_STRICT_READONLY) !== 0,
        address: facts.address,
        ownerA: facts.owners[0],
        ownerB: facts.owners[1],
        minDataLen: c.minDataLen,
        discOffset: c.discOffset,
        discHex: facts.disc ? hexEncode(facts.disc) : '',
        description: describeAccountRole(facts),
      };
      if (facts.isRow) this.b.row(this.acctNames[i]!, spec);
      else this.b.fixed(this.acctNames[i]!, spec);
    });
    this.b.batch(h.batchMinIterations, h.batchMaxIterations);
    this.p.inputs.forEach((inp, i) => {
      const type = INPUT_TYPE_NAMES[inp.inputType] ?? 'u64';
      this.b.input(this.inputNames[i]!, type, { row: i >= h.fixedInputCount, maxLen: type === 'bytes' ? inp.maxLen : undefined });
    });
    this.groupNames.forEach((g) => this.b.group(g));
    this.walk(0, this.insts.length, { depth: 0, loop: -1, scopeEnds: [], regs: new Map() });

    const pcs = this.options.postConditions ?? (this.options.trailer ? decodePostConditionTrailer(this.options.trailer) : []);
    for (const pc of pcs) {
      const account = pc.account < h.fixedAccountCount ? this.acctNames[pc.account]! : pc.account;
      switch (pc.kind) {
        case 'solMinDelta':
        case 'tokenMinDelta':
          this.b.postCondition({ kind: pc.kind, account, amount: pc.minDelta.toString() });
          break;
        case 'solMaxDebit':
        case 'tokenMaxDebit':
          this.b.postCondition({ kind: pc.kind, account, amount: pc.maxDebit.toString() });
          break;
        case 'tokenAuthorityUnchanged':
          this.b.postCondition({ kind: pc.kind, account });
          break;
        case 'accountOwnerIs':
          this.b.postCondition({ kind: pc.kind, account, owner: encodeBase58(pc.expectedOwner) });
          break;
        case 'accountDataEq':
          this.b.postCondition({ kind: pc.kind, account, offset: pc.offset, expectedHex: hexEncode(pc.expected) });
          break;
      }
    }
    return { graph: this.b.build(true), nodePcMap: this.nodePcMap };
  }
}

/** Pass-1 variable analysis only: pcs defining variables and pcs assigning to them. */
export function analyzeVariables(p: ParsedProgram): { varDefPcs: Set<number>; assignPcs: Set<number> } {
  const d = new Decompiler(p, {});
  d.walk(0, d.insts.length, { depth: 0, loop: -1, scopeEnds: [], regs: new Map() });
  return { varDefPcs: d.varDefPcs, assignPcs: d.assignPcs };
}

/** Decompiles `BVM2` bytes (or a full `TemplateAccount`) into an editable `StudioGraph`. */
export function decompileBvm2ToGraph(bytes: Uint8Array, options: DecompileOptions = {}): StudioGraph {
  return decompileWithMap(bytes, options).graph;
}

/** Like `decompileBvm2ToGraph` but also returns the node → original pc map. */
export function decompileWithMap(bytes: Uint8Array, options: DecompileOptions = {}): { graph: StudioGraph; nodePcMap: Record<string, number[]> } {
  const det = detectTemplatePayload(bytes);
  const parsed = parseProgram(det.program);
  return new Decompiler(parsed, { ...options, header: options.header ?? det.header }).run();
}

export { regTypeBank, BANK_W64 };
