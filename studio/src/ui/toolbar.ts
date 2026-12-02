/** Top toolbar: brand, library, history, layout, zoom, settings, theme and live status. */

import { emptyGraph } from '../graph/types.js';
import { LIBRARY_SECTIONS, TEMPLATE_LIBRARY } from '../templates/library.js';
import type { FlowCanvas } from './canvas.js';
import type { AppContext, Derived } from './context.js';
import { fmtInt, h } from './dom.js';
import { field, numberInput, textArea, textInput, toggle } from './fields.js';
import { icon, logo } from './icons.js';
import { openPopover } from './popover.js';
import type { ViewMode } from './query.js';
import { toast } from './toast.js';

const BADGE_CLASS: Record<string, string> = { SAFE: 'b-safe', TRAILER: 'b-trailer', INLINE: 'b-inline', VAULT: 'b-vault', 'RED FLAG': 'b-red' };
const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
export const MOD = isMac ? '⌘' : 'Ctrl';

export interface ToolbarHooks {
  toggleTheme: () => void;
  isDark: () => boolean;
  toggleLeft: () => void;
  toggleRight: () => void;
  showShortcuts: (anchor: HTMLElement) => void;
  getView: () => ViewMode;
  setView: (v: ViewMode) => void;
}

export function createToolbar(ctx: AppContext, canvas: FlowCanvas, hooks: ToolbarHooks): { el: HTMLElement; update: () => void; setDerived: (d: Derived) => void } {
  const { editor } = ctx;
  const tbtn = (iconName: string, title: string, onClick: (e: MouseEvent) => void, label?: string, cls = '') => h('button', { type: 'button', class: `tb-btn ${cls}`, title, 'aria-label': title, onClick }, icon(iconName, 16), label ? h('span', { class: 'tb-label' }, label) : null);

  const libBtn: HTMLButtonElement = tbtn(
    'library',
    'Template library',
    () =>
      openPopover(
        libBtn,
        (close) =>
          h(
            'div',
            { class: 'lib' },
            h('div', { class: 'lib-head' }, h('strong', null, 'Library'), h('span', { class: 'muted small' }, `${TEMPLATE_LIBRARY.length} templates`)),
            ...LIBRARY_SECTIONS.flatMap((section, si) => {
              const items = TEMPLATE_LIBRARY.filter((t) => t.section === section);
              if (!items.length) return [];
              return [
                h('div', { class: 'lib-section' }, h('span', { class: 'lib-section-num' }, String(si + 1).padStart(2, '0')), section),
                ...items.map((t) =>
                  h(
                    'button',
                    {
                      type: 'button',
                      class: ['lib-item', editor.graph.meta.id === t.id && 'current'],
                      onClick: () => {
                        close();
                        try {
                          editor.load(t.build(), { resetHistory: false, label: `Load ${t.title}` });
                          requestAnimationFrame(() => ctx.canvas.fitView());
                          toast(`Opened ${t.title}`, 'success', 1800);
                        } catch (e) {
                          toast(`Could not build template: ${e instanceof Error ? e.message : String(e)}`, 'error');
                        }
                      },
                    },
                    h('div', { class: 'lib-item-top' }, h('span', { class: 'lib-title' }, t.title), h('span', { class: `badge ${BADGE_CLASS[t.badge] ?? ''}` }, t.badge)),
                    h('div', { class: 'lib-summary' }, t.summary),
                    h('div', { class: 'lib-protocols' }, ...t.protocols.map((p) => h('span', { class: 'mini-chip' }, p))),
                  ),
                ),
              ];
            }),
          ),
        { width: 400, className: 'popover-lib' },
      ),
    'Library',
    'tb-lib',
  );
  libBtn.append(icon('chevronDown', 13, 'tb-caret'));

  const newBtn = tbtn(
    'file',
    'New empty template',
    () => {
      editor.load(emptyGraph(), { resetHistory: false, label: 'New template' });
      requestAnimationFrame(() => ctx.canvas.fitView(false));
      toast('New template. Undo to go back.', 'info', 2200);
    },
    'New',
  );
  const undoBtn = tbtn('undo', `Undo (${MOD}+Z)`, () => editor.undo());
  const redoBtn = tbtn('redo', `Redo (${MOD}+Shift+Z)`, () => editor.redo());
  const layoutBtn = tbtn(
    'layout',
    'Auto-layout (L)',
    () => {
      editor.autoLayout();
      requestAnimationFrame(() => ctx.canvas.fitView());
    },
    'Auto-layout',
  );
  const zoomLabel = h('button', { type: 'button', class: 'tb-btn tb-zoom mono', title: 'Reset zoom to 100%', onClick: () => ctx.canvas.setZoom(1) }, '100%');
  const zoomGroup = h('div', { class: 'tb-group' }, tbtn('zoomOut', 'Zoom out (−)', () => ctx.canvas.zoomBy(1 / 1.2)), zoomLabel, tbtn('zoomIn', 'Zoom in (+)', () => ctx.canvas.zoomBy(1.2)), tbtn('fit', 'Fit to view (F)', () => ctx.canvas.fitView()));

  const flowViewBtn = tbtn('flow', 'Flow view — linear-spine node & connector sheet', () => hooks.setView('flow'), 'Flow');
  const stackViewBtn = tbtn('stack', 'Stack view — wire-free vertical step blocks', () => hooks.setView('stack'), 'Stack');
  const viewToggle = h('div', { class: 'tb-group tb-view-toggle', role: 'group', 'aria-label': 'Editor view' }, flowViewBtn, stackViewBtn);

  const settingsBtn: HTMLButtonElement = tbtn(
    'settings',
    'Template settings',
    () =>
      openPopover(
        settingsBtn,
        () => {
          const m = editor.graph.meta;
          const rows = editor.graph.accounts.filter((a) => a.kind === 'row').length;
          return h(
            'div',
            { class: 'settings' },
            h('div', { class: 'lib-head' }, h('strong', null, 'Template')),
            field('Name', textInput({ fkey: 'meta:name', value: m.name, onInput: (v) => editor.setMeta({ name: v }, 'meta:name') }), null, { wide: true }),
            field('Description', textArea({ fkey: 'meta:desc', value: m.description, rows: 3, onInput: (v) => editor.setMeta({ description: v }, 'meta:desc') }), null, { wide: true }),
            toggle('Immutable', m.immutable, (v) => editor.setMeta({ immutable: v }), { title: 'Sets CAP_IMMUTABLE. The template can never be closed or replaced.' }),
            toggle('Emit BEV2 run event', m.emitEvent, (v) => editor.setMeta({ emitEvent: v }), { title: 'Logs a 48-byte BEV2 event on every run.' }),
            h(
              'div',
              { class: 'field-grid three' },
              field('Batch min', numberInput({ fkey: 'meta:bmin', value: m.batchMinIterations, min: 0, max: 255, onInput: (v) => editor.setMeta({ batchMinIterations: v }, 'meta:bmin') })),
              field('Batch max', numberInput({ fkey: 'meta:bmax', value: m.batchMaxIterations, min: 0, max: 255, onInput: (v) => editor.setMeta({ batchMaxIterations: v }, 'meta:bmax') })),
              field('Stride', h('span', { class: 'readonly-val mono' }, String(m.batchStride)), null, { title: 'Row accounts per iteration (read-only)' }),
            ),
            rows === 0 ? h('p', { class: 'muted small' }, 'Batching is off. Add a row account to turn it on.') : null,
          );
        },
        { width: 340, align: 'end' },
      ),
  );
  const themeBtn = tbtn('moon', 'Toggle light / dark theme', () => {
    hooks.toggleTheme();
    syncTheme();
  });
  const syncTheme = () => {
    themeBtn.replaceChildren(icon(hooks.isDark() ? 'sun' : 'moon', 16));
  };
  syncTheme();
  const keysBtn: HTMLButtonElement = tbtn('keyboard', 'Keyboard shortcuts', () => hooks.showShortcuts(keysBtn));

  const status = h('button', { type: 'button', class: 'status-pill pending', title: 'Compile status' }, h('span', { class: 'status-dot' }), h('span', { class: 'status-text' }, 'Compiling…'));
  let lastDerived: Derived | undefined;
  status.addEventListener('click', () => {
    const d = lastDerived;
    if (!d) return;
    const first = d.compile.errors.find((e) => e.nodeId);
    if (!d.compile.ok) {
      ctx.setRightTab('signing');
      if (first?.nodeId) ctx.canvas.focusNodes([first.nodeId]);
    } else ctx.setRightTab('bytecode');
  });

  const nameEl = h('span', { class: 'tb-name', title: 'Template name. Edit in settings.' });
  const docsHref =
    typeof location !== 'undefined' && /^https?:$/.test(location.protocol) && /\/studio\/?$/.test(location.pathname)
      ? location.pathname.replace(/\/studio\/?$/, '/')
      : null;
  const docsLink = docsHref
    ? h('a', { class: 'tb-btn', href: docsHref, title: 'Back to Ballista documentation', 'aria-label': 'Back to Ballista documentation' }, h('span', { class: 'tb-label' }, 'Docs'))
    : null;

  const el = h(
    'header',
    { class: 'toolbar' },
    h('div', { class: 'brand' }, logo(24), h('div', { class: 'brand-text' }, h('span', { class: 'brand-name' }, 'Ballista ', h('em', { class: 'brand-studio' }, 'Studio')), h('span', { class: 'brand-sub' }, 'BVM2 template editor'))),
    h('div', { class: 'tb-sep' }),
    tbtn('panelLeft', 'Toggle left panel', () => hooks.toggleLeft(), undefined, 'tb-panel'),
    libBtn,
    newBtn,
    nameEl,
    h('div', { class: 'tb-spacer' }),
    viewToggle,
    h('div', { class: 'tb-group' }, undoBtn, redoBtn),
    layoutBtn,
    zoomGroup,
    h('div', { class: 'tb-spacer' }),
    status,
    docsLink,
    settingsBtn,
    keysBtn,
    themeBtn,
    tbtn('panelRight', 'Toggle right panel', () => hooks.toggleRight(), undefined, 'tb-panel'),
  );

  canvas.onViewChange(() => {
    zoomLabel.textContent = `${Math.round(canvas.getZoom() * 100)}%`;
  });

  function update() {
    undoBtn.disabled = !editor.canUndo;
    redoBtn.disabled = !editor.canRedo;
    const labels = editor.historyLabels;
    undoBtn.title = labels.undo ? `Undo ${labels.undo} (${MOD}+Z)` : `Undo (${MOD}+Z)`;
    redoBtn.title = labels.redo ? `Redo ${labels.redo} (${MOD}+Shift+Z)` : `Redo (${MOD}+Shift+Z)`;
    nameEl.textContent = editor.graph.meta.name || 'Untitled';
    const curView = hooks.getView();
    flowViewBtn.classList.toggle('active', curView === 'flow');
    stackViewBtn.classList.toggle('active', curView === 'stack');
    flowViewBtn.setAttribute('aria-pressed', String(curView === 'flow'));
    stackViewBtn.setAttribute('aria-pressed', String(curView === 'stack'));
    zoomGroup.classList.toggle('hidden', curView === 'stack');
    layoutBtn.classList.toggle('hidden', curView === 'stack');
  }

  function setDerived(d: Derived) {
    lastDerived = d;
    const c = d.compile;
    const text = status.querySelector('.status-text')!;
    if (c.ok) {
      const cu = c.manifest?.worstCaseVmCu;
      const crit = d.report.counts.critical;
      status.className = `status-pill ${crit ? 'risky' : 'ok'}`;
      text.textContent = `${crit ? '▲' : '✓'} Verified · ${fmtInt(c.bytes?.length ?? 0)} B${cu !== undefined ? ` · ${fmtInt(cu)} CU` : ''}${crit ? ` · ${crit} critical` : ''}`;
      status.title = crit ? `Verifies, with ${crit} critical warning${crit === 1 ? '' : 's'}` : 'Compiles and verifies. Click for bytecode.';
    } else {
      status.className = 'status-pill bad';
      text.textContent = `✕ ${c.errors.length} error${c.errors.length === 1 ? '' : 's'}`;
      status.title = c.errors.map((e) => e.message).join('\n');
    }
  }

  update();
  return { el, update, setDerived };
}
