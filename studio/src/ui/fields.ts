/** Form controls used by the schema editor, node inspector and trailer builder. */

import { isValidAddress } from '../bvm2/crypto.js';
import { knownProgram } from '../nl/registry.js';
import { type Child, h } from './dom.js';

export interface TextOpts {
  fkey: string;
  value: string | undefined;
  placeholder?: string;
  mono?: boolean;
  title?: string;
  invalid?: boolean;
  className?: string;
  onInput: (value: string) => void;
  onCommit?: (value: string) => void;
}

export function textInput(o: TextOpts): HTMLInputElement {
  const el = h('input', {
    type: 'text',
    class: ['field-input', o.mono && 'mono', o.invalid && 'invalid', o.className],
    value: o.value ?? '',
    placeholder: o.placeholder ?? '',
    title: o.title,
    spellcheck: false,
    autocomplete: 'off',
    dataset: { fkey: o.fkey },
  });
  el.addEventListener('input', () => o.onInput(el.value));
  if (o.onCommit) {
    el.addEventListener('change', () => o.onCommit!(el.value));
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') el.blur();
    });
  }
  return el;
}

export function textArea(o: TextOpts & { rows?: number }): HTMLTextAreaElement {
  const el = h('textarea', {
    class: ['field-input', 'field-textarea', o.mono && 'mono', o.invalid && 'invalid', o.className],
    placeholder: o.placeholder ?? '',
    rows: String(o.rows ?? 2),
    spellcheck: false,
    dataset: { fkey: o.fkey },
  });
  el.value = o.value ?? '';
  el.addEventListener('input', () => o.onInput(el.value));
  return el;
}

export interface NumberOpts {
  fkey: string;
  value: number | undefined;
  min?: number;
  max?: number;
  step?: number;
  placeholder?: string;
  title?: string;
  onInput: (value: number) => void;
}

export function numberInput(o: NumberOpts): HTMLInputElement {
  const el = h('input', {
    type: 'number',
    class: 'field-input mono num',
    value: o.value === undefined || Number.isNaN(o.value) ? '' : String(o.value),
    min: o.min !== undefined ? String(o.min) : undefined,
    max: o.max !== undefined ? String(o.max) : undefined,
    step: String(o.step ?? 1),
    placeholder: o.placeholder ?? '',
    title: o.title,
    dataset: { fkey: o.fkey },
  });
  el.addEventListener('input', () => {
    if (el.value.trim() === '') return;
    const n = Number(el.value);
    if (!Number.isFinite(n)) return;
    let v = Math.trunc(n);
    if (o.min !== undefined) v = Math.max(o.min, v);
    if (o.max !== undefined) v = Math.min(o.max, v);
    o.onInput(v);
  });
  return el;
}

export interface SelectOption {
  value: string;
  label: string;
  group?: string;
  disabled?: boolean;
}

export interface SelectOpts {
  fkey: string;
  value: string | undefined;
  options: SelectOption[];
  placeholder?: string;
  title?: string;
  className?: string;
  onChange: (value: string) => void;
}

export function selectInput(o: SelectOpts): HTMLSelectElement {
  const el = h('select', { class: ['field-input', 'field-select', o.className], title: o.title, dataset: { fkey: o.fkey } });
  const value = o.value ?? '';
  if (o.placeholder !== undefined) el.append(h('option', { value: '' }, o.placeholder));
  let present = value === '' && o.placeholder !== undefined;
  const groups = new Map<string, HTMLOptGroupElement>();
  for (const opt of o.options) {
    const optionEl = h('option', { value: opt.value, disabled: opt.disabled }, opt.label);
    if (opt.value === value) present = true;
    if (opt.group) {
      let g = groups.get(opt.group);
      if (!g) {
        g = h('optgroup', { label: opt.group });
        groups.set(opt.group, g);
        el.append(g);
      }
      g.append(optionEl);
    } else el.append(optionEl);
  }
  if (!present && value !== '') el.append(h('option', { value }, `${value} (missing)`));
  el.value = value;
  el.addEventListener('change', () => o.onChange(el.value));
  return el;
}

export function toggle(label: string, checked: boolean, onChange: (v: boolean) => void, opts: { title?: string; fkey?: string; small?: boolean; tone?: string } = {}): HTMLLabelElement {
  const input = h('input', { type: 'checkbox', checked, dataset: opts.fkey ? { fkey: opts.fkey } : undefined });
  input.addEventListener('change', () => onChange(input.checked));
  return h('label', { class: ['toggle', opts.small && 'toggle-sm', opts.tone && `tone-${opts.tone}`, checked && 'on'], title: opts.title }, input, h('span', { class: 'toggle-track' }, h('span', { class: 'toggle-thumb' })), h('span', { class: 'toggle-label' }, label));
}

/** Pill-style flag chip toggle (used for account flags). */
export function flagChip(label: string, on: boolean, onChange: (v: boolean) => void, opts: { title?: string; tone?: string; fkey?: string } = {}): HTMLButtonElement {
  return h(
    'button',
    {
      type: 'button',
      class: ['flag-chip', on && 'on', opts.tone && `tone-${opts.tone}`],
      title: opts.title,
      'aria-pressed': on ? 'true' : 'false',
      dataset: opts.fkey ? { fkey: opts.fkey } : undefined,
      onClick: () => onChange(!on),
    },
    label,
  );
}

export function field(label: string, control: Child, hint?: Child, opts: { wide?: boolean; inline?: boolean; title?: string } = {}): HTMLElement {
  return h('label', { class: ['field', opts.wide && 'field-wide', opts.inline && 'field-inline'], title: opts.title }, h('span', { class: 'field-label' }, label), control, hint ? h('span', { class: 'field-hint' }, hint) : null);
}

export function fieldGrid(...children: Child[]): HTMLElement {
  return h('div', { class: 'field-grid' }, ...children);
}

/** Validity + known-program hint for a base58 address. */
export function addressHint(value: string | undefined): HTMLElement | null {
  const v = (value ?? '').trim();
  if (!v) return null;
  if (!isValidAddress(v)) return h('span', { class: 'addr-hint bad' }, '✕ not a valid 32-byte base58 address');
  const known = knownProgram(v);
  return h('span', { class: 'addr-hint ok' }, known ? `✓ ${known.name}` : '✓ valid address');
}

export function addressInput(o: TextOpts): HTMLElement {
  const v = (o.value ?? '').trim();
  const input = textInput({ ...o, mono: true, invalid: v !== '' && !isValidAddress(v) });
  return input;
}

export function iconButton(iconEl: Element, title: string, onClick: (e: MouseEvent) => void, opts: { className?: string; disabled?: boolean; label?: string } = {}): HTMLButtonElement {
  return h('button', { type: 'button', class: ['icon-btn', opts.className], title, 'aria-label': title, disabled: opts.disabled, onClick }, iconEl, opts.label ? h('span', { class: 'icon-btn-label' }, opts.label) : null);
}

export function button(label: Child, onClick: (e: MouseEvent) => void, opts: { className?: string; title?: string; disabled?: boolean; icon?: Element } = {}): HTMLButtonElement {
  return h('button', { type: 'button', class: ['btn', opts.className], title: opts.title, disabled: opts.disabled, onClick }, opts.icon ?? null, h('span', null, label));
}
