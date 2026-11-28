/** Left panel "Accounts & Inputs" tab: live schema editors for accounts, inputs and groups. */

import type { InputTypeName } from '../bvm2/constants.js';
import { isHex } from '../bvm2/crypto.js';
import type { StudioAccount, StudioInput } from '../graph/types.js';
import { ACCOUNT_PRESETS, knownProgram } from '../nl/registry.js';
import type { AppContext } from './context.js';
import { h, renderPreserving, shortAddr } from './dom.js';
import { addressHint, addressInput, field, fieldGrid, flagChip, iconButton, numberInput, selectInput, textInput } from './fields.js';
import { icon } from './icons.js';
import { openMenu } from './popover.js';

const INPUT_TYPES: InputTypeName[] = ['bool', 'u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'pubkey', 'bytes'];

const expanded = new Set<string>();

function accountFlags(a: StudioAccount): string[] {
  const f: string[] = [];
  if (a.signer) f.push('signer');
  if (a.vaultSigner) f.push('vault-signer');
  if (a.writable) f.push('writable');
  if (a.dynamicWritable) f.push('dyn-writable');
  if (a.strictReadonly) f.push('read-only');
  if (a.executable) f.push('program');
  return f;
}

export function createSchemaPanel(ctx: AppContext): { el: HTMLElement; render: () => void } {
  const { editor } = ctx;
  const el = h('div', { class: 'schema', dataset: { scrollKey: 'schema' } });

  const presetMenu = (anchor: HTMLElement, kind: 'fixed' | 'row') =>
    openMenu(
      anchor,
      ACCOUNT_PRESETS.map((p) => ({
        label: p.title,
        group: p.group,
        hint: (() => {
          const m = p.make();
          return m.address ? knownProgram(m.address)?.short ?? shortAddr(m.address) : m.ownerA ? `owner ${knownProgram(m.ownerA)?.short ?? shortAddr(m.ownerA)}` : undefined;
        })(),
        onSelect: () => {
          const { suggestedName, ...rest } = p.make();
          const id = editor.addAccount({ ...rest, name: suggestedName, kind });
          expanded.add(id);
        },
      })),
      { width: 320 },
    );

  const accountRow = (a: StudioAccount, list: StudioAccount[], i: number) => {
    const open = expanded.has(a.id);
    const k = (f: string) => `acct:${a.id}:${f}`;
    const upd = (patch: Partial<StudioAccount>, key?: string) => editor.updateAccount(a.id, patch, key ? k(key) : undefined);
    const discOk = !a.discHex || (isHex(a.discHex) && a.discHex.replace(/^0x/i, '').length <= 16);
    const flags = accountFlags(a);
    const known = a.address ? knownProgram(a.address) : undefined;
    const idx = editor.graph.accounts.indexOf(a);
    const head = h(
      'div',
      { class: 'srow-head' },
      h('button', { type: 'button', class: 'chev-btn', title: open ? 'Collapse' : 'Expand', 'aria-expanded': open ? 'true' : 'false', onClick: () => (open ? expanded.delete(a.id) : expanded.add(a.id), render()) }, icon(open ? 'chevronDown' : 'chevronRight', 14)),
      h('span', { class: 'slot-chip mono', title: a.kind === 'row' ? 'Row account slot (repeats per batch row)' : 'Fixed account slot' }, a.kind === 'row' ? `r${i}` : `a${i}`),
      textInput({ fkey: k('name'), value: a.name, className: 'name-input', placeholder: 'name', onInput: (v) => v.trim() && upd({ name: v.trim() }, 'name') }),
      h('span', { class: 'flag-mini' }, ...flags.map((f) => h('span', { class: `fm fm-${f}`, title: f }, f === 'signer' ? 'S' : f === 'vault-signer' ? 'VS' : f === 'writable' ? 'W' : f === 'dyn-writable' ? 'D' : f === 'read-only' ? 'R' : 'X'))),
      h(
        'span',
        { class: 'srow-actions' },
        iconButton(icon('arrowUp', 13), 'Move up', () => editor.moveAccount(a.id, -1), { disabled: idx <= 0 }),
        iconButton(icon('arrowDown', 13), 'Move down', () => editor.moveAccount(a.id, 1), { disabled: idx >= editor.graph.accounts.length - 1 }),
        iconButton(icon('trash', 13), `Remove ${a.name}`, () => editor.removeAccount(a.id), { className: 'danger' }),
      ),
    );
    const sub = known ? h('div', { class: 'srow-sub' }, `${known.name}`) : a.description && !open ? h('div', { class: 'srow-sub' }, a.description) : null;
    const body = open
      ? h(
          'div',
          { class: 'srow-body' },
          h(
            'div',
            { class: 'flag-row' },
            flagChip('signer', a.signer, (v) => upd({ signer: v }), { tone: 'amber', title: 'Must sign the transaction' }),
            flagChip('vault signer', !!a.vaultSigner, (v) => upd({ vaultSigner: v }), { tone: 'emerald', title: 'PolicyVault PDA signed via OP_INVOKE_VAULT_SIGNED (fixed account only)' }),
            flagChip('writable', a.writable, (v) => upd({ writable: v }), { tone: 'rose', title: 'Statically writable' }),
            flagChip('dyn-writable', a.dynamicWritable, (v) => upd({ dynamicWritable: v }), { tone: 'violet', title: 'Caller decides writability at run time' }),
            flagChip('strict read-only', a.strictReadonly, (v) => upd({ strictReadonly: v }), { tone: 'emerald', title: 'Must be passed read-only' }),
            flagChip('executable', a.executable, (v) => upd({ executable: v }), { tone: 'blue', title: 'Must be an executable program' }),
          ),
          field('Address pin', addressInput({ fkey: k('address'), value: a.address, placeholder: 'base58 address (optional)', onInput: (v) => upd({ address: v.trim() || undefined }, 'address') }), addressHint(a.address), { wide: true }),
          fieldGrid(
            field('Owner A', addressInput({ fkey: k('ownerA'), value: a.ownerA, placeholder: 'owner program', onInput: (v) => upd({ ownerA: v.trim() || undefined }, 'ownerA') }), addressHint(a.ownerA)),
            field('Owner B', addressInput({ fkey: k('ownerB'), value: a.ownerB, placeholder: 'alt owner', onInput: (v) => upd({ ownerB: v.trim() || undefined }, 'ownerB') }), a.ownerB && !a.ownerA ? h('span', { class: 'addr-hint bad' }, 'Owner B requires Owner A') : addressHint(a.ownerB)),
          ),
          fieldGrid(
            field('Min data len', numberInput({ fkey: k('minDataLen'), value: a.minDataLen, min: 0, max: 10_000_000, onInput: (v) => upd({ minDataLen: v }, 'minDataLen') })),
            field('Disc offset', numberInput({ fkey: k('discOffset'), value: a.discOffset, min: 0, max: 65535, onInput: (v) => upd({ discOffset: v }, 'discOffset') })),
          ),
          field('Discriminator (hex, ≤ 8 B)', textInput({ fkey: k('discHex'), value: a.discHex, mono: true, invalid: !discOk, placeholder: 'e.g. 22f123639d7ef4cd', onInput: (v) => upd({ discHex: v.trim() }, 'discHex') }), !discOk ? h('span', { class: 'addr-hint bad' }, '1–8 bytes of hex') : null, { wide: true }),
          field('Description', textInput({ fkey: k('description'), value: a.description, placeholder: 'What is this account?', onInput: (v) => upd({ description: v }, 'description') }), null, { wide: true }),
          h('div', { class: 'srow-foot' }, h('button', { type: 'button', class: 'btn btn-ghost btn-xs', onClick: () => upd({ kind: a.kind === 'row' ? 'fixed' : 'row' }) }, a.kind === 'row' ? 'Move to fixed accounts' : 'Move to batch rows'), a.preset ? h('span', { class: 'muted small' }, `preset: ${a.preset}`) : null),
        )
      : null;
    return h('div', { class: ['srow', 'acct-row', open && 'open', a.kind === 'row' && 'row-kind'], dataset: { id: a.id } }, head, sub, body);
  };

  const inputRow = (inp: StudioInput, i: number) => {
    const k = (f: string) => `input:${inp.id}:${f}`;
    const upd = (patch: Partial<StudioInput>, key?: string) => editor.updateInput(inp.id, patch, key ? k(key) : undefined);
    return h(
      'div',
      { class: 'srow input-row' },
      h(
        'div',
        { class: 'srow-head' },
        h('span', { class: 'slot-chip mono' }, inp.kind === 'row' ? `ri${i}` : `i${i}`),
        textInput({ fkey: k('name'), value: inp.name, className: 'name-input', onInput: (v) => v.trim() && upd({ name: v.trim() }, 'name') }),
        h('span', { class: 'type-badge mono' }, inp.type === 'bytes' ? `bytes≤${inp.maxLen ?? '?'}` : inp.type),
        h('span', { class: 'srow-actions' }, iconButton(icon(inp.kind === 'row' ? 'arrowUp' : 'arrowDown', 13), inp.kind === 'row' ? 'Make fixed input' : 'Make per-row input', () => upd({ kind: inp.kind === 'row' ? 'fixed' : 'row' })), iconButton(icon('trash', 13), `Remove ${inp.name}`, () => editor.removeInput(inp.id), { className: 'danger' })),
      ),
      h(
        'div',
        { class: 'input-meta' },
        selectInput({ fkey: k('type'), value: inp.type, className: 'type-select', title: 'Input type', options: INPUT_TYPES.map((t) => ({ value: t, label: t })), onChange: (v) => upd({ type: v as InputTypeName }) }),
        inp.type === 'bytes' ? numberInput({ fkey: k('maxLen'), value: inp.maxLen, min: 1, max: 1024, title: 'Max length (1..=1024 bytes)', onInput: (v) => upd({ maxLen: v }, 'maxLen') }) : null,
        textInput({ fkey: k('description'), value: inp.description, className: 'desc-input', placeholder: 'description (optional)', onInput: (v) => upd({ description: v }, 'description') }),
      ),
    );
  };

  const section = (title: string, count: number, actions: HTMLElement[], children: (HTMLElement | null)[], hint?: string) =>
    h('section', { class: 'schema-section' }, h('div', { class: 'schema-section-head' }, h('h3', null, title, h('span', { class: 'count-chip' }, String(count))), h('div', { class: 'schema-actions' }, ...actions)), hint ? h('p', { class: 'schema-hint' }, hint) : null, ...children);

  function render() {
    renderPreserving(el, () => {
      const g = editor.graph;
      const fixed = g.accounts.filter((a) => a.kind === 'fixed');
      const rows = g.accounts.filter((a) => a.kind === 'row');
      const fIn = g.inputs.filter((i) => i.kind === 'fixed');
      const rIn = g.inputs.filter((i) => i.kind === 'row');
      const addFixed = h('button', { type: 'button', class: 'btn btn-xs', onClick: () => expanded.add(editor.addAccount({ name: 'account', kind: 'fixed' })) }, icon('plus', 12), 'Add');
      const presetBtn: HTMLButtonElement = h('button', { type: 'button', class: 'btn btn-xs btn-ghost', onClick: () => presetMenu(presetBtn, 'fixed') }, 'Preset', icon('chevronDown', 12));
      const rowPresetBtn: HTMLButtonElement = h('button', { type: 'button', class: 'btn btn-xs btn-ghost', onClick: () => presetMenu(rowPresetBtn, 'row') }, 'Preset', icon('chevronDown', 12));
      const addRow = h('button', { type: 'button', class: 'btn btn-xs', onClick: () => expanded.add(editor.addAccount({ name: 'rowAccount', kind: 'row' })) }, icon('plus', 12), 'Add');
      return [
        section('Fixed accounts', fixed.length, [presetBtn, addFixed], fixed.length ? fixed.map((a, i) => accountRow(a, fixed, i)) : [h('div', { class: 'empty-note' }, 'No accounts. Add one or pick a preset.')]),
        section(
          'Batch row accounts',
          rows.length,
          rows.length ? [rowPresetBtn, addRow] : [],
          rows.length
            ? [
                h(
                  'div',
                  { class: 'batch-meta' },
                  field('Min rows', numberInput({ fkey: 'batch:min', value: g.meta.batchMinIterations, min: 0, max: g.meta.batchMaxIterations, onInput: (v) => editor.setMeta({ batchMinIterations: v }, 'meta:batchMin') })),
                  field('Max rows', numberInput({ fkey: 'batch:max', value: g.meta.batchMaxIterations, min: 1, max: 255, onInput: (v) => editor.setMeta({ batchMaxIterations: v }, 'meta:batchMax') })),
                  field('Stride', h('span', { class: 'readonly-val mono', title: 'Row accounts per iteration' }, String(g.meta.batchStride))),
                ),
                ...rows.map((a, i) => accountRow(a, rows, i)),
              ]
            : [
                h(
                  'div',
                  { class: 'enable-batch' },
                  h('div', null, h('strong', null, 'Batching is off.'), ' Row accounts repeat once per row and are read by For Each Row.'),
                  h('button', { type: 'button', class: 'btn btn-xs btn-primary', onClick: () => expanded.add(editor.addAccount({ name: 'rowAccount', kind: 'row' })) }, icon('plus', 12), 'Enable batch rows'),
                ),
              ],
        ),
        section('Fixed inputs', fIn.length, [h('button', { type: 'button', class: 'btn btn-xs', onClick: () => editor.addInput({ kind: 'fixed' }) }, icon('plus', 12), 'Add')], fIn.length ? fIn.map((x, i) => inputRow(x, i)) : [h('div', { class: 'empty-note' }, 'No caller inputs.')]),
        section('Row inputs', rIn.length, [h('button', { type: 'button', class: 'btn btn-xs', onClick: () => editor.addInput({ kind: 'row', name: 'rowInput' }) }, icon('plus', 12), 'Add')], rIn.length ? rIn.map((x, i) => inputRow(x, i)) : [h('div', { class: 'empty-note' }, 'Per-row inputs repeat once per batch row.')]),
        section(
          'Account groups',
          g.accountGroups.length,
          [h('button', { type: 'button', class: 'btn btn-xs', onClick: () => editor.addGroup('group') }, icon('plus', 12), 'Add')],
          g.accountGroups.length
            ? g.accountGroups.map((grp, i) =>
                h(
                  'div',
                  { class: 'srow group-row' },
                  h(
                    'div',
                    { class: 'srow-head' },
                    h('span', { class: 'slot-chip mono' }, `g${i}`),
                    textInput({ fkey: `grp:${grp.id}:name`, value: grp.name, className: 'name-input', onInput: (v) => v.trim() && editor.updateGroup(grp.id, { name: v.trim() }, `grp:${grp.id}:name`) }),
                    h('span', { class: 'srow-actions' }, iconButton(icon('trash', 13), `Remove ${grp.name}`, () => editor.removeGroup(grp.id), { className: 'danger' })),
                  ),
                  textInput({ fkey: `grp:${grp.id}:desc`, value: grp.description, className: 'desc-input', placeholder: 'description (optional)', onInput: (v) => editor.updateGroup(grp.id, { description: v }, `grp:${grp.id}:desc`) }),
                ),
              )
            : [h('div', { class: 'empty-note' }, 'Caller-sized account lists, such as a Jupiter route.')],
          'Forward a group only behind a Guard Signer Group scan.',
        ),
      ];
    });
  }
  render();
  return { el, render };
}
