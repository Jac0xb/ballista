/** Anchored popovers / dropdown menus that close on outside click or Escape. */

import { type Child, h } from './dom.js';

let current: { el: HTMLElement; anchor: HTMLElement; close: () => void } | undefined;

export function closePopover(): void {
  current?.close();
}

export function isPopoverOpen(): boolean {
  return !!current;
}

export interface PopoverOptions {
  align?: 'start' | 'end';
  className?: string;
  width?: number;
  onClose?: () => void;
}

/** Opens (or toggles) a popover anchored under `anchor`. `build` receives a close callback. */
export function openPopover(anchor: HTMLElement, build: (close: () => void) => Child, options: PopoverOptions = {}): void {
  if (current && current.anchor === anchor) {
    current.close();
    return;
  }
  current?.close();
  const el = h('div', { class: ['popover', options.className], role: 'dialog' });
  if (options.width) el.style.width = `${options.width}px`;
  let closed = false;
  const onDown = (e: PointerEvent) => {
    const t = e.target as Node;
    if (!el.contains(t) && !anchor.contains(t)) close();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.stopPropagation();
      close();
      anchor.focus();
    }
  };
  const onResize = () => close();
  function close() {
    if (closed) return;
    closed = true;
    el.remove();
    anchor.classList.remove('active');
    document.removeEventListener('pointerdown', onDown, true);
    document.removeEventListener('keydown', onKey, true);
    window.removeEventListener('resize', onResize);
    if (current?.el === el) current = undefined;
    options.onClose?.();
  }
  const content = build(close);
  if (Array.isArray(content)) for (const c of content) el.append(c instanceof Node ? c : String(c ?? ''));
  else if (content instanceof Node) el.append(content);
  document.body.appendChild(el);
  anchor.classList.add('active');
  const r = anchor.getBoundingClientRect();
  const w = el.offsetWidth;
  let left = options.align === 'end' ? r.right - w : r.left;
  left = Math.max(8, Math.min(left, window.innerWidth - w - 8));
  el.style.left = `${left}px`;
  const top = r.bottom + 6;
  el.style.top = `${top}px`;
  el.style.maxHeight = `${Math.max(160, window.innerHeight - top - 12)}px`;
  document.addEventListener('pointerdown', onDown, true);
  document.addEventListener('keydown', onKey, true);
  window.addEventListener('resize', onResize);
  current = { el, anchor, close };
  requestAnimationFrame(() => el.classList.add('shown'));
}

export interface MenuItem {
  label: string;
  hint?: string;
  group?: string;
  badge?: { text: string; cls: string };
  detail?: string;
  onSelect: () => void;
  disabled?: boolean;
}

/** Convenience: a grouped menu popover. */
export function openMenu(anchor: HTMLElement, items: MenuItem[], options: PopoverOptions = {}): void {
  openPopover(
    anchor,
    (close) => {
      const out: HTMLElement[] = [];
      let lastGroup: string | undefined;
      for (const item of items) {
        if (item.group && item.group !== lastGroup) {
          out.push(h('div', { class: 'menu-group' }, item.group));
          lastGroup = item.group;
        }
        out.push(
          h(
            'button',
            {
              class: 'menu-item',
              type: 'button',
              disabled: item.disabled,
              onClick: () => {
                close();
                item.onSelect();
              },
            },
            h('span', { class: 'menu-item-main' }, h('span', { class: 'menu-item-label' }, item.label), item.badge ? h('span', { class: `badge ${item.badge.cls}` }, item.badge.text) : null, item.hint ? h('span', { class: 'menu-item-hint' }, item.hint) : null),
            item.detail ? h('span', { class: 'menu-item-detail' }, item.detail) : null,
          ),
        );
      }
      return h('div', { class: 'menu' }, out);
    },
    { ...options, className: ['popover-menu', options.className].filter(Boolean).join(' ') },
  );
}
