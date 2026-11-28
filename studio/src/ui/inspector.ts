/** Floating node inspector drawer: edits every property of the single selected node. */

import type { DataEncodingName, ReadTypeName } from '../bvm2/constants.js';
import { isHex } from '../bvm2/crypto.js';
import {
  type AccountMetaField,
  blockDefinition,
  CATEGORY_INFO,
  type CpiAccountConfig,
  type DataPartConfig,
  type GrantMetaField,
  type IxIntrospectOp,
  type MathOp,
  type NodeConfig,
  type StudioGraph,
  type StudioNode,
  type ValueType,
} from '../graph/types.js';
import { INSTRUCTIONS_SYSVAR_ID } from '../bvm2/constants.js';
import { ACCOUNT_LAYOUTS, type AccountLayout } from '../nl/registry.js';
import type { AppContext } from './context.js';
import { parseDisassembly } from './disasm.js';
import { type Child, h, plainText, renderPreserving, richText } from './dom.js';
import { field, fieldGrid, flagChip, iconButton, numberInput, type SelectOption, selectInput, textArea, textInput, toggle } from './fields.js';
import { icon, KIND_GLYPH } from './icons.js';
import { COMPARE_OPS, MATH_OPS } from './summary.js';

const VALUE_TYPES: ValueType[] = ['bool', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bytes'];
const READ_TYPES: (ReadTypeName | 'bytes')[] = ['bool', 'u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bytes'];
const ENCODINGS: DataEncodingName[] = ['u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bool', 'bytes'];
const META_FIELDS: { value: AccountMetaField; label: string }[] = [
  { value: 'key', label: 'key (pubkey)' },
  { value: 'owner', label: 'owner (pubkey)' },
  { value: 'lamports', label: 'lamports (u64)' },
  { value: 'dataLen', label: 'data length (u64)' },
  { value: 'isEmpty', label: 'is empty (bool)' },
  { value: 'isWritable', label: 'is writable (bool)' },
  { value: 'loopIndex', label: 'loop index (u64)' },
  { value: 'groupLen', label: 'group length (u64)' },
];
const GRANT_META_FIELDS: { value: GrantMetaField; label: string }[] = [
  { value: 'owner', label: 'owner (pubkey)' },
  { value: 'delegate', label: 'delegate (pubkey)' },
  { value: 'caller', label: 'caller (pubkey)' },
  { value: 'readySlot', label: 'ready_slot (u64)' },
  { value: 'expiryTs', label: 'expiry_ts (i64)' },
  { value: 'runsUsed', label: 'runs_used (u64)' },
  { value: 'maxRuns', label: 'max_runs (u64)' },
];
const IX_OPS: { value: IxIntrospectOp; label: string }[] = [
  { value: 'count', label: 'instruction count' },
  { value: 'currentIndex', label: 'current index' },
  { value: 'program', label: 'program id of ix' },
  { value: 'accountCount', label: 'account count of ix' },
  { value: 'accountKey', label: 'account key at position' },
  { value: 'accountFlags', label: 'account flags at position' },
  { value: 'dataLength', label: 'data length of ix' },
  { value: 'read', label: 'read ix data' },
];

const LAYOUT_PREFIX: Record<string, string> = { splTokenAccount: 'TokenAccount', splMint: 'Mint' };
const layoutPrefix = (l: AccountLayout) => LAYOUT_PREFIX[l.key] ?? l.name.split(' ').pop() ?? l.key;
const hexOf = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');

function accountOptions(g: StudioGraph, filter?: (a: StudioGraph['accounts'][number]) => boolean): SelectOption[] {
  return g.accounts.filter((a) => !filter || filter(a)).map((a) => ({ value: a.name, label: a.name, group: a.kind === 'row' ? 'Row accounts' : 'Fixed accounts' }));
}

function candidateLayouts(g: StudioGraph, accountName: string | undefined): { layouts: AccountLayout[]; matched: boolean } {
  const a = g.accounts.find((x) => x.name === accountName);
  if (!a) return { layouts: [...ACCOUNT_LAYOUTS], matched: false };
  const disc = a.discHex && a.discOffset === 0 ? a.discHex.replace(/^0x/i, '').toLowerCase() : '';
  const owners = [a.ownerA, a.ownerB].filter((x): x is string => !!x);
  const hits = ACCOUNT_LAYOUTS.filter((l) => {
    if (disc && l.discriminator) return hexOf(l.discriminator) === disc;
    if (l.discriminator && disc === '' && owners.length === 0) return false;
    return owners.length > 0 && l.owners.some((o) => owners.includes(o)) && (!disc || !l.discriminator);
  });
  return hits.length ? { layouts: hits, matched: true } : { layouts: [...ACCOUNT_LAYOUTS], matched: false };
}

/** Node/prop pairs already auto-filled, so an explicit later change is never overridden. */
const autofilled = new Set<string>();

export function createInspector(ctx: AppContext): { el: HTMLElement; render: () => void } {
  const { editor } = ctx;

  /**
   * A reference picker that never dead-ends: with options it always shows a real value (an empty
   * required value is filled with the first option once); with none it offers a one-click create.
   */
  function refField(
    n: StudioNode,
    label: string,
    prop: keyof NodeConfig,
    options: SelectOption[],
    opts: { optional?: string; empty: string; create?: { label: string; run: () => string | undefined }; hint?: string },
  ): HTMLElement {
    const value = (n.config[prop] as string | undefined) ?? '';
    const set = (v: string | undefined) => editor.updateNode(n.id, { config: { [prop]: v } as Partial<NodeConfig> });
    if (options.length === 0) {
      return field(
        label,
        h(
          'div',
          { class: 'empty-ref' },
          h('span', null, opts.empty),
          opts.create
            ? h(
                'button',
                {
                  type: 'button',
                  class: 'btn btn-xs',
                  onClick: () => {
                    const v = opts.create!.run();
                    if (v !== undefined) set(v);
                    editor.select([n.id]);
                  },
                },
                icon('plus', 12),
                opts.create.label,
              )
            : null,
        ),
        null,
        { wide: true },
      );
    }
    let shown = value;
    if (!value && !opts.optional) {
      shown = options[0]!.value;
      const k = `${n.id}:${String(prop)}`;
      if (!autofilled.has(k)) {
        autofilled.add(k);
        queueMicrotask(() => {
          if (!editor.node(n.id)?.config[prop]) set(shown);
        });
      }
    }
    return field(label, selectInput({ fkey: `node:${n.id}:${String(prop)}`, value: shown, options, placeholder: opts.optional, onChange: (v) => set(v || undefined) }), opts.hint, { wide: true });
  }

  const createAccount = (partial: Parameters<typeof editor.addAccount>[0]) => {
    const id = editor.addAccount({ kind: 'fixed', ...partial });
    return editor.graph.accounts.find((a) => a.id === id)?.name;
  };

  const el = h('aside', { class: 'inspector', 'aria-label': 'Block inspector' });

  function render() {
    const sel = editor.selection.nodeIds;
    const node = sel.length === 1 ? editor.node(sel[0]!) : undefined;
    el.classList.toggle('shown', sel.length >= 1);
    if (sel.length > 1) {
      renderPreserving(el, () =>
        h(
          'div',
          { class: 'insp-card insp-multi' },
          h('div', { class: 'insp-head' }, h('div', { class: 'insp-title' }, h('strong', null, `${sel.length} blocks selected`), h('span', { class: 'muted small' }, 'Shift-click / Shift-drag to refine')), iconButton(icon('x', 14), 'Clear selection', () => editor.clearSelection())),
          h('div', { class: 'insp-actions' }, h('button', { type: 'button', class: 'btn btn-sm', onClick: () => ctx.canvas.focusNodes(sel) }, icon('target', 13), 'Frame'), h('button', { type: 'button', class: 'btn btn-sm btn-danger', onClick: () => editor.deleteNodes(sel) }, icon('trash', 13), 'Delete all')),
        ),
      );
      return;
    }
    if (!node) {
      el.replaceChildren();
      return;
    }
    renderPreserving(el, () => buildCard(node));
  }

  function buildCard(n: StudioNode): HTMLElement {
    const g = editor.graph;
    const key = (f: string) => `node:${n.id}:${f}`;
    const cfg = (patch: Partial<NodeConfig>, k?: string) => editor.updateNode(n.id, { config: patch }, k ? key(k) : undefined);
    const def = blockDefinition(n.kind);
    const d = ctx.derived();
    const errs = d.compile.errors.filter((e) => e.nodeId === n.id);
    const warns = d.compile.warnings.filter((e) => e.nodeId === n.id);
    const risks = d.report.warnings.filter((w) => w.nodeIds?.includes(n.id));
    const pcs = d.compile.nodePcMap[n.id] ?? [];
    const dis = parseDisassembly(d.compile.disassembly);
    const c = n.config;

    const body: Child[] = [];
    body.push(
      fieldGrid(
        field('Label', textInput({ fkey: key('label'), value: n.label, onInput: (v) => editor.updateNode(n.id, { label: v }, key('label')) }), null, { wide: true }),
      ),
      field('Comment', textArea({ fkey: key('comment'), value: n.comment, rows: 2, placeholder: 'Optional note', onInput: (v) => editor.updateNode(n.id, { comment: v }, key('comment')) }), null, { wide: true }),
    );
    const cfgEls = configEditor(n, g, cfg, key);
    if (cfgEls.length) body.push(h('div', { class: 'insp-section' }, h('div', { class: 'insp-section-title' }, 'Configuration'), ...cfgEls));

    if (errs.length || warns.length || risks.length) {
      body.push(
        h(
          'div',
          { class: 'insp-section' },
          h('div', { class: 'insp-section-title' }, 'Diagnostics'),
          ...errs.map((e) => h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, e.message))),
          ...warns.map((e) => h('div', { class: 'diag diag-warn' }, icon('alert', 13), h('span', null, e.message))),
          ...risks.map((w) => h('div', { class: `diag diag-${w.severity.toLowerCase()}`, title: plainText(w.detail) }, h('span', { class: `sev-chip sev-${w.severity.toLowerCase()}` }, w.severity), h('span', null, ...richText(w.title)))),
        ),
      );
    }
    if (n.kind !== 'entry') {
      body.push(
        h(
          'div',
          { class: 'insp-section' },
          h('div', { class: 'insp-section-title' }, 'Compiled bytecode', h('span', { class: 'count-chip' }, pcs.length ? `${pcs.length} instr` : '—')),
          pcs.length
            ? h(
                'div',
                { class: 'insp-pcs mono' },
                ...pcs.map((pc) =>
                  h(
                    'button',
                    { type: 'button', class: 'pc-line', title: 'Show in BVM2 Bytecode tab', onClick: () => ctx.setRightTab('bytecode') },
                    h('span', { class: 'pc-num' }, String(pc).padStart(4, '0')),
                    h('span', { class: 'pc-text' }, dis.byPc.get(pc) ?? ''),
                  ),
                ),
              )
            : h('div', { class: 'muted small' }, d.compile.ok ? 'No instructions. Inlined into its consumer, or unreachable.' : 'Fix compile errors to see bytecode.'),
        ),
      );
    }

    const cat = CATEGORY_INFO[n.category];
    return h(
      'div',
      { class: `insp-card cat-${n.category}` },
      h(
        'div',
        { class: 'insp-head' },
        h('span', { class: 'insp-glyph' }, KIND_GLYPH[n.kind]),
        h('div', { class: 'insp-title' }, h('strong', null, def?.title ?? 'When Run'), h('span', { class: 'muted small' }, `${cat.title} · `, h('span', { class: 'mono' }, def?.opcode ?? 'ENTRY'))),
        iconButton(icon('x', 14), 'Close inspector (Esc)', () => editor.clearSelection()),
      ),
      def ? h('p', { class: 'insp-desc' }, def.description) : h('p', { class: 'insp-desc' }, 'Every run starts here.'),
      h('div', { class: 'insp-body', dataset: { scrollKey: 'insp' } }, ...body),
      h(
        'div',
        { class: 'insp-actions' },
        h('button', { type: 'button', class: 'btn btn-sm', onClick: () => ctx.canvas.focusNodes([n.id]) }, icon('target', 13), 'Frame'),
        n.kind !== 'entry' ? h('button', { type: 'button', class: 'btn btn-sm', title: 'Duplicate (Ctrl/Cmd+D)', onClick: () => editor.duplicateNode(n.id) }, icon('duplicate', 13), 'Duplicate') : null,
        n.kind !== 'entry' ? h('button', { type: 'button', class: 'btn btn-sm btn-danger', title: 'Delete (Del)', onClick: () => editor.deleteNodes([n.id]) }, icon('trash', 13), 'Delete') : null,
      ),
    );
  }

  function partsEditor(n: StudioNode, cfg: (p: Partial<NodeConfig>, k?: string) => void, key: (f: string) => string, title: string): HTMLElement {
    const parts = n.config.parts ?? [];
    const set = (next: DataPartConfig[], k?: string) => cfg({ parts: next }, k);
    const nextPort = () => {
      const used = new Set(parts.filter((p) => p.kind === 'encoded').map((p) => (p as { port: string }).port));
      let i = 0;
      while (used.has(`p${i}`)) i += 1;
      return `p${i}`;
    };
    const rows = parts.map((p, i) => {
      const replace = (np: DataPartConfig, k?: string) => set(parts.map((x, j) => (j === i ? np : x)), k);
      const move = (delta: number) => {
        const j = i + delta;
        if (j < 0 || j >= parts.length) return;
        const next = [...parts];
        [next[i], next[j]] = [next[j]!, next[i]!];
        set(next);
      };
      const main =
        p.kind === 'literal'
          ? textInput({ fkey: key(`part${i}:hex`), value: p.hex, mono: true, invalid: p.hex !== '' && !isHex(p.hex), placeholder: 'hex bytes', onInput: (v) => replace({ ...p, hex: v.trim() }, `part${i}:hex`) })
          : h(
              'span',
              { class: 'part-enc' },
              selectInput({ fkey: key(`part${i}:enc`), value: p.encoding, className: 'enc-select', options: ENCODINGS.map((e) => ({ value: e, label: e })), onChange: (v) => replace({ ...p, encoding: v as DataEncodingName }) }),
              h('span', { class: 'port-chip mono', title: 'Wire a value into this input port on the block' }, `⟵ ${p.port}`),
            );
      return h(
        'div',
        { class: `part-row part-${p.kind}` },
        h('span', { class: 'part-kind' }, p.kind === 'literal' ? 'LIT' : 'ENC'),
        h('div', { class: 'part-main' }, main, textInput({ fkey: key(`part${i}:label`), value: p.label, placeholder: 'label', className: 'part-label', onInput: (v) => replace({ ...p, label: v || undefined }, `part${i}:label`) })),
        h('span', { class: 'part-actions' }, iconButton(icon('arrowUp', 12), 'Move up', () => move(-1), { disabled: i === 0 }), iconButton(icon('arrowDown', 12), 'Move down', () => move(1), { disabled: i === parts.length - 1 }), iconButton(icon('trash', 12), 'Remove part', () => set(parts.filter((_, j) => j !== i)), { className: 'danger' })),
      );
    });
    return h(
      'div',
      { class: 'parts-editor' },
      h('div', { class: 'field-label' }, title, h('span', { class: 'count-chip' }, String(parts.length))),
      ...rows,
      parts.length === 0 ? h('div', { class: 'muted small' }, 'No parts yet.') : null,
      h(
        'div',
        { class: 'parts-add' },
        h('button', { type: 'button', class: 'btn btn-xs', onClick: () => set([...parts, { kind: 'literal', hex: '00' }]) }, icon('plus', 12), 'Literal hex'),
        h('button', { type: 'button', class: 'btn btn-xs', onClick: () => set([...parts, { kind: 'encoded', encoding: 'u64', port: nextPort() }]) }, icon('plus', 12), 'Encoded value'),
      ),
    );
  }

  function cpiAccountsEditor(n: StudioNode, g: StudioGraph, cfg: (p: Partial<NodeConfig>, k?: string) => void, key: (f: string) => string): HTMLElement {
    const accts = n.config.accounts ?? [];
    const isVault = n.kind === 'invokeVaultSigned';
    const set = (next: CpiAccountConfig[]) => cfg({ accounts: next });
    const rows = accts.map((a, i) => {
      const replace = (np: CpiAccountConfig) => set(accts.map((x, j) => (j === i ? np : x)));
      const move = (delta: number) => {
        const j = i + delta;
        if (j < 0 || j >= accts.length) return;
        const next = [...accts];
        [next[i], next[j]] = [next[j]!, next[i]!];
        set(next);
      };
      return h(
        'div',
        { class: 'cpi-row' },
        h('span', { class: 'slot-chip mono' }, String(i)),
        selectInput({ fkey: key(`cpiacct${i}`), value: a.account, options: accountOptions(g), onChange: (v) => replace({ ...a, account: v }) }),
        flagChip('S', !!a.signer, (v) => replace({ ...a, signer: v, vaultSigner: v ? false : a.vaultSigner }), { tone: 'amber', title: 'Pass as signer' }),
        isVault ? flagChip('VS', !!a.vaultSigner, (v) => replace({ ...a, vaultSigner: v, signer: v ? false : a.signer }), { tone: 'emerald', title: 'Sign via PolicyVault PDA' }) : null,
        flagChip('W', !!a.writable, (v) => replace({ ...a, writable: v, dynamicWritable: v ? false : a.dynamicWritable }), { tone: 'rose', title: 'Pass as writable' }),
        flagChip('D', !!a.dynamicWritable, (v) => replace({ ...a, dynamicWritable: v, writable: v ? false : a.writable }), { tone: 'violet', title: 'Dynamic writable (caller decides)' }),
        h('span', { class: 'part-actions' }, iconButton(icon('arrowUp', 12), 'Move up', () => move(-1), { disabled: i === 0 }), iconButton(icon('arrowDown', 12), 'Move down', () => move(1), { disabled: i === accts.length - 1 }), iconButton(icon('trash', 12), 'Remove', () => set(accts.filter((_, j) => j !== i)), { className: 'danger' })),
      );
    });
    return h(
      'div',
      { class: 'parts-editor' },
      h('div', { class: 'field-label' }, 'CPI accounts (in order)', h('span', { class: 'count-chip' }, String(accts.length))),
      ...rows,
      h('div', { class: 'parts-add' }, h('button', { type: 'button', class: 'btn btn-xs', onClick: () => set([...accts, { account: g.accounts[0]?.name ?? '' }]) }, icon('plus', 12), 'Account')),
    );
  }

  function configEditor(n: StudioNode, g: StudioGraph, cfg: (p: Partial<NodeConfig>, k?: string) => void, key: (f: string) => string): HTMLElement[] {
    const c = n.config;
    const out: HTMLElement[] = [];
    type AcctKind = 'any' | 'program' | 'signer' | 'sysvar';
    const ACCT: Record<AcctKind, { filter?: (a: StudioGraph['accounts'][number]) => boolean; empty: string; create: { label: string; run: () => string | undefined } }> = {
      any: { empty: 'No accounts declared', create: { label: 'Add account', run: () => createAccount({ name: 'account' }) } },
      program: { filter: (a) => a.executable || !!a.address, empty: 'No program accounts', create: { label: 'Add program', run: () => createAccount({ name: 'program', executable: true, strictReadonly: true }) } },
      signer: { filter: (a) => a.signer || !!a.vaultSigner, empty: 'No signer or vault-signer accounts', create: { label: 'Add signer', run: () => createAccount({ name: 'signer', signer: true, strictReadonly: true }) } },
      sysvar: { filter: (a) => a.address === INSTRUCTIONS_SYSVAR_ID || /sysvar/i.test(a.name), empty: 'No Instructions sysvar account', create: { label: 'Add sysvar', run: () => createAccount({ name: 'instructionsSysvar', strictReadonly: true, address: INSTRUCTIONS_SYSVAR_ID, preset: 'instructionsSysvar' }) } },
    };
    const acctSelect = (label: string, prop: 'account' | 'program' | 'sysvar' | 'signer' | 'expectedProgram', opts: { kind?: AcctKind; optional?: string; hint?: string } = {}) => {
      const spec = ACCT[opts.kind ?? 'any'];
      return refField(n, label, prop, accountOptions(g, spec.filter), { optional: opts.optional, empty: spec.empty, create: spec.create, hint: opts.hint });
    };
    const groupOptions = g.accountGroups.map((x) => ({ value: x.name, label: x.name }));
    const createGroup = () => {
      const id = editor.addGroup('group');
      return editor.graph.accountGroups.find((x) => x.id === id)?.name;
    };
    const groupSelect = (label: string, optional: boolean) => refField(n, label, 'group', groupOptions, { optional: optional ? 'None' : undefined, empty: 'No account groups', create: { label: 'Add group', run: createGroup } });
    const rhsFields = () => {
      const wired = g.edges.some((e) => e.kind === 'data' && e.toNode === n.id && e.toPort === 'b');
      return h(
        'div',
        { class: ['rhs-box', wired && 'disabled'] },
        fieldGrid(
          field('Right-hand value', textInput({ fkey: key('rhsValue'), value: c.rhsValue, mono: true, placeholder: wired ? 'port b is wired' : 'e.g. 60', onInput: (v) => cfg({ rhsValue: v.trim() || undefined }, 'rhsValue') })),
          field('Display label', textInput({ fkey: key('rhsLabel'), value: c.rhsLabel, placeholder: 'e.g. 60 sec', onInput: (v) => cfg({ rhsLabel: v || undefined }, 'rhsLabel') })),
        ),
        h('div', { class: 'field-hint' }, wired ? 'Port b is wired, so these are ignored.' : 'Used while port b is unwired.'),
      );
    };
    const num = (label: string, prop: 'offset' | 'length' | 'index' | 'position' | 'maxPasses', min = 0, max = 65535, hint?: string) => field(label, numberInput({ fkey: key(prop), value: c[prop], min, max, onInput: (v) => cfg({ [prop]: v } as Partial<NodeConfig>, prop) }), hint);
    const readTypeSel = (allowBytes = true) =>
      field(
        'Read type',
        selectInput({ fkey: key('readType'), value: c.readType ?? 'u64', options: READ_TYPES.filter((t) => allowBytes || t !== 'bytes').map((t) => ({ value: t, label: t })), onChange: (v) => cfg({ readType: v as ReadTypeName | 'bytes', ...(v === 'bytes' && !c.length ? { length: 32 } : {}), fieldLabel: undefined }) }),
      );

    switch (n.kind) {
      case 'entry':
        out.push(h('div', { class: 'muted small' }, `${g.accounts.length} accounts · ${g.inputs.length} inputs · ${g.nodes.length - 1} blocks`));
        break;
      case 'loadInput':
        out.push(
          refField(n, 'Input', 'input', g.inputs.map((i) => ({ value: i.name, label: `${i.name} : ${i.type}${i.type === 'bytes' ? ` ≤ ${i.maxLen}` : ''}`, group: i.kind === 'row' ? 'Row inputs' : 'Fixed inputs' })), {
            empty: 'No inputs declared',
            create: {
              label: 'Add input',
              run: () => {
                const id = editor.addInput({ kind: 'fixed', name: 'amount' });
                return editor.graph.inputs.find((i) => i.id === id)?.name;
              },
            },
          }),
        );
        break;
      case 'const': {
        const vt = c.valueType ?? 'u64';
        out.push(
          field('Value type', selectInput({ fkey: key('valueType'), value: vt, options: VALUE_TYPES.map((t) => ({ value: t, label: t })), onChange: (v) => cfg({ valueType: v as ValueType, value: v === 'bool' ? 'true' : v === 'pubkey' ? '' : v === 'bytes' ? '' : '0' }) })),
          vt === 'bool'
            ? field('Value', selectInput({ fkey: key('value'), value: c.value === 'true' || c.value === '1' ? 'true' : 'false', options: [{ value: 'true', label: 'true' }, { value: 'false', label: 'false' }], onChange: (v) => cfg({ value: v }) }))
            : field('Value', textInput({ fkey: key('value'), value: c.value, mono: true, placeholder: vt === 'pubkey' ? 'base58 address' : vt === 'bytes' ? 'hex' : 'e.g. 1000000', onInput: (v) => cfg({ value: v.trim() }, 'value') }), vt === 'bytes' ? 'Hex bytes' : undefined, { wide: true }),
          field('Display text', textInput({ fkey: key('displayValue'), value: c.displayValue, placeholder: vt === 'u64' ? 'e.g. 0.5 SOL' : 'optional', onInput: (v) => cfg({ displayValue: v || undefined }, 'displayValue') }), 'Shown on the card instead of the raw value.', { wide: true }),
        );
        break;
      }
      case 'readAccount': {
        out.push(acctSelect('Account', 'account'));
        const { layouts, matched } = candidateLayouts(g, c.account);
        const opts: SelectOption[] = [];
        for (const l of layouts) for (const f of l.fields) opts.push({ value: `${l.key}|${f.name}`, label: `${f.name} @${f.offset} : ${f.type}${f.length ? `[${f.length}]` : ''}`, group: l.name });
        const cur = layouts.flatMap((l) => l.fields.map((f) => ({ l, f }))).find(({ l, f }) => f.offset === (c.offset ?? 0) && (c.fieldLabel === `${layoutPrefix(l)}.${f.name}` || (!c.fieldLabel && f.type === c.readType)));
        out.push(
          field(
            matched ? 'Known field' : 'Known field (all layouts)',
            selectInput({
              fkey: key('knownField'),
              value: cur ? `${cur.l.key}|${cur.f.name}` : '',
              placeholder: 'Custom offset',
              options: opts,
              onChange: (v) => {
                const [lk, fname] = v.split('|');
                const l = ACCOUNT_LAYOUTS.find((x) => x.key === lk);
                const f = l?.fields.find((x) => x.name === fname);
                if (!l || !f) return;
                cfg({ offset: f.offset, readType: f.type as ReadTypeName | 'bytes', ...(f.type === 'bytes' ? { length: f.length ?? 32 } : {}), fieldLabel: `${layoutPrefix(l)}.${f.name}` });
              },
            }),
            cur ? cur.f.description : matched ? undefined : 'No known layout for this account. Showing all.',
            { wide: true },
          ),
          fieldGrid(num('Offset', 'offset', 0, 10_000_000), readTypeSel()),
          c.readType === 'bytes' ? num('Length (bytes)', 'length', 1, 1024) : h('span'),
          field('Field label', textInput({ fkey: key('fieldLabel'), value: c.fieldLabel, placeholder: 'e.g. PriceUpdateV2.price', onInput: (v) => cfg({ fieldLabel: v || undefined }, 'fieldLabel') }), null, { wide: true }),
        );
        break;
      }
      case 'accountMeta':
        out.push(field('Field', selectInput({ fkey: key('field'), value: c.field ?? 'lamports', options: META_FIELDS, onChange: (v) => cfg({ field: v as AccountMetaField }) }), null, { wide: true }));
        if (c.field === 'groupLen') out.push(groupSelect('Group', false));
        else if (c.field !== 'loopIndex') out.push(acctSelect('Account', 'account'));
        break;
      case 'revalidateAccount':
        out.push(acctSelect('Account', 'account', { hint: 'Re-runs owner, length and discriminator checks here.' }));
        break;
      case 'readBytes':
        out.push(fieldGrid(num('Offset', 'offset', 0, 1024, 'Static when the dyn offset port is unwired'), readTypeSel(false)), field('Field label', textInput({ fkey: key('fieldLabel'), value: c.fieldLabel, placeholder: 'optional', onInput: (v) => cfg({ fieldLabel: v || undefined }, 'fieldLabel') }), null, { wide: true }));
        break;
      case 'sliceBytes':
        out.push(fieldGrid(num('Offset', 'offset', 0, 1024), num('Length', 'length', 0, 1024)));
        break;
      case 'math': {
        const op = (c.op as MathOp | undefined) ?? 'add';
        out.push(field('Operation', selectInput({ fkey: key('op'), value: op, options: MATH_OPS.map((m) => ({ value: m.value, label: m.label })), onChange: (v) => cfg({ op: v as MathOp }) }), null, { wide: true }));
        if (op === 'cast') out.push(field('Cast to', selectInput({ fkey: key('castTo'), value: c.castTo ?? 'u64', options: ['u64', 'i64', 'u128', 'i128'].map((t) => ({ value: t, label: t })), onChange: (v) => cfg({ castTo: v as NodeConfig['castTo'] }) })));
        if (op === 'mulDiv') out.push(field('Rounding', selectInput({ fkey: key('rounding'), value: c.rounding ?? 'down', options: [{ value: 'down', label: 'round down (floor)' }, { value: 'up', label: 'round up (ceil)' }], onChange: (v) => cfg({ rounding: v as 'down' | 'up' }) })));
        if (op === 'pow10') out.push(field('Result type', selectInput({ fkey: key('pow10Type'), value: c.pow10Type ?? 'u128', options: [{ value: 'u64', label: 'u64' }, { value: 'u128', label: 'u128' }], onChange: (v) => cfg({ pow10Type: v as 'u64' | 'u128' }) })));
        if (op === 'signedDelta') out.push(field('Delta type', selectInput({ fkey: key('deltaTarget'), value: c.deltaTarget ?? 'i64', options: [{ value: 'i64', label: 'i64' }, { value: 'i128', label: 'i128' }], onChange: (v) => cfg({ deltaTarget: v as 'i64' | 'i128' }) })));
        if (['add', 'sub', 'mul', 'div', 'rem', 'min', 'max', 'shl', 'shr', 'bitAnd', 'bitOr', 'bitXor', 'and', 'or'].includes(op)) out.push(rhsFields());
        break;
      }
      case 'compare':
        out.push(field('Comparison', selectInput({ fkey: key('op'), value: (c.op as string) ?? 'lte', options: COMPARE_OPS.map((o) => ({ value: o.value, label: o.label })), onChange: (v) => cfg({ op: v as NodeConfig['op'] }) }), null, { wide: true }), rhsFields());
        break;
      case 'clock':
        out.push(field('Field', selectInput({ fkey: key('clockField'), value: c.clockField ?? 'unixTimestamp', options: [{ value: 'slot', label: 'slot' }, { value: 'unixTimestamp', label: 'unix timestamp' }, { value: 'epoch', label: 'epoch' }], onChange: (v) => cfg({ clockField: v as NodeConfig['clockField'] }) }), 'Branching on the clock clears CAP_NO_CLOCK_BRANCH.', { wide: true }));
        break;
      case 'sha256':
        out.push(partsEditor(n, cfg, key, 'Preimage parts'));
        break;
      case 'emit':
        out.push(partsEditor(n, cfg, key, 'Log parts (first ≥ 4 literal bytes = tag)'));
        break;
      case 'setReturnData':
        out.push(partsEditor(n, cfg, key, 'Return data parts'));
        break;
      case 'verifyMerkle':
        out.push(field('Proof mode', selectInput({ fkey: key('merkleMode'), value: c.merkleMode ?? 'sorted', options: [{ value: 'sorted', label: 'sorted pairs' }, { value: 'positional', label: 'positional (index bits)' }], onChange: (v) => cfg({ merkleMode: v as 'sorted' | 'positional' }) }), null, { wide: true }));
        break;
      case 'derivePda':
        out.push(acctSelect('Program', 'program', { kind: 'program' }), toggle('Bump supplied as input (CREATE_PDA)', !!c.withBump, (v) => cfg({ withBump: v })), partsEditor(n, cfg, key, 'Seeds'));
        break;
      case 'ixIntrospect': {
        const op = (c.op as IxIntrospectOp | undefined) ?? 'count';
        out.push(acctSelect('Instructions sysvar', 'sysvar', { kind: 'sysvar' }), field('Query', selectInput({ fkey: key('op'), value: op, options: IX_OPS, onChange: (v) => cfg({ op: v as IxIntrospectOp }) }), null, { wide: true }));
        if (op !== 'count' && op !== 'currentIndex') out.push(num('Instruction index', 'index', 0, 255, 'Static unless the ix index port is wired'));
        if (op === 'accountKey' || op === 'accountFlags') out.push(num('Account position', 'position', 0, 255));
        if (op === 'read') out.push(fieldGrid(num('Data offset', 'offset', 0, 65535), readTypeSel()), c.readType === 'bytes' ? num('Length', 'length', 1, 1024) : h('span'));
        break;
      }
      case 'let':
        out.push(field('Variable name', textInput({ fkey: key('name'), value: c.name, mono: true, onInput: (v) => cfg({ name: v.trim() }, 'name') }), 'Carried across loop iterations automatically.', { wide: true }));
        break;
      case 'assign':
        out.push(
          refField(n, 'Variable', 'variable', g.nodes.filter((m) => m.kind === 'let').map((m) => ({ value: m.id, label: m.config.name ?? m.label })), {
            empty: 'No variables declared',
            create: { label: 'Add variable block', run: () => editor.addNode('let', n.x - 300, n.y) },
          }),
        );
        break;
      case 'require':
      case 'breakIf':
        out.push(field('Message', textInput({ fkey: key('message'), value: c.message, placeholder: n.kind === 'require' ? 'Why this must hold' : 'Why we stop', onInput: (v) => cfg({ message: v }, 'message') }), null, { wide: true }));
        break;
      case 'repeat':
        out.push(num('Max passes', 'maxPasses', 1, 255, 'Upper bound on the count input (1..=255).'));
        break;
      case 'forEach':
        out.push(h('div', { class: 'muted small' }, `Iterates ${g.meta.batchMinIterations}–${g.meta.batchMaxIterations} rows of ${g.meta.batchStride} row account(s). Configure rows in the Schema tab.`));
        break;
      case 'ifElse':
        out.push(h('div', { class: 'muted small' }, 'Wire a boolean into condition, then connect the then and else branches.'));
        break;
      case 'guardSignerGroup': {
        const allowed = new Set(c.allowed ?? []);
        out.push(
          groupSelect('Group to scan', false),
          acctSelect('Signer', 'signer', { kind: 'signer' }),
          h(
            'div',
            { class: 'field field-wide' },
            h('span', { class: 'field-label' }, 'Allowed writable accounts'),
            h('div', { class: 'chip-set' }, ...g.accounts.filter((a) => a.kind === 'fixed').map((a) => flagChip(a.name, allowed.has(a.name), (on) => cfg({ allowed: on ? [...allowed, a.name] : [...allowed].filter((x) => x !== a.name) }), { tone: 'emerald' }))),
          ),
          toggle('Require sorted & unique', !!c.requireSortedUnique, (v) => cfg({ requireSortedUnique: v })),
          toggle('Allow signer as writable', !!c.allowSignerWritable, (v) => cfg({ allowSignerWritable: v }), { tone: 'rose' }),
        );
        break;
      }
      case 'invokeCpi':
      case 'invokeVaultSigned':
        out.push(
          acctSelect('Program', 'program', { kind: 'program' }),
          fieldGrid(
            field('Instruction', textInput({ fkey: key('instruction'), value: c.instruction, placeholder: 'e.g. route', onInput: (v) => cfg({ instruction: v || undefined }, 'instruction') })),
            field('Forward group', selectInput({ fkey: key('group'), value: c.group, options: groupOptions, placeholder: 'None', onChange: (v) => cfg({ group: v || undefined }) })),
          ),
          cpiAccountsEditor(n, g, cfg, key),
          partsEditor(n, cfg, key, 'Instruction data parts'),
        );
        break;
      case 'readBoundParam':
        out.push(
          fieldGrid(num('Byte offset', 'offset', 0, 255, 'Offset inside RunAsGrant bound_params (0..=255)'), readTypeSel(true)),
          c.readType === 'bytes' ? num('Length (bytes)', 'length', 1, 256) : h('span'),
          field('Field label', textInput({ fkey: key('fieldLabel'), value: c.fieldLabel, placeholder: 'e.g. bound.perTxCap', onInput: (v) => cfg({ fieldLabel: v || undefined }, 'fieldLabel') }), null, { wide: true }),
        );
        break;
      case 'readGrantState':
        out.push(
          fieldGrid(num('State offset', 'offset', 0, 127, 'Offset inside grant.state (0..=127)'), readTypeSel(false)),
          field('Field label', textInput({ fkey: key('fieldLabel'), value: c.fieldLabel, placeholder: 'e.g. grant.spentInWindow', onInput: (v) => cfg({ fieldLabel: v || undefined }, 'fieldLabel') }), null, { wide: true }),
        );
        break;
      case 'writeGrantState':
        out.push(
          fieldGrid(num('State offset', 'offset', 0, 127, 'Offset inside grant.state (0..=127)'), readTypeSel(false)),
          field('Field label', textInput({ fkey: key('fieldLabel'), value: c.fieldLabel, placeholder: 'e.g. grant.spentInWindow', onInput: (v) => cfg({ fieldLabel: v || undefined }, 'fieldLabel') }), null, { wide: true }),
        );
        break;
      case 'grantMeta':
        out.push(
          field('Grant field', selectInput({ fkey: key('grantField'), value: c.grantField ?? 'caller', options: GRANT_META_FIELDS, onChange: (v) => cfg({ grantField: v as GrantMetaField }) }), 'Reads verified Grant header metadata during RunAsGrant.', { wide: true }),
        );
        break;
      case 'dutchBounty':
        out.push(h('div', { class: 'muted small' }, 'Linear Dutch-auction bounty: wire min, max, duration (slots), and optional readySlot (defaults to grant.ready_slot).'));
        break;
      case 'captureReturnData':
        out.push(acctSelect('Expected program', 'expectedProgram', { kind: 'program', optional: 'Any (last CPI)', hint: 'Pin the producer to rule out spoofed return data.' }));
        break;
      case 'select':
      case 'bytesLen':
        out.push(h('div', { class: 'muted small' }, 'No settings. Wire the input ports.'));
        break;
    }
    return out;
  }

  render();
  return { el, render };
}
