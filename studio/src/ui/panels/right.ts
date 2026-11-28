/** Right panel: Sign | Decode | SDK | Bytecode — with 1-click collapse toggle. */

import type { AppContext, Derived, RightTab } from '../context.js';
import { h, renderPreserving, storage } from '../dom.js';
import { icon } from '../icons.js';
import { renderBytecode } from './bytecode.js';
import { createDecodePanel } from './decode.js';
import { renderSdk } from './sdk.js';
import { renderSigning } from './signing.js';

export interface RightPanelHooks {
  toggleRight?: () => void;
}

const TABS: { id: RightTab; label: string; short: string; icon: string }[] = [
  { id: 'signing', label: 'Signing Preview', short: 'Sign', icon: 'eye' },
  { id: 'decode', label: 'Paste & Decode', short: 'Decode', icon: 'paste' },
  { id: 'sdk', label: 'TypeScript SDK', short: 'SDK', icon: 'code' },
  { id: 'bytecode', label: 'BVM2 Bytecode', short: 'Bytecode', icon: 'bytes' },
];

export function createRightPanel(ctx: AppContext, hooks: RightPanelHooks = {}): { el: HTMLElement; setTab: (t: RightTab) => void; update: (d: Derived) => void } {
  let tab: RightTab = (storage.get('ballista-studio-right-tab') as RightTab | null) ?? 'signing';
  if (!TABS.some((t) => t.id === tab)) tab = 'signing';
  const panes = new Map<RightTab, HTMLElement>();
  const rendered = new Map<RightTab, number>();
  const buttons = new Map<RightTab, HTMLButtonElement>();
  const badges = new Map<RightTab, HTMLElement>();
  const tabBar = h('div', { class: 'tabs right-tabs', role: 'tablist' });
  const body = h('div', { class: 'right-body' });

  for (const t of TABS) {
    const badge = h('span', { class: 'tab-badge' });
    badges.set(t.id, badge);
    const b = h(
      'button',
      { type: 'button', class: 'tab', role: 'tab', title: t.label, onClick: () => setTab(t.id) },
      icon(t.icon, 14),
      h('span', { class: 'tab-label tab-label-full' }, t.label),
      h('span', { class: 'tab-label tab-label-short' }, t.short),
      badge,
    );
    buttons.set(t.id, b);
    tabBar.append(b);
    const pane =
      t.id === 'decode'
        ? h('div', { class: 'pane pane-decode', dataset: { scrollKey: `pane-${t.id}` } }, createDecodePanel(ctx))
        : h('div', { class: `pane pane-${t.id}`, dataset: { scrollKey: `pane-${t.id}` } });
    panes.set(t.id, pane);
    body.append(pane);
  }

  if (hooks.toggleRight) {
    tabBar.append(
      h(
        'button',
        {
          type: 'button',
          class: 'tab-collapse',
          title: 'Collapse right sidebar',
          'aria-label': 'Collapse right sidebar',
          onClick: () => hooks.toggleRight?.(),
        },
        icon('chevronRight', 14),
      ),
    );
  }

  function renderPane(id: RightTab, d: Derived) {
    if (id === 'decode') return;
    const pane = panes.get(id)!;
    if (rendered.get(id) === d.version) return;
    rendered.set(id, d.version);
    const scope = `${id}:${ctx.editor.graph.meta.id || 'untitled'}`;
    renderPreserving(pane, () =>
      h(
        'div',
        { class: ['pane-inner', `pane-inner-${id}`], dataset: { accScope: scope } },
        ...(id === 'signing' ? renderSigning(ctx, d) : id === 'sdk' ? renderSdk(ctx, d) : renderBytecode(ctx, d)),
      ),
    );
  }

  function setTab(t: RightTab) {
    tab = t;
    storage.set('ballista-studio-right-tab', t);
    for (const [id, b] of buttons) {
      b.classList.toggle('active', id === t);
      b.setAttribute('aria-selected', id === t ? 'true' : 'false');
    }
    for (const [id, p] of panes) p.classList.toggle('active', id === t);
    renderPane(t, ctx.derived());
  }

  function update(d: Derived) {
    rendered.clear();
    renderPane(tab, d);
    const errs = d.compile.errors.length;
    const crit = d.report.counts.critical;
    const realWarn = d.report.counts.high + d.report.counts.medium;
    const sb = badges.get('signing')!;
    sb.textContent = errs ? String(errs) : crit ? String(crit) : realWarn ? String(realWarn) : '';
    sb.className = `tab-badge ${errs || crit ? 'bad' : realWarn ? 'warn' : ''}`;
    const bb = badges.get('bytecode')!;
    bb.textContent = errs ? '!' : '';
    bb.className = `tab-badge ${errs ? 'bad' : ''}`;
  }

  return { el: h('div', { class: 'right-panel' }, tabBar, body), setTab, update };
}
