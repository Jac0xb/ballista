/** Ballista Studio application shell: layout, derived-result pipeline, shortcuts, theming. */

import type { CompileResult } from '../graph/compiler.js';
import type { NaturalLanguageReport } from '../nl/types.js';
import type { StudioEditor } from '../state/editor.js';
import { FlowCanvas } from './canvas.js';
import type { AppContext, Derived, DerivedListener, RightTab } from './context.js';
import { debounce, h, isTypingTarget, rafThrottle, storage } from './dom.js';
import { icon } from './icons.js';
import { createInspector } from './inspector.js';
import { createPalette } from './palette.js';
import { createRightPanel } from './panels/right.js';
import { closePopover, isPopoverOpen, openPopover } from './popover.js';
import { currentSearch, themeFromQuery, viewFromQuery, type ViewMode } from './query.js';
import { createSchemaPanel } from './schema.js';
import { StackView } from './stack.js';
import { toast } from './toast.js';
import { createToolbar, MOD } from './toolbar.js';

const THEME_KEY = 'ballista-studio-theme';
const LAYOUT_KEY = 'ballista-studio-layout';
const VIEW_KEY = 'ballista-studio-view';

function fallbackReport(error?: string): NaturalLanguageReport {
  return {
    title: '',
    ok: false,
    error,
    executiveSummary: '',
    signers: [],
    vaultSigners: [],
    vaultEligible: false,
    usesVaultFeatures: false,
    pinnedPrograms: [],
    unpinnedPrograms: [],
    payloadBytes: 0,
    executionMode: 'inline',
    executionModeLabel: '',
    immutable: false,
    mutability: 'unknown',
    preChecks: 0,
    postChecks: 0,
    capFlagsHex: '0x00000000',
    payloadHashHex: '',
    calleeSetHashHex: '',
    scorecard: [],
    squads: { status: 'CAUTION', requiredCapFlags: 0, requiredCapFlagsHex: '0x00000000', payloadHashHex: '', reasons: [] },
    warnings: [],
    walkthrough: [],
    accounts: [],
    postConditions: [],
    counts: { critical: 0, high: 0, medium: 0, info: 0 },
  };
}

function safeCompile(editor: StudioEditor): CompileResult {
  try {
    return editor.compile();
  } catch (e) {
    return {
      ok: false,
      nodePcMap: {},
      pcNodeMap: {},
      errors: [{ severity: 'error', message: `Internal compiler error: ${e instanceof Error ? e.message : String(e)}` }],
      warnings: [],
      naming: { fixedAccounts: [], rowAccounts: [], fixedInputs: [], rowInputs: [], groups: [], cpis: [], pcLabels: {} },
      templateFlags: 0,
      effectiveMinDataLen: {},
    };
  }
}

function computeDerived(editor: StudioEditor): Derived {
  const compile = safeCompile(editor);
  let report: NaturalLanguageReport;
  try {
    report = editor.report();
    if (!report || typeof report !== 'object') report = fallbackReport();
    report = { ...fallbackReport(), ...report, squads: { ...fallbackReport().squads, ...(report.squads ?? {}) }, counts: { ...fallbackReport().counts, ...(report.counts ?? {}) } };
  } catch (e) {
    report = fallbackReport(`Explainer error: ${e instanceof Error ? e.message : String(e)}`);
  }
  const criticalNodes = new Set<string>();
  const warnNodes = new Map<string, string[]>();
  for (const w of report.warnings) {
    for (const id of w.nodeIds ?? []) {
      if (w.severity === 'CRITICAL') criticalNodes.add(id);
      else if (w.severity === 'HIGH' || w.severity === 'MEDIUM') warnNodes.set(id, [...(warnNodes.get(id) ?? []), `${w.severity}: ${w.title.replace(/[`*]/g, '')}`]);
    }
  }
  const errorNodes = new Map<string, string[]>();
  for (const e of compile.errors) if (e.nodeId) errorNodes.set(e.nodeId, [...(errorNodes.get(e.nodeId) ?? []), e.message]);
  const compileWarnNodes = new Map<string, string[]>();
  for (const e of compile.warnings) if (e.nodeId) compileWarnNodes.set(e.nodeId, [...(compileWarnNodes.get(e.nodeId) ?? []), e.message]);
  return { version: editor.graphVersion, compile, report, criticalNodes, warnNodes, errorNodes, compileWarnNodes };
}

export function mountApp(root: HTMLElement, editor: StudioEditor): AppContext {
  // ---- theme
  // `?theme=light|dark` wins over the saved preference for this load (deep links, screenshots).
  let theme: 'dark' | 'light' = themeFromQuery(currentSearch()) ?? (storage.get(THEME_KEY) === 'dark' ? 'dark' : 'light');
  document.documentElement.dataset.theme = theme;
  let viewMode: ViewMode = viewFromQuery(currentSearch()) ?? (storage.get(VIEW_KEY) === 'stack' ? 'stack' : 'flow');

  const canvas = new FlowCanvas(editor);
  const stackView = new StackView(editor);
  const listeners = new Set<DerivedListener>();
  let derived = computeDerived(editor);
  let right: ReturnType<typeof createRightPanel> | undefined;

  const canvasProxy: AppContext['canvas'] = {
    fitView: (animate) => canvas.fitView(animate),
    focusNodes: (ids, options) => (viewMode === 'stack' ? stackView.focusNodes(ids, options) : canvas.focusNodes(ids, options)),
    zoomBy: (f) => canvas.zoomBy(f),
    setZoom: (z) => canvas.setZoom(z),
    getZoom: () => canvas.getZoom(),
    viewportCenter: () => canvas.viewportCenter(),
    clientToWorld: (x, y) => canvas.clientToWorld(x, y),
  };

  const ctx: AppContext = {
    editor,
    canvas: canvasProxy,
    derived: () => derived,
    onDerived: (fn) => listeners.add(fn),
    refreshDerived: () => {
      scheduleDerive.cancel();
      runDerive();
    },
    setRightTab: (t: RightTab) => {
      if (shell.classList.contains('right-collapsed')) toggleRight();
      right?.setTab(t);
    },
  };

  const setView = (next: ViewMode) => {
    if (viewMode === next) return;
    viewMode = next;
    storage.set(VIEW_KEY, next);
    applyView();
    toolbar.update();
  };
  const applyView = () => {
    canvas.root.classList.toggle('hidden', viewMode !== 'flow');
    stackView.setVisible(viewMode === 'stack');
    if (viewMode === 'flow') requestAnimationFrame(() => canvas.fitView(false));
  };

  const runDerive = () => {
    derived = computeDerived(editor);
    for (const fn of listeners) fn(derived);
  };
  const scheduleDerive = debounce(runDerive, 120);

  // ---- panels
  const toolbar = createToolbar(ctx, canvas, {
    toggleTheme: () => {
      theme = theme === 'dark' ? 'light' : 'dark';
      document.documentElement.dataset.theme = theme;
      storage.set(THEME_KEY, theme);
      canvas.refreshTheme();
    },
    isDark: () => theme === 'dark',
    toggleLeft: () => toggleLeft(),
    toggleRight: () => toggleRight(),
    showShortcuts: (anchor) => showShortcuts(anchor),
    getView: () => viewMode,
    setView,
  });
  const palette = createPalette(ctx);
  const schema = createSchemaPanel(ctx);
  const inspector = createInspector(ctx);
  right = createRightPanel(ctx, { toggleRight: () => toggleRight() });

  let leftTab: 'blocks' | 'schema' = 'blocks';
  const blocksTab = h('button', { type: 'button', class: 'tab active', role: 'tab', onClick: () => setLeftTab('blocks') }, icon('blocks', 14), h('span', { class: 'tab-label' }, 'Blocks'));
  const schemaTab = h('button', { type: 'button', class: 'tab', role: 'tab', title: 'Accounts & Inputs', 'aria-label': 'Accounts & Inputs', onClick: () => setLeftTab('schema') }, icon('database', 14), h('span', { class: 'tab-label' }, 'Schema'), h('span', { class: 'tab-badge info schema-count' }));
  const leftBody = h('div', { class: 'left-body' }, palette, schema.el);
  schema.el.classList.add('hidden');
  const setLeftTab = (t: 'blocks' | 'schema') => {
    leftTab = t;
    blocksTab.classList.toggle('active', t === 'blocks');
    schemaTab.classList.toggle('active', t === 'schema');
    palette.classList.toggle('hidden', t !== 'blocks');
    schema.el.classList.toggle('hidden', t !== 'schema');
    if (t === 'schema') schema.render();
  };
  const left = h('aside', { class: 'left-panel' }, h('div', { class: 'tabs left-tabs', role: 'tablist' }, blocksTab, schemaTab), leftBody);

  const leftResizer = h('div', { class: 'resizer resizer-left', title: 'Drag to resize. Double-click to collapse.', role: 'separator' });
  const rightResizer = h('div', { class: 'resizer resizer-right', title: 'Drag to resize. Double-click to collapse.', role: 'separator' });
  const rightExpandBtn = h(
    'button',
    {
      type: 'button',
      class: 'right-expand-btn',
      title: 'Expand right sidebar',
      'aria-label': 'Expand right sidebar',
      onClick: () => toggleRight(),
    },
    icon('chevronLeft', 14),
    h('span', { class: 'mono' }, 'Sign'),
  );
  const center = h('main', { class: 'center' }, canvas.root, stackView.root, inspector.el, rightExpandBtn);
  const main = h('div', { class: 'main' }, left, leftResizer, center, rightResizer, right.el);
  const shell = h('div', { class: 'app' }, toolbar.el, main);
  root.replaceChildren(shell);

  // ---- layout persistence & resizing
  const layout = (() => {
    try {
      return { left: 300, right: 440, leftCollapsed: false, rightCollapsed: false, ...(JSON.parse(storage.get(LAYOUT_KEY) ?? '{}') as object) } as { left: number; right: number; leftCollapsed: boolean; rightCollapsed: boolean };
    } catch {
      return { left: 300, right: 440, leftCollapsed: false, rightCollapsed: false };
    }
  })();
  const applyLayout = () => {
    shell.style.setProperty('--left-w', `${layout.left}px`);
    shell.style.setProperty('--right-w', `${layout.right}px`);
    shell.classList.toggle('left-collapsed', layout.leftCollapsed);
    shell.classList.toggle('right-collapsed', layout.rightCollapsed);
    shell.classList.toggle('right-wide', layout.right >= 600);
    storage.set(LAYOUT_KEY, JSON.stringify(layout));
  };
  const toggleLeft = () => {
    layout.leftCollapsed = !layout.leftCollapsed;
    applyLayout();
  };
  const toggleRight = () => {
    layout.rightCollapsed = !layout.rightCollapsed;
    applyLayout();
  };
  applyLayout();
  const bindResizer = (el: HTMLElement, side: 'left' | 'right') => {
    el.addEventListener('dblclick', () => (side === 'left' ? toggleLeft() : toggleRight()));
    el.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      el.setPointerCapture(e.pointerId);
      const startX = e.clientX;
      const start = side === 'left' ? layout.left : layout.right;
      const collapsed = side === 'left' ? layout.leftCollapsed : layout.rightCollapsed;
      shell.classList.add('resizing');
      const move = (ev: PointerEvent) => {
        const dx = ev.clientX - startX;
        const base = collapsed ? 0 : start;
        const w = side === 'left' ? base + dx : base - dx;
        if (side === 'left') {
          layout.leftCollapsed = w < 140;
          if (!layout.leftCollapsed) layout.left = Math.max(220, Math.min(560, w));
        } else {
          layout.rightCollapsed = w < 180;
          if (!layout.rightCollapsed) layout.right = Math.max(320, Math.min(820, w));
        }
        applyLayout();
      };
      const up = () => {
        shell.classList.remove('resizing');
        el.removeEventListener('pointermove', move);
        el.removeEventListener('pointerup', up);
        el.removeEventListener('pointercancel', up);
      };
      el.addEventListener('pointermove', move);
      el.addEventListener('pointerup', up);
      el.addEventListener('pointercancel', up);
    });
  };
  bindResizer(leftResizer, 'left');
  bindResizer(rightResizer, 'right');

  // ---- editor wiring
  const renderSchema = rafThrottle(() => {
    if (leftTab === 'schema') schema.render();
  });
  const renderInspector = rafThrottle(() => {
    inspector.render();
    canvas.setRightInset(inspector.el.classList.contains('shown') ? inspector.el.offsetWidth + 24 : 0);
  });
  const updateSchemaCount = () => {
    const g = editor.graph;
    const b = schemaTab.querySelector('.schema-count')!;
    b.textContent = String(g.accounts.length + g.inputs.length);
  };
  editor.subscribe((ev) => {
    toolbar.update();
    renderInspector();
    if (ev.type === 'selection') return;
    renderSchema();
    updateSchemaCount();
    if (ev.type === 'load') {
      scheduleDerive.cancel();
      runDerive();
    } else scheduleDerive();
  });

  listeners.add((d) => {
    canvas.setDerived(d);
    stackView.setDerived(d);
    toolbar.setDerived(d);
    right!.update(d);
    renderInspector();
  });

  // ---- keyboard shortcuts
  window.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey;
    const typing = isTypingTarget(e.target) || isTypingTarget(document.activeElement);
    const key = e.key.toLowerCase();
    if (e.key === 'Escape') {
      if (isPopoverOpen()) return;
      if (typing) {
        (document.activeElement as HTMLElement | null)?.blur();
        return;
      }
      editor.clearSelection();
      return;
    }
    if (mod && key === 'z' && !typing) {
      e.preventDefault();
      if (e.shiftKey) editor.redo();
      else editor.undo();
      return;
    }
    if (mod && key === 'y' && !typing) {
      e.preventDefault();
      editor.redo();
      return;
    }
    if (typing) return;
    if (mod && key === 'd') {
      e.preventDefault();
      const ids = editor.selection.nodeIds;
      if (ids.length === 1) editor.duplicateNode(ids[0]!);
      else if (ids.length > 1) toast('Select one block to duplicate', 'info', 1600);
      return;
    }
    if (mod && key === 'a') {
      e.preventDefault();
      editor.select(editor.graph.nodes.map((n) => n.id));
      return;
    }
    if (e.key === 'Delete' || e.key === 'Backspace') {
      const sel = editor.selection;
      if (sel.nodeIds.length) {
        e.preventDefault();
        const deletable = sel.nodeIds.filter((id) => editor.node(id)?.kind !== 'entry');
        if (deletable.length < sel.nodeIds.length) toast('The entry block stays', 'info', 1800);
        editor.deleteNodes(deletable);
      } else if (sel.edgeId) {
        e.preventDefault();
        editor.deleteEdge(sel.edgeId);
      }
      return;
    }
    if (mod) return;
    if (key === 'f') canvas.fitView();
    else if (key === 'l') {
      editor.autoLayout();
      requestAnimationFrame(() => canvas.fitView());
    } else if (e.key === '+' || e.key === '=') canvas.zoomBy(1.2);
    else if (e.key === '-' || e.key === '_') canvas.zoomBy(1 / 1.2);
    else if (e.key === '0') canvas.setZoom(1);
  });

  function showShortcuts(anchor: HTMLElement) {
    const rows: [string, string][] = [
      [`${MOD} Z`, 'Undo'],
      [`${MOD} ⇧ Z / ${MOD} Y`, 'Redo'],
      ['Del / ⌫', 'Delete selection'],
      [`${MOD} D`, 'Duplicate'],
      [`${MOD} A`, 'Select all'],
      ['⇧ click / ⇧ drag', 'Add to selection / box select'],
      ['Drag sheet · Space-drag', 'Pan'],
      ['Wheel / pinch', 'Zoom'],
      ['F · 0 · + · −', 'Fit · 100% · zoom'],
      ['L', 'Auto-layout'],
      ['Double-click title', 'Rename'],
      ['Esc', 'Clear selection'],
    ];
    openPopover(anchor, () => h('div', { class: 'shortcuts' }, h('div', { class: 'lib-head' }, h('strong', null, 'Shortcuts')), ...rows.map(([k, v]) => h('div', { class: 'sc-row' }, h('kbd', null, k), h('span', null, v)))), { width: 360, align: 'end' });
  }

  // ---- initial render
  canvas.refreshTheme();
  canvas.sync();
  applyView();
  toolbar.update();
  updateSchemaCount();
  right.setTab(((): RightTab => {
    const t = storage.get('ballista-studio-right-tab');
    return t === 'decode' || t === 'sdk' || t === 'bytecode' ? t : 'signing';
  })());
  for (const fn of listeners) fn(derived);
  window.addEventListener('blur', () => closePopover());
  return ctx;
}
