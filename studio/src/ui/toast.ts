/** Minimal toast notification system. */

import { h } from './dom.js';
import { icon } from './icons.js';

export type ToastKind = 'info' | 'success' | 'error' | 'warn';

let host: HTMLElement | undefined;

function ensureHost(): HTMLElement {
  if (!host || !host.isConnected) {
    host = h('div', { class: 'toast-host', role: 'status', 'aria-live': 'polite' });
    document.body.appendChild(host);
  }
  return host;
}

export function toast(message: string, kind: ToastKind = 'info', ms = 3200): void {
  const root = ensureHost();
  const glyph = kind === 'success' ? 'check' : kind === 'error' ? 'alert' : kind === 'warn' ? 'shieldAlert' : 'info';
  const el = h('div', { class: `toast toast-${kind}` }, h('span', { class: 'toast-icon' }, icon(glyph, 15)), h('span', { class: 'toast-msg' }, message));
  const close = () => {
    el.classList.add('leaving');
    setTimeout(() => el.remove(), 220);
  };
  el.addEventListener('click', close);
  root.appendChild(el);
  while (root.children.length > 5) root.firstElementChild?.remove();
  requestAnimationFrame(() => el.classList.add('shown'));
  setTimeout(close, ms);
}
