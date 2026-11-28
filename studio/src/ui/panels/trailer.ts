/** Interactive Lighthouse post-condition trailer builder. */

import { MAX_TRAILER_BYTES } from '../../bvm2/constants.js';
import { hexEncode, isHex } from '../../bvm2/crypto.js';
import type { StudioPostCondition, StudioPostConditionKind } from '../../graph/types.js';
import type { AppContext, Derived } from '../context.js';
import { h, richText } from '../dom.js';
import { addressHint, addressInput, field, fieldGrid, iconButton, numberInput, selectInput, textInput } from '../fields.js';
import { icon } from '../icons.js';
import { openMenu } from '../popover.js';
import { copyChip } from './report.js';

export const PC_KINDS: { value: StudioPostConditionKind; label: string; detail: string }[] = [
  { value: 'solMinDelta', label: 'SOL min delta', detail: 'Account’s lamports must increase by at least N.' },
  { value: 'solMaxDebit', label: 'SOL max debit', detail: 'Account may lose at most N lamports.' },
  { value: 'tokenMinDelta', label: 'Token min delta', detail: 'Token balance must increase by at least N.' },
  { value: 'tokenMaxDebit', label: 'Token max debit', detail: 'Token balance may drop by at most N.' },
  { value: 'tokenAuthorityUnchanged', label: 'Token authority unchanged', detail: 'Owner / delegate / close authority cannot change.' },
  { value: 'accountOwnerIs', label: 'Account owner is', detail: 'Account must end owned by a given program.' },
  { value: 'accountDataEq', label: 'Account data equals', detail: 'Bytes at an offset must equal an expected value.' },
];

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const U64_MAX = (1n << 64n) - 1n;

/** True if `text` is a decimal signed 64-bit integer. */
export function isI64(text: string | undefined): boolean {
  const t = (text ?? '').trim();
  if (!/^-?\d+$/.test(t)) return false;
  const v = BigInt(t);
  return v >= I64_MIN && v <= I64_MAX;
}

/** True if `text` is a decimal unsigned 64-bit integer. */
export function isU64(text: string | undefined): boolean {
  const t = (text ?? '').trim();
  if (!/^\d+$/.test(t)) return false;
  return BigInt(t) <= U64_MAX;
}

export function renderTrailerBuilder(ctx: AppContext, d: Derived): HTMLElement {
  const { editor } = ctx;
  const g = editor.graph;
  const fixed = g.accounts.filter((a) => a.kind === 'fixed');
  const bytes = d.compile.trailerBytes;
  const len = bytes?.length ?? 0;
  const explanations = d.report.postConditions;

  const row = (pc: StudioPostCondition, i: number) => {
    const k = (f: string) => `pc:${pc.id}:${f}`;
    const upd = (patch: Partial<StudioPostCondition>, key?: string) => editor.updatePostCondition(pc.id, patch, key ? k(key) : undefined);
    const isIdx = typeof pc.account === 'number' || /^\d+$/.test(String(pc.account));
    const acctSel = selectInput({
      fkey: k('account'),
      value: isIdx ? '#idx' : String(pc.account),
      options: [...fixed.map((a, j) => ({ value: a.name, label: `${a.name} (a${j})` })), { value: '#idx', label: 'Runtime account index…' }],
      onChange: (v) => upd({ account: v === '#idx' ? 0 : v }),
    });
    const fields: HTMLElement[] = [field('Account', isIdx ? h('div', { class: 'inline-pair' }, acctSel, numberInput({ fkey: k('idx'), value: Number(pc.account), min: 0, max: 63, title: 'Runtime account index', onInput: (v) => upd({ account: v }, 'idx') })) : acctSel)];
    if (pc.kind === 'solMinDelta' || pc.kind === 'solMaxDebit' || pc.kind === 'tokenMinDelta' || pc.kind === 'tokenMaxDebit') {
      const signed = pc.kind === 'solMinDelta' || pc.kind === 'tokenMinDelta';
      const ok = signed ? isI64(pc.amount) : isU64(pc.amount);
      fields.push(
        field(
          pc.kind.startsWith('sol') ? 'Amount (lamports)' : 'Amount (base units)',
          textInput({
            fkey: k('amount'),
            value: pc.amount,
            mono: true,
            invalid: !ok,
            placeholder: signed ? 'signed i64 (e.g. 1 or -5000)' : 'unsigned u64 (e.g. 1000000)',
            title: signed ? 'Signed i64 minimum delta — negative values allow a bounded decrease' : 'Unsigned u64 maximum debit',
            onInput: (v) => upd({ amount: v.trim() }, 'amount'),
          }),
          signed ? 'i64 · negative = may decrease by at most |N|' : 'u64',
        ),
      );
    }
    if (pc.kind === 'accountOwnerIs') fields.push(field('Owner program', addressInput({ fkey: k('owner'), value: pc.owner, onInput: (v) => upd({ owner: v.trim() }, 'owner') }), addressHint(pc.owner), { wide: true }));
    if (pc.kind === 'accountDataEq') {
      fields.push(
        field('Offset', numberInput({ fkey: k('offset'), value: pc.offset ?? 0, min: 0, max: 65535, onInput: (v) => upd({ offset: v }, 'offset') })),
        field('Expected bytes (hex)', textInput({ fkey: k('hex'), value: pc.expectedHex, mono: true, invalid: !!pc.expectedHex && !isHex(pc.expectedHex), onInput: (v) => upd({ expectedHex: v.trim() }, 'hex') }), '≤ 64 bytes', { wide: true }),
      );
    }
    const expl = explanations.find((e) => e.index === i);
    return h(
      'div',
      { class: 'pc-row' },
      h(
        'div',
        { class: 'pc-row-head' },
        h('span', { class: 'slot-chip mono' }, `#${i}`),
        selectInput({ fkey: k('kind'), value: pc.kind, className: 'pc-kind', options: PC_KINDS.map((x) => ({ value: x.value, label: x.label })), onChange: (v) => upd({ kind: v as StudioPostConditionKind }) }),
        expl ? h('span', { class: 'mini-chip mono', title: `${expl.wireKind} · ${expl.recordBytes} B record` }, `${expl.recordBytes} B`) : null,
        iconButton(icon('trash', 13), 'Remove post-condition', () => editor.removePostCondition(pc.id), { className: 'danger' }),
      ),
      fieldGrid(...fields),
      expl ? h('p', { class: 'pc-expl' }, h('span', null, ...richText(expl.text))) : null,
    );
  };

  const addBtn: HTMLButtonElement = h(
    'button',
    {
      type: 'button',
      class: 'btn btn-sm',
      onClick: () => openMenu(addBtn, PC_KINDS.map((x) => ({ label: x.label, detail: x.detail, onSelect: () => editor.addPostCondition(x.value) })), { width: 300 }),
    },
    icon('plus', 13),
    'Add post-condition',
    icon('chevronDown', 12),
  );
  const pct = Math.min(1, len / MAX_TRAILER_BYTES);
  return h(
    'section',
    { class: 'rcard rcard-trailer' },
    h('header', { class: 'rcard-head' }, h('h3', null, 'Post-conditions'), h('span', { class: 'count-chip' }, String(g.postConditions.length))),
    h('p', { class: 'muted small' }, 'Checked after the run. If one fails, the transaction reverts.'),
    ...g.postConditions.map(row),
    g.postConditions.length === 0 ? h('div', { class: 'empty-note' }, 'None yet. Cap SOL or token outflows, or pin final ownership.') : null,
    h('div', { class: 'pc-add' }, addBtn),
    h(
      'div',
      { class: 'trailer-out' },
      h('div', { class: 'meter-row' }, h('span', { class: 'small' }, 'Trailer size'), h('span', { class: 'mono small' }, `${len} / ${MAX_TRAILER_BYTES} B`)),
      h('div', { class: ['meter', pct > 0.9 && 'meter-hot'] }, h('div', { class: 'meter-fill', style: { width: `${pct * 100}%` } })),
      d.compile.trailerError ? h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, d.compile.trailerError)) : null,
      bytes && len ? copyChip('trailer hex', hexEncode(bytes), { short: true }) : null,
      bytes && len ? h('pre', { class: 'hex-block mono' }, hexEncode(bytes).replace(/(.{2})/g, '$1 ').trim()) : null,
    ),
  );
}
