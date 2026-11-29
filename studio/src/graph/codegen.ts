/**
 * `generateBallistaSdkCode` — emits idiomatic, copy-paste-ready `@jac0xb/ballista` TypeScript for a
 * Studio graph: `defineTemplate` (accounts / batch rows / inputs / groups / steps built from
 * `expression.*`, `step.*`, `data.*`), `compileTemplate`, `postConditions.*`, and a
 * `buildRunCheckedInstruction` (or `buildRunInlineInstruction` for compact templates) call pinned
 * to the exact payload hash and required capability flags.
 */

import { BALLISTA_PROGRAM_ID, CAP_SAFETY_MASK, CAP_VAULT_FEATURE_MASK, INLINE_COMFORT_BYTES } from '../bvm2/constants.js';
import type { CompileResult } from './compiler.js';
import { compileGraphToBvm2 } from './compiler.js';
import type { DataPartConfig, StudioAccount, StudioGraph, StudioNode } from './types.js';
import { isValueKind } from './types.js';
import { indexGraph, type GraphIndex, parseBigInt } from './util.js';

const IDENT = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
const key = (name: string) => (IDENT.test(name) ? name : JSON.stringify(name));
const str = (s: string) => `'${s.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`;

function camelIdent(label: string, fallback: string): string {
  const words = label.replace(/[^A-Za-z0-9]+/g, ' ').trim().split(/\s+/).filter(Boolean).slice(0, 5);
  if (words.length === 0) return fallback;
  const id = words.map((w, i) => (i === 0 ? w[0]!.toLowerCase() + w.slice(1) : w[0]!.toUpperCase() + w.slice(1))).join('');
  return /^[0-9]/.test(id) ? `_${id}` : id;
}

function bigLit(text: string | undefined): string {
  try {
    const v = parseBigInt(text ?? '0');
    const neg = v < 0n;
    const digits = (neg ? -v : v).toString().replace(/\B(?=(\d{3})+(?!\d))/g, '_');
    return `${neg ? '-' : ''}${digits}n`;
  } catch {
    return '0n';
  }
}

class Gen {
  readonly idx: GraphIndex;
  readonly chainNames = new Map<string, string>();
  readonly usedNames = new Set<string>();
  readonly rows: Set<string>;
  readonly helpers = new Set<string>();
  readonly readAccounts = new Set<string>();

  constructor(readonly g: StudioGraph) {
    this.idx = indexGraph(g);
    this.rows = new Set(g.accounts.filter((a) => a.kind === 'row').map((a) => a.name));
    for (const n of g.nodes) {
      if (n.kind === 'let' && n.config.name) this.usedNames.add(n.config.name);
      if (n.kind === 'readAccount' && n.config.account) this.readAccounts.add(n.config.account);
    }
  }

  acct(name: string | undefined): string {
    if (!name) return `account.fixed('/* choose an account */')`;
    return this.rows.has(name) ? `account.iteration(${str(name)})` : `account.fixed(${str(name)})`;
  }

  src(nodeId: string, port: string): StudioNode | undefined {
    const e = this.idx.dataIn.get(nodeId)?.get(port);
    return e ? this.idx.nodeById.get(e.fromNode) : undefined;
  }

  in(nodeId: string, port: string): string {
    const n = this.src(nodeId, port);
    if (n) return this.expr(n);
    const owner = this.idx.nodeById.get(nodeId);
    const rhs = (owner?.config.rhsValue ?? '').trim();
    if (port === 'b' && owner && (owner.kind === 'compare' || owner.kind === 'math') && rhs !== '') {
      const op = owner.config.op;
      const a = this.src(nodeId, 'a');
      const t = owner.kind === 'math' && (op === 'shl' || op === 'shr') ? 'u64' : a ? this.typeOf(a) : 'u64';
      return this.literal(t, rhs);
    }
    return `/* connect ${port} */ expression.u64(0)`;
  }

  literal(type: string, value: string): string {
    if (type === 'bool') return `expression.bool(${value === 'true' || value === '1'})`;
    if (type === 'pubkey') return `expression.pubkey(addressBytes(${str(value)}))`;
    if (type === 'bytes') {
      this.helpers.add('hex');
      return `expression.bytes(hex(${str(value)}))`;
    }
    return `expression.${type}(${bigLit(value)})`;
  }

  /** Lightweight static type of a value node (mirrors the compiler's inference). */
  typeOf(n: StudioNode, depth = 0): string {
    if (depth > 32) return 'u64';
    const c = n.config;
    const scalar = (t: string | undefined) => (t === 'u8' || t === 'u16' || t === 'u32' || t === 'u64' || !t ? 'u64' : t === 'i32' || t === 'i64' ? 'i64' : t);
    const sub = (port: string) => {
      const x = this.src(n.id, port);
      return x ? this.typeOf(x, depth + 1) : 'u64';
    };
    switch (n.kind) {
      case 'loadInput':
        return scalar(this.g.inputs.find((i) => i.name === c.input)?.type);
      case 'const':
        return c.valueType ?? 'u64';
      case 'readAccount':
      case 'readBytes':
      case 'readBoundParam':
        return c.readType === 'bytes' ? 'bytes' : scalar(c.readType);
      case 'readGrantState':
        return scalar(c.readType === 'bytes' ? 'u64' : c.readType);
      case 'grantMeta':
        return c.grantField === 'owner' || c.grantField === 'delegate' || c.grantField === 'caller' ? 'pubkey' : c.grantField === 'expiryTs' ? 'i64' : 'u64';
      case 'dutchBounty':
        return 'u64';
      case 'accountMeta':
        return c.field === 'key' || c.field === 'owner' ? 'pubkey' : c.field === 'isEmpty' || c.field === 'isWritable' ? 'bool' : 'u64';
      case 'sliceBytes':
      case 'captureReturnData':
        return 'bytes';
      case 'bytesLen':
        return 'u64';
      case 'compare':
      case 'verifyMerkle':
        return 'bool';
      case 'clock':
        return c.clockField === 'unixTimestamp' || !c.clockField ? 'i64' : 'u64';
      case 'sha256':
      case 'derivePda':
        return 'pubkey';
      case 'select':
        return sub('a');
      case 'let':
        return sub('value');
      case 'ixIntrospect':
        return c.op === 'program' || c.op === 'accountKey' ? 'pubkey' : c.op === 'read' ? (c.readType === 'bytes' ? 'bytes' : scalar(c.readType)) : 'u64';
      case 'math': {
        const op = c.op ?? 'add';
        if (op === 'not' || op === 'and' || op === 'or') return 'bool';
        if (op === 'cast') return c.castTo ?? 'u64';
        if (op === 'pow10') return c.pow10Type ?? 'u128';
        if (op === 'abs') return sub('a') === 'i128' ? 'u128' : 'u64';
        if (op === 'signedDelta') return sub('a') === 'u64' ? (c.deltaTarget ?? 'i64') : 'i128';
        const ta = sub('a');
        const aNode = this.src(n.id, 'a');
        if (aNode?.kind === 'const' && this.src(n.id, 'b')) return sub('b');
        return ta;
      }
      default:
        return 'u64';
    }
  }

  numOrPort(nodeId: string, port: string, fallback: number | undefined): string {
    return this.src(nodeId, port) ? this.in(nodeId, port) : `${fallback ?? 0}`;
  }

  nameFor(n: StudioNode): string {
    const existing = this.chainNames.get(n.id);
    if (existing) return existing;
    let base = n.kind === 'let' ? (n.config.name ?? 'value') : camelIdent(n.label, n.kind);
    if (n.kind !== 'let') {
      let i = 2;
      const root = base;
      while (this.usedNames.has(base)) base = `${root}${i++}`;
    }
    this.usedNames.add(base);
    this.chainNames.set(n.id, base);
    return base;
  }

  expr(n: StudioNode): string {
    const named = this.chainNames.get(n.id);
    if (named) return `expression.variable(${str(named)})`;
    const c = n.config;
    const id = n.id;
    switch (n.kind) {
      case 'loadInput': {
        const inp = this.g.inputs.find((i) => i.name === c.input);
        return inp?.kind === 'row' ? `expression.rowInput(${str(c.input ?? '')})` : `expression.input(${str(c.input ?? '')})`;
      }
      case 'const': {
        const t = c.valueType ?? 'u64';
        if (t === 'bool') return `expression.bool(${c.value === 'true' || c.value === '1'})`;
        if (t === 'pubkey') return `expression.pubkey(addressBytes(${str(c.value ?? '')}))`;
        if (t === 'bytes') {
          this.helpers.add('hex');
          return `expression.bytes(hex(${str(c.value ?? '')}))`;
        }
        return `expression.${t}(${bigLit(c.value)})`;
      }
      case 'readAccount': {
        const off = this.src(id, 'offset') ? this.in(id, 'offset') : `${c.offset ?? 0}`;
        if (c.readType === 'bytes') return `expression.accountDataBytes(${this.acct(c.account)}, ${off}, ${this.src(id, 'length') ? this.in(id, 'length') : `${c.length ?? 1}`})`;
        return `expression.accountData(${this.acct(c.account)}, ${off}, ${str(c.readType ?? 'u64')})`;
      }
      case 'accountMeta': {
        const field = c.field ?? 'lamports';
        if (field === 'loopIndex') return 'expression.loopIndex()';
        if (field === 'groupLen') return `expression.accountGroupLength(${str(c.group ?? '')})`;
        const f = field === 'dataLen' ? 'dataLength' : field;
        return `expression.accountField(${this.acct(c.account)}, ${str(f)})`;
      }
      case 'readBytes':
        return `expression.readBytes(${this.in(id, 'bytes')}, ${this.src(id, 'offset') ? this.in(id, 'offset') : `${c.offset ?? 0}`}, ${str(c.readType ?? 'u64')})`;
      case 'sliceBytes':
        return `expression.sliceBytes(${this.in(id, 'bytes')}, ${this.numOrPort(id, 'offset', c.offset)}, ${this.numOrPort(id, 'length', c.length)})`;
      case 'bytesLen':
        return `expression.bytesLength(${this.in(id, 'bytes')})`;
      case 'math': {
        const op = (c.op as string) ?? 'add';
        const bin: Record<string, string> = { add: 'add', sub: 'subtract', mul: 'multiply', div: 'divide', rem: 'remainder', min: 'min', max: 'max', shl: 'shiftLeft', shr: 'shiftRight', bitAnd: 'bitAnd', bitOr: 'bitOr', bitXor: 'bitXor', and: 'and', or: 'or' };
        if (bin[op]) return `expression.${bin[op]}(${this.in(id, 'a')}, ${this.in(id, 'b')})`;
        if (op === 'not' || op === 'neg' || op === 'abs') return `expression.${op}(${this.in(id, 'a')})`;
        if (op === 'cast') return `expression.cast(${str(c.castTo ?? 'u64')}, ${this.in(id, 'a')})`;
        if (op === 'mulDiv') return `expression.multiplyDivide(${this.in(id, 'a')}, ${this.in(id, 'b')}, ${this.in(id, 'c')}${c.rounding === 'up' ? `, 'up'` : ''})`;
        if (op === 'pow10') return `expression.powerOfTen(${this.in(id, 'a')}, ${str(c.pow10Type ?? 'u128')})`;
        if (op === 'signedDelta') return `expression.signedDelta(${this.in(id, 'a')}, ${this.in(id, 'b')}${c.deltaTarget ? `, ${str(c.deltaTarget)}` : ''})`;
        return `expression.add(${this.in(id, 'a')}, ${this.in(id, 'b')})`;
      }
      case 'compare': {
        const m: Record<string, string> = { eq: 'equal', ne: 'notEqual', lt: 'lessThan', lte: 'lessThanOrEqual', gt: 'greaterThan', gte: 'greaterThanOrEqual' };
        return `expression.${m[(c.op as string) ?? 'eq'] ?? 'equal'}(${this.in(id, 'a')}, ${this.in(id, 'b')})`;
      }
      case 'select':
        return `expression.select(${this.in(id, 'cond')}, ${this.in(id, 'a')}, ${this.in(id, 'b')})`;
      case 'clock':
        return c.clockField === 'slot' ? 'expression.clockSlot()' : c.clockField === 'epoch' ? 'expression.clockEpoch()' : 'expression.clockUnixTimestamp()';
      case 'sha256':
        return `expression.sha256([${this.parts(n).join(', ')}])`;
      case 'verifyMerkle':
        return `expression.verifyMerkle(${this.in(id, 'leaf')}, ${this.in(id, 'root')}, ${this.in(id, 'proof')}${c.merkleMode === 'positional' ? `, 'positional'` : ''})`;
      case 'derivePda': {
        const seeds = (c.parts ?? []).map((p) => (p.kind === 'literal' ? (this.helpers.add('hex'), `expression.bytes(hex(${str(p.hex)}))`) : this.in(id, p.port)));
        return `expression.pda(${this.acct(c.program)}, [${seeds.join(', ')}]${c.withBump ? `, ${this.in(id, 'bump')}` : ''})`;
      }
      case 'ixIntrospect': {
        const sys = this.acct(c.sysvar);
        const ix = this.numOrPort(id, 'index', c.index);
        switch (c.op ?? 'currentIndex') {
          case 'count':
            return `expression.instructionCount(${sys})`;
          case 'currentIndex':
            return `expression.currentInstructionIndex(${sys})`;
          case 'program':
            return `expression.instructionProgram(${sys}, ${ix})`;
          case 'accountCount':
            return `expression.instructionAccountCount(${sys}, ${ix})`;
          case 'dataLength':
            return `expression.instructionDataLength(${sys}, ${ix})`;
          case 'accountKey':
            return `expression.instructionAccount(${sys}, ${ix}, ${this.numOrPort(id, 'position', c.position)})`;
          case 'accountFlags':
            return `expression.instructionAccountFlags(${sys}, ${ix}, ${this.numOrPort(id, 'position', c.position)})`;
          default: {
            const off = this.numOrPort(id, 'offset', c.offset);
            if (c.readType === 'bytes') return `expression.instructionDataBytes(${sys}, ${ix}, ${off}, ${this.numOrPort(id, 'length', c.length)})`;
            return `expression.instructionData(${sys}, ${ix}, ${off}, ${str(c.readType ?? 'u64')})`;
          }
        }
      }
      case 'readBoundParam': {
        const off = this.src(id, 'offset') ? this.in(id, 'offset') : `${c.offset ?? 0}`;
        if (c.readType === 'bytes') return `expression.readBoundParamBytes(${off}, ${this.src(id, 'length') ? this.in(id, 'length') : `${c.length ?? 32}`})`;
        return `expression.readBoundParam(${off}, ${str(c.readType ?? 'u64')})`;
      }
      case 'readGrantState':
        return `expression.readGrantState(${c.offset ?? 0}, ${str(c.readType === 'bytes' ? 'u64' : (c.readType ?? 'u64'))})`;
      case 'grantMeta': {
        const fnMap = {
          owner: 'grantOwner',
          delegate: 'grantDelegate',
          caller: 'grantCaller',
          readySlot: 'grantReadySlot',
          expiryTs: 'grantExpiryTs',
          runsUsed: 'grantRunsUsed',
          maxRuns: 'grantMaxRuns',
        } as const;
        return `expression.${fnMap[c.grantField ?? 'caller']}()`;
      }
      case 'dutchBounty': {
        const rs = this.src(id, 'readySlot') ? `, ${this.in(id, 'readySlot')}` : '';
        return `expression.dutchBounty(${this.in(id, 'min')}, ${this.in(id, 'max')}, ${this.in(id, 'duration')}${rs})`;
      }
      case 'let':
      case 'captureReturnData':
        return `expression.variable(${str(this.nameFor(n))})`;
      default:
        return `/* ${n.kind} */ expression.u64(0)`;
    }
  }

  parts(n: StudioNode): string[] {
    return (n.config.parts ?? []).map((p: DataPartConfig) => {
      if (p.kind === 'literal') {
        this.helpers.add('hex');
        return `data.literal(hex(${str(p.hex)}))`;
      }
      return `data.encode(${str(p.encoding)}, ${this.in(n.id, p.port)})`;
    });
  }

  labelArg(n: StudioNode): string {
    const l = n.config.message || n.label;
    return l ? str(camelIdent(l, n.kind)) : '';
  }

  chain(start: string | undefined, indent: string): string[] {
    const out: string[] = [];
    let cur = start;
    const seen = new Set<string>();
    while (cur && !seen.has(cur)) {
      seen.add(cur);
      const n = this.idx.nodeById.get(cur);
      if (!n) break;
      const s = this.stmt(n, indent);
      if (s) out.push(s);
      cur = this.idx.controlOut.get(cur)?.get('next')?.toNode;
    }
    return out;
  }

  assignedVars(start: string | undefined): string[] {
    const out = new Set<string>();
    const visit = (s: string | undefined) => {
      let cur = s;
      const seen = new Set<string>();
      while (cur && !seen.has(cur)) {
        seen.add(cur);
        const n = this.idx.nodeById.get(cur);
        if (!n) break;
        if (n.kind === 'assign' && n.config.variable) {
          const v = this.idx.nodeById.get(n.config.variable);
          if (v?.config.name) out.add(v.config.name);
        }
        for (const p of ['then', 'else', 'body']) visit(this.idx.controlOut.get(cur)?.get(p)?.toNode);
        cur = this.idx.controlOut.get(cur)?.get('next')?.toNode;
      }
    };
    visit(start);
    return [...out];
  }

  block(steps: string[], indent: string): string {
    return steps.length === 0 ? '[]' : `[\n${steps.join(',\n')},\n${indent}]`;
  }

  stmt(n: StudioNode, indent: string): string | undefined {
    const c = n.config;
    const id = n.id;
    const inner = `${indent}  `;
    const label = this.labelArg(n);
    const L = label ? `, ${label}` : '';
    if (n.kind === 'entry') return undefined;
    if (isValueKind(n.kind)) {
      if (n.kind === 'captureReturnData') {
        const name = this.nameFor(n);
        return `${indent}step.captureReturnData(${str(name)}${c.expectedProgram ? `, { expectedProgram: ${this.acct(c.expectedProgram)} }` : ''})`;
      }
      const value = n.kind === 'let' ? this.in(id, 'value') : this.expr(n);
      const name = this.nameFor(n);
      return `${indent}step.let(${str(name)}, ${value}${L})`;
    }
    switch (n.kind) {
      case 'assign': {
        const v = c.variable ? this.idx.nodeById.get(c.variable) : undefined;
        return `${indent}step.assign(${str(v?.config.name ?? 'variable')}, ${this.in(id, 'value')}${L})`;
      }
      case 'require':
        return `${indent}step.require(${this.in(id, 'cond')}${L})`;
      case 'breakIf':
        return `${indent}step.breakIf(${this.in(id, 'cond')}${L})`;
      case 'revalidateAccount':
        return `${indent}step.revalidateAccount(${this.acct(c.account)}${L})`;
      case 'ifElse': {
        const outs = this.idx.controlOut.get(id);
        const thenSteps = this.chain(outs?.get('then')?.toNode, inner);
        const elseSteps = this.chain(outs?.get('else')?.toNode, inner);
        const cond = this.in(id, 'cond');
        if (elseSteps.length === 0) return `${indent}step.if(${cond}, ${this.block(thenSteps, indent)}${label ? `, { label: ${label} }` : ''})`;
        return `${indent}step.if(${cond}, ${this.block(thenSteps, indent)}, { else: ${this.block(elseSteps, indent)}${label ? `, label: ${label}` : ''} })`;
      }
      case 'forEach':
      case 'repeat': {
        const bodyStart = this.idx.controlOut.get(id)?.get('body')?.toNode;
        const body = this.chain(bodyStart, inner);
        const carry = this.assignedVars(bodyStart);
        const opts = [n.kind === 'repeat' ? `max: ${c.maxPasses ?? 1}` : '', carry.length ? `carry: [${carry.map(str).join(', ')}]` : '', label ? `label: ${label}` : ''].filter(Boolean);
        if (n.kind === 'forEach') return `${indent}step.forEach(${this.block(body, indent)}${opts.length ? `, { ${opts.join(', ')} }` : ''})`;
        return `${indent}step.repeat(${this.in(id, 'count')}, ${this.block(body, indent)}, { ${opts.join(', ')} })`;
      }
      case 'guardSignerGroup': {
        const fields = [
          `group: ${str(c.group ?? '')}`,
          `signer: ${this.acct(c.signer)}`,
          (c.allowed ?? []).length ? `allowed: [${(c.allowed ?? []).map((a) => this.acct(a)).join(', ')}]` : '',
          c.requireSortedUnique ? 'requireSortedUnique: true' : '',
          c.allowSignerWritable ? 'allowSignerWritable: true' : '',
          label ? `label: ${label}` : '',
        ].filter(Boolean);
        return `${indent}step.guardSignerGroup({\n${fields.map((f) => `${inner}${f},`).join('\n')}\n${indent}})`;
      }
      case 'writeGrantState':
        return `${indent}step.writeGrantState(${c.offset ?? 0}, ${str(c.readType === 'bytes' ? 'u64' : (c.readType ?? 'u64'))}, ${this.in(id, 'value')}${L})`;
      case 'invokeCpi':
      case 'invokeVaultSigned': {
        const isVault = n.kind === 'invokeVaultSigned';
        const accounts = (c.accounts ?? []).map((a) => {
          const flags = [
            a.signer ? 'signer: true' : '',
            a.vaultSigner ? 'vaultSigner: true' : '',
            a.writable ? 'writable: true' : '',
            a.dynamicWritable ? 'dynamicWritable: true' : '',
          ].filter(Boolean);
          return `${inner}  { account: ${this.acct(a.account)}${flags.length ? `, ${flags.join(', ')}` : ''} },`;
        });
        const fields = [
          `${inner}program: ${this.acct(c.program)},`,
          `${inner}accounts: [${accounts.length ? `\n${accounts.join('\n')}\n${inner}` : ''}],`,
          `${inner}data: [${this.parts(n).join(', ')}],`,
          c.group ? `${inner}accountGroup: ${str(c.group)},` : '',
          this.src(id, 'when') ? `${inner}when: ${this.in(id, 'when')},` : '',
          label ? `${inner}label: ${label},` : '',
        ].filter(Boolean);
        return `${indent}step.${isVault ? 'invokeVaultSigned' : 'invoke'}({${c.instruction ? ` // ${c.instruction}` : ''}\n${fields.join('\n')}\n${indent}})`;
      }
      case 'emit':
        return `${indent}step.emit([${this.parts(n).join(', ')}]${L})`;
      case 'setReturnData':
        return `${indent}step.setReturnData([${this.parts(n).join(', ')}]${L})`;
      default:
        return `${indent}// unsupported block: ${n.kind}`;
    }
  }

  accountSpec(a: StudioAccount): string {
    const f: string[] = [];
    if (a.signer) f.push('signer: true');
    if (a.vaultSigner) f.push('vaultSigner: true');
    if (a.writable) f.push('writable: true');
    if (a.dynamicWritable) f.push('dynamicWritable: true');
    if (a.strictReadonly) f.push('strictReadonly: true');
    if (a.executable) f.push('executable: true');
    if (a.address) f.push(`address: addressBytes(${str(a.address)})`);
    if (a.ownerA && a.ownerB) f.push(`owners: [addressBytes(${str(a.ownerA)}), addressBytes(${str(a.ownerB)})]`);
    else if (a.ownerA) f.push(`owner: addressBytes(${str(a.ownerA)})`);
    if (a.minDataLen > 0) f.push(`minDataLength: ${a.minDataLen}`);
    if (a.discHex) {
      this.helpers.add('hex');
      f.push(a.discOffset ? `discriminator: { offset: ${a.discOffset}, bytes: hex(${str(a.discHex)}) }` : `discriminator: hex(${str(a.discHex)})`);
    }
    if (!a.address && !a.ownerA && (a.executable || this.readAccounts.has(a.name))) f.push('unsafeUnpinned: true');
    return `{ ${f.join(', ')} }`;
  }

  inputSpec(type: string, maxLen?: number): string {
    return type === 'bytes' ? `{ type: 'bytes', maxLength: ${maxLen ?? 64} }` : `{ type: ${str(type)} }`;
  }
}

/** Generates `@jac0xb/ballista` SDK TypeScript reproducing `graph`. */
export function generateBallistaSdkCode(graph: StudioGraph, compile?: CompileResult): string {
  const result = compile ?? compileGraphToBvm2(graph);
  const gen = new Gen(graph);
  const entry = graph.nodes.find((n) => n.kind === 'entry');
  const steps = gen.chain(entry ? gen.idx.controlOut.get(entry.id)?.get('next')?.toNode : undefined, '    ');
  const fixed = graph.accounts.filter((a) => a.kind !== 'row');
  const rows = graph.accounts.filter((a) => a.kind === 'row');
  const fixedInputs = graph.inputs.filter((i) => i.kind !== 'row');
  const rowInputs = graph.inputs.filter((i) => i.kind === 'row');
  const accountLines = fixed.map((a) => `    ${key(a.name)}: ${gen.accountSpec(a)},${a.description ? ` // ${a.description}` : ''}`);
  const rowLines = rows.map((a) => `      ${key(a.name)}: ${gen.accountSpec(a)},`);
  const inputLines = fixedInputs.map((i) => `    ${key(i.name)}: ${gen.inputSpec(i.type, i.maxLen)},`);
  const rowInputLines = rowInputs.map((i) => `      ${key(i.name)}: ${gen.inputSpec(i.type, i.maxLen)},`);
  const meta = graph.meta;
  const ident = camelIdent(meta.name, 'template');
  const bytes = result.bytes?.length ?? 0;
  const isVault =
    graph.accounts.some((a) => a.vaultSigner) ||
    graph.nodes.some((n) => n.kind === 'invokeVaultSigned' || n.kind === 'readBoundParam' || n.kind === 'readGrantState' || n.kind === 'writeGrantState' || n.kind === 'grantMeta' || n.kind === 'dutchBounty') ||
    (((result.manifest?.capFlags ?? 0) & CAP_VAULT_FEATURE_MASK) !== 0);
  const usesBoundParams = graph.nodes.some((n) => n.kind === 'readBoundParam');
  const inline = !isVault && result.ok && bytes <= INLINE_COMFORT_BYTES;
  const requiredCaps = result.manifest ? (result.manifest.capFlags & CAP_SAFETY_MASK) >>> 0 : 0;
  const capsHex = `0x${requiredCaps.toString(16).padStart(8, '0')}`;

  const pcLines = graph.postConditions.map((pc) => {
    const acct = typeof pc.account === 'number' || /^\d+$/.test(String(pc.account)) ? String(pc.account) : str(String(pc.account));
    switch (pc.kind) {
      case 'solMinDelta':
      case 'solMaxDebit':
      case 'tokenMinDelta':
      case 'tokenMaxDebit':
        return `    postConditions.${pc.kind}(${acct}, ${bigLit(pc.amount)}),${pc.note ? ` // ${pc.note}` : ''}`;
      case 'tokenAuthorityUnchanged':
        return `    postConditions.tokenAuthorityUnchanged(${acct}),${pc.note ? ` // ${pc.note}` : ''}`;
      case 'accountOwnerIs':
        return `    postConditions.accountOwnerIs(${acct}, addressBytes(${str(pc.owner ?? '')})),`;
      case 'accountDataEq':
        gen.helpers.add('hex');
        return `    postConditions.accountDataEq(${acct}, ${pc.offset ?? 0}, hex(${str(pc.expectedHex ?? '')})),`;
    }
  });

  const accountBindings = fixed.map((a) => {
    const addr = a.address ? `addressBytes(${str(a.address)})` : a.vaultSigner && isVault ? 'VAULT_ADDRESS' : `ADDRESSES.${a.name}`;
    return `    ${key(a.name)}: { address: ${addr} },`;
  });
  const unpinnedFixed = fixed.filter((a) => !a.address && !(a.vaultSigner && isVault));
  const inputValues = fixedInputs.map((i) => `    ${key(i.name)}: ${i.type === 'bytes' ? 'new Uint8Array(0)' : i.type === 'pubkey' ? 'new Uint8Array(32)' : i.type === 'bool' ? 'false' : '0n'}, // TODO`);

  const imports = [
    'account',
    'addressBytes',
    'BALLISTA_PROGRAM_ADDRESS',
    isVault ? 'buildRunAsGrantInstruction' : inline ? 'buildRunInlineInstruction' : 'buildRunCheckedInstruction',
    'compileTemplate',
    'data',
    'defineTemplate',
    'expression',
    ...(graph.postConditions.length ? ['postConditions'] : []),
    'step',
    ...(isVault ? ['TEMPLATE_FLAG_IMMUTABLE'] : []),
  ];

  const out: string[] = [];
  out.push(`// ${meta.name}`);
  if (meta.description) out.push(`// ${meta.description}`);
  out.push('//');
  out.push(`// Generated by Ballista Studio${result.ok ? ` — ${bytes} B BVM2, payload hash ${result.payloadHashHex}` : ' — ⚠️ the graph does not compile yet'}.`);
  out.push(`import {\n${imports.map((i) => `  ${i},`).join('\n')}\n} from '@jac0xb/ballista';`);
  out.push('');
  out.push(`const hex = (value: string): Uint8Array<ArrayBuffer> => Uint8Array.from(value.match(/../g) ?? [], (byte) => Number.parseInt(byte, 16));`);
  out.push('');
  out.push(`export const ${ident} = defineTemplate({`);
  if (inputLines.length) out.push(`  inputs: {\n${inputLines.join('\n')}\n  },`);
  out.push(`  accounts: {\n${accountLines.join('\n')}\n  },`);
  if (rows.length) {
    out.push(`  batch: {\n    minIterations: ${meta.batchMinIterations},\n    maxIterations: ${meta.batchMaxIterations},\n    row: {\n${rowLines.join('\n')}\n    },${rowInputLines.length ? `\n    rowInputs: {\n${rowInputLines.join('\n')}\n    },` : ''}\n  },`);
  }
  if (graph.accountGroups.length) out.push(`  accountGroups: [${graph.accountGroups.map((g) => str(g.name)).join(', ')}],`);
  if (meta.emitEvent) out.push('  emitEvent: true,');
  out.push(`  steps: [\n${steps.join(',\n')}${steps.length ? ',' : ''}\n  ],`);
  out.push('});');
  out.push('');
  out.push(isVault ? `export const compiled = compileTemplate(${ident}, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });` : `export const compiled = compileTemplate(${ident});`);
  out.push('');
  if (result.ok) {
    out.push(`/** SHA-256 of the exact bytecode reviewed in Ballista Studio (${bytes} B). */`);
    out.push(`export const EXPECTED_PAYLOAD_HASH = hex('${result.payloadHashHex}');`);
    out.push(`/** Capability guarantees the run must carry (\`RunChecked.required_cap_flags\`). */`);
    out.push(`export const REQUIRED_CAP_FLAGS = ${capsHex};`);
    out.push('');
  }
  if (pcLines.length) {
    out.push('/** Lighthouse post-conditions attached as a caller trailer (checked after the run). */');
    out.push(`export const trailer = [\n${pcLines.join('\n')}\n];`);
    out.push('');
  }
  if (unpinnedFixed.length) {
    out.push('/** Runtime addresses for accounts the template does not pin. */');
    out.push(`declare const ADDRESSES: {\n${unpinnedFixed.map((a) => `  ${key(a.name)}: Uint8Array;`).join('\n')}\n};`);
    out.push('');
  }
  if (isVault) {
    out.push('/** Immutable policy template, Grant PDA, PolicyVault PDA, and delegate/keeper caller. */');
    out.push('declare const TEMPLATE_ADDRESS: Uint8Array;');
    out.push('declare const GRANT_ADDRESS: Uint8Array;');
    out.push('declare const VAULT_ADDRESS: Uint8Array;');
    out.push('declare const CALLER_ADDRESS: Uint8Array;');
    if (usesBoundParams) out.push('declare const BOUND_PARAMS: Uint8Array;');
    out.push('');
    const runFields = [
      '  compiled,',
      '  programAddress: addressBytes(BALLISTA_PROGRAM_ADDRESS),',
      '  templateAddress: TEMPLATE_ADDRESS,',
      '  grantAddress: GRANT_ADDRESS,',
      '  vaultAddress: VAULT_ADDRESS,',
      '  callerAddress: CALLER_ADDRESS,',
      usesBoundParams ? '  boundParams: BOUND_PARAMS,' : '',
      inputValues.length ? `  inputs: {\n${inputValues.join('\n')}\n  },` : '',
      `  accounts: {\n${accountBindings.join('\n')}\n  },`,
      rows.length ? '  batchRows: [], // one { accountName: { address } } object per row' : '',
      graph.accountGroups.length ? `  accountGroups: { ${graph.accountGroups.map((g) => `${key(g.name)}: []`).join(', ')} },` : '',
      pcLines.length ? '  postConditions: trailer,' : '',
    ].filter(Boolean);
    out.push('/** Executes this PolicyVault policy through an authorized Grant (`RunAsGrant`). */');
    out.push(`export const runInstruction = buildRunAsGrantInstruction({\n${runFields.join('\n')}\n});`);
  } else {
    if (!inline) out.push('/** Template PDA: getTemplateAddress(creator, templateId) after CreateTemplate. */\ndeclare const TEMPLATE_ADDRESS: Uint8Array;\n');
    const runFields = [
      '  compiled,',
      '  programAddress: addressBytes(BALLISTA_PROGRAM_ADDRESS),',
      ...(inline ? [] : ['  templateAddress: TEMPLATE_ADDRESS,', '  expectedPayloadHash: EXPECTED_PAYLOAD_HASH,', `  requiredCapFlags: ${result.ok ? 'REQUIRED_CAP_FLAGS' : '0'},`]),
      inputValues.length ? `  inputs: {\n${inputValues.join('\n')}\n  },` : '',
      `  accounts: {\n${accountBindings.join('\n')}\n  },`,
      rows.length ? '  batchRows: [], // one { accountName: { address } } object per row' : '',
      graph.accountGroups.length ? `  accountGroups: { ${graph.accountGroups.map((g) => `${key(g.name)}: []`).join(', ')} },` : '',
      pcLines.length ? '  postConditions: trailer,' : '',
    ].filter(Boolean);
    out.push(inline ? '/** Compact enough to ship inline — zero rent, no CreateTemplate. */' : '/** Pin the reviewed bytecode and its guarantees: the run fails if either differs. */');
    out.push(`export const runInstruction = ${inline ? 'buildRunInlineInstruction' : 'buildRunCheckedInstruction'}({\n${runFields.join('\n')}\n});`);
  }
  void BALLISTA_PROGRAM_ID;
  return `${out.join('\n')}\n`;
}
