/** Interactive Lighthouse post-condition trailer builder (collapsed accordion + click-to-edit rules). */

import { MAX_TRAILER_BYTES } from '../../bvm2/constants.js';
import { hexEncode, isHex } from '../../bvm2/crypto.js';
import type { StudioPostCondition, StudioPostConditionKind } from '../../graph/types.js';
import type { AppContext, Derived } from '../context.js';
import { h, richText } from '../dom.js';
import { addressHint, addressInput, field, fieldGrid, iconButton, numberInput, selectInput, textInput } from '../fields.js';
import { icon } from '../icons.js';
import { openMenu } from '../popover.js';
import { accordion, copyChip } from './report.js';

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

/** Newly added rule id so its edit drawer opens automatically on the next render. */
let pendingOpenPcId: string | undefined;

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

function isRuleInvalid(pc: StudioPostCondition): boolean {
  if (pc.kind === 'solMinDelta' || pc.kind === 'tokenMinDelta') return !isI64(pc.amount);
  if (pc.kind === 'solMaxDebit' || pc.kind === 'tokenMaxDebit') return !isU64(pc.amount);
  if (pc.kind === 'accountDataEq') return !!pc.expectedHex && !isHex(pc.expectedHex);
  return false;
}

export function renderTrailerBuilder(ctx: AppContext, d: Derived): HTMLElement {
  const { editor } = ctx;
  const g = editor.graph;
  const fixed = g.accounts.filter((a) => a.kind === 'fixed');
  const bytes = d.compile.trailerBytes;
  const len = bytes?.length ?? 0;
  const explanations = d.report.postConditions;
  const count = g.postConditions.length;

  const autoOpenId = pendingOpenPcId;
  pendingOpenPcId = undefined;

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
    const fields: HTMLElement[] = [
      field(
        'Account',
        isIdx
          ? h('div', { class: 'inline-pair' }, acctSel, numberInput({ fkey: k('idx'), value: Number(pc.account), min: 0, max: 63, title: 'Runtime account index', onInput: (v) => upd({ account: v }, 'idx') }))
          : acctSel,
      ),
    ];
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
    if (pc.kind === 'accountOwnerIs') {
      fields.push(field('Owner program', addressInput({ fkey: k('owner'), value: pc.owner, onInput: (v) => upd({ owner: v.trim() }, 'owner') }), addressHint(pc.owner), { wide: true }));
    }
    if (pc.kind === 'accountDataEq') {
      fields.push(
        field('Offset', numberInput({ fkey: k('offset'), value: pc.offset ?? 0, min: 0, max: 65535, onInput: (v) => upd({ offset: v }, 'offset') })),
        field('Expected bytes (hex)', textInput({ fkey: k('hex'), value: pc.expectedHex, mono: true, invalid: !!pc.expectedHex && !isHex(pc.expectedHex), onInput: (v) => upd({ expectedHex: v.trim() }, 'hex') }), '≤ 64 bytes', { wide: true }),
      );
    }
    const expl = explanations.find((e) => e.index === i);
    const kindMeta = PC_KINDS.find((x) => x.value === pc.kind);
    const invalid = isRuleInvalid(pc);
    const openByDefault = invalid || autoOpenId === pc.id;

    return h(
      'details',
      {
        class: ['pc-item', invalid && 'is-invalid'],
        open: openByDefault,
        dataset: { accKey: `pc:${pc.id}`, accForceOpen: openByDefault ? 'true' : 'false' },
      },
      h(
        'summary',
        { class: 'pc-item-head', title: 'Click to edit post-condition' },
        h('span', { class: 'slot-chip mono' }, `#${i}`),
        h(
          'span',
          { class: 'pc-item-summary' },
          ...(expl ? richText(expl.text) : [document.createTextNode(`${kindMeta?.label ?? pc.kind} on ${pc.account}`)]),
        ),
        h('span', { class: 'pc-item-edit mono' }, 'Edit'),
        iconButton(
          icon('trash', 12),
          'Remove post-condition',
          (e) => {
            e.preventDefault();
            e.stopPropagation();
            editor.removePostCondition(pc.id);
          },
          { className: 'danger pc-item-del' },
        ),
      ),
      h(
        'div',
        { class: 'pc-item-body' },
        h(
          'div',
          { class: 'pc-row-head' },
          selectInput({ fkey: k('kind'), value: pc.kind, className: 'pc-kind', options: PC_KINDS.map((x) => ({ value: x.value, label: x.label })), onChange: (v) => upd({ kind: v as StudioPostConditionKind }) }),
          expl ? h('span', { class: 'mini-chip mono', title: `${expl.wireKind} · ${expl.recordBytes} B record` }, `${expl.recordBytes} B`) : null,
        ),
        fieldGrid(...fields),
      ),
    );
  };

  const addBtn: HTMLButtonElement = h(
    'button',
    {
      type: 'button',
      class: 'btn btn-sm',
      onClick: () =>
        openMenu(
          addBtn,
          PC_KINDS.map((x) => ({
            label: x.label,
            detail: x.detail,
            onSelect: () => {
              pendingOpenPcId = editor.addPostCondition(x.value);
            },
          })),
          { width: 300 },
        ),
    },
    icon('plus', 13),
    'Add post-condition',
    icon('chevronDown', 12),
  );

  const summaryText = d.compile.trailerError
    ? 'Trailer error'
    : count === 0
      ? '0 attached'
      : `${count} attached${len ? ` · ${len} B` : ''}`;
  const summaryTone = d.compile.trailerError ? 'bad' : count > 0 ? 'ok' : 'muted';
  const hasError = Boolean(d.compile.trailerError);
  const openAccordion = count > 0 || hasError;

  return accordion(
    {
      key: 'trailer',
      title: 'Lighthouse Post-Conditions',
      summary: summaryText,
      summaryTone,
      open: openAccordion,
      forceOpen: hasError || Boolean(autoOpenId),
    },
    count === 0
      ? h('p', { class: 'muted small pc-empty-note' }, 'Checked after the run; any failure reverts. Cap SOL/token outflows or pin final ownership.')
      : h('div', { class: 'pc-list' }, ...g.postConditions.map(row)),
    h(
      'div',
      { class: 'pc-foot' },
      addBtn,
      count > 0 ? h('span', { class: ['mono small muted', len / MAX_TRAILER_BYTES > 0.9 && 'is-crit'] }, `${len} / ${MAX_TRAILER_BYTES} B`) : null,
    ),
    d.compile.trailerError ? h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, d.compile.trailerError)) : null,
    bytes && len ? h('div', { class: 'trailer-hex-wrap' }, copyChip('trailer hex', hexEncode(bytes), { short: true })) : null,
  );
}
