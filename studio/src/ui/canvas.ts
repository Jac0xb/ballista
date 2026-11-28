/**
 * The flowchart canvas: pan/zoom viewport, incrementally-rendered node cards, SVG Bézier edges,
 * drag-to-move (with marquee multi-select), drag-to-connect, minimap and coordinate HUD.
 */

import { computeStepNumbers, estimateNodeSize, graphBounds } from '../graph/layout.js';
import type { NodeKind, StudioEdge, StudioGraph, StudioNode } from '../graph/types.js';
import type { StudioEditor } from '../state/editor.js';
import type { CanvasApi, Derived } from './context.js';
import { h, rafThrottle, s } from './dom.js';
import { icon } from './icons.js';
import { buildNode, CONTROL_IN_X, CONTROL_OUT_X, nodeSignature, offsetWithin, portKey } from './nodeview.js';
import { buildSummaryCtx } from './summary.js';
import { toast } from './toast.js';

export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 2.5;
const GRID = 22;
/** Fit-to-view padding (px) and zoom ceiling: small starter diagrams open at ~75–100%, never blown up. */
export const FIT_PAD = 36;
export const FIT_MAX_ZOOM = 1.15;
export const BLOCK_MIME = 'application/x-ballista-block';

interface NodeView {
  id: string;
  el: HTMLElement;
  sig: string;
  ports: Map<string, HTMLElement>;
  badges: HTMLElement;
  offsets?: Map<string, { x: number; y: number }>;
  height: number;
  badgeSig: string;
}

interface EdgeView {
  g: SVGGElement;
  path: SVGPathElement;
  hit: SVGPathElement;
  sig: string;
}

type Mode =
  | { t: 'none' }
  | { t: 'pan'; sx: number; sy: number; px: number; py: number; moved: boolean; clearOnClick: boolean }
  | { t: 'drag'; ids: string[]; sx: number; sy: number; dx: number; dy: number; moved: boolean; clickId: string; shift: boolean; wasSelected: boolean }
  | { t: 'marquee'; sx: number; sy: number; x: number; y: number; base: string[] }
  | { t: 'connect'; node: string; port: string; dir: 'in' | 'out'; pkind: 'data' | 'control'; x: number; y: number; target?: { node: string; port: string } };

const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v));

export class FlowCanvas implements CanvasApi {
  readonly root: HTMLElement;
  private viewport: HTMLElement;
  private world: HTMLElement;
  private svg: SVGSVGElement;
  private edgeLayer: SVGGElement;
  private ghost: SVGPathElement;
  private nodeLayer: HTMLElement;
  private marquee: HTMLElement;
  private hud: HTMLElement;
  private minimap: HTMLCanvasElement;
  private edgeDelete: HTMLButtonElement;
  private emptyHint: HTMLElement;
  private views = new Map<string, NodeView>();
  private edgeViews = new Map<string, EdgeView>();
  private pan = { x: 60, y: 40 };
  private zoom = 1;
  private mode: Mode = { t: 'none' };
  private derived: Derived | undefined;
  private viewListeners = new Set<() => void>();
  private hoverEdge: string | undefined;
  private hoverNode: string | undefined;
  private hideEdgeTimer: ReturnType<typeof setTimeout> | undefined;
  private spaceDown = false;
  private catColors: Record<string, string> = {};
  private scheduleSync: () => void;
  private scheduleMinimap: () => void;
  private scheduleDragFrame: () => void;
  private pendingMove: { clientX: number; clientY: number } | undefined;
  /** Width (px) of the canvas covered on the right by the floating inspector. */
  private rightInset = 0;

  constructor(private editor: StudioEditor) {
    this.svg = s('svg', { class: 'edge-svg', width: '1', height: '1' });
    const defs = s('defs');
    for (const k of ['control', 'then', 'else', 'body', 'data', 'ghost']) {
      defs.append(s('marker', { id: `arrow-${k}`, viewBox: '0 0 10 10', refX: '8.5', refY: '5', markerWidth: '7', markerHeight: '7', orient: 'auto-start-reverse', class: `marker marker-${k}` }, s('path', { d: 'M1 1.5 L9 5 L1 8.5 Z' })));
    }
    this.svg.append(defs);
    this.edgeLayer = s('g', { class: 'edges' });
    this.ghost = s('path', { class: 'edge-ghost', d: '' });
    this.svg.append(this.edgeLayer, this.ghost);
    this.nodeLayer = h('div', { class: 'node-layer' });
    this.edgeDelete = h('button', { class: 'edge-delete', type: 'button', title: 'Delete connection' }, icon('x', 12));
    this.world = h('div', { class: 'canvas-world' }, this.svg, this.nodeLayer, this.edgeDelete);
    this.marquee = h('div', { class: 'marquee' });
    this.hud = h('div', { class: 'canvas-hud mono' });
    this.minimap = h('canvas', { class: 'minimap-canvas', width: '200', height: '132' });
    this.emptyHint = h(
      'div',
      { class: 'canvas-empty' },
      h('div', { class: 'canvas-empty-title' }, 'Empty sheet'),
      h('div', { class: 'canvas-empty-sub' }, 'Drag blocks from the left, or open a template from the library.'),
    );
    this.viewport = h('div', { class: 'canvas-viewport', tabindex: '0' }, this.world, this.marquee, this.emptyHint);
    const mm = h('div', { class: 'minimap', title: 'Overview. Click or drag to move.' }, this.minimap);
    this.root = h('div', { class: 'canvas' }, this.viewport, this.hud, mm);

    this.scheduleSync = rafThrottle(() => this.sync());
    this.scheduleMinimap = rafThrottle(() => this.drawMinimap());
    this.scheduleDragFrame = rafThrottle(() => this.dragFrame());

    this.bindEvents();
    this.bindMinimap();
    editor.subscribe((ev) => {
      if (ev.type === 'selection') this.syncSelection();
      else this.scheduleSync();
    });
    this.applyTransform();
  }

  // ---------------------------------------------------------------------------------- public API

  setRightInset(px: number): void {
    this.rightInset = Math.max(0, px);
  }

  onViewChange(fn: () => void): void {
    this.viewListeners.add(fn);
  }

  getZoom(): number {
    return this.zoom;
  }

  setZoom(z: number): void {
    const r = this.viewport.getBoundingClientRect();
    this.zoomAt(z, r.left + r.width / 2, r.top + r.height / 2);
  }

  zoomBy(factor: number): void {
    this.setZoom(this.zoom * factor);
  }

  viewportCenter(): { x: number; y: number } {
    const r = this.viewport.getBoundingClientRect();
    return this.clientToWorld(r.left + r.width / 2, r.top + r.height / 2);
  }

  clientToWorld(clientX: number, clientY: number): { x: number; y: number } {
    const r = this.viewport.getBoundingClientRect();
    return { x: (clientX - r.left - this.pan.x) / this.zoom, y: (clientY - r.top - this.pan.y) / this.zoom };
  }

  fitView(animate = true): void {
    const g = this.editor.graph;
    if (g.nodes.length === 0) return;
    this.fitRect(graphBounds(g), FIT_MAX_ZOOM, animate);
  }

  focusNodes(ids: string[], options: { select?: boolean } = {}): void {
    const nodes = ids.map((id) => this.editor.node(id)).filter((n): n is StudioNode => !!n);
    if (nodes.length === 0) {
      toast('Block not found', 'warn');
      return;
    }
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const n of nodes) {
      const sz = this.nodeSize(n);
      minX = Math.min(minX, n.x);
      minY = Math.min(minY, n.y);
      maxX = Math.max(maxX, n.x + sz.width);
      maxY = Math.max(maxY, n.y + sz.height);
    }
    if (options.select !== false) {
      this.editor.select(nodes.map((n) => n.id));
      // The inspector card opens on selection (next frame); reserve its space now.
      if (this.rightInset === 0) this.rightInset = 364;
    }
    this.fitRect({ minX, minY, maxX, maxY }, Math.max(0.85, Math.min(this.zoom, 1.25)), true);
    for (const n of nodes) {
      const v = this.views.get(n.id);
      if (!v) continue;
      v.el.classList.remove('flash');
      void v.el.offsetWidth;
      v.el.classList.add('flash');
      setTimeout(() => v.el.classList.remove('flash'), 1600);
    }
  }

  setDerived(d: Derived): void {
    this.derived = d;
    for (const v of this.views.values()) this.applyBadges(v);
  }

  refreshTheme(): void {
    const cs = getComputedStyle(document.documentElement);
    for (const c of ['flow', 'accounts', 'inputs', 'logic', 'control', 'security', 'vault', 'cpi']) this.catColors[c] = cs.getPropertyValue(`--cat-${c}`).trim() || '#888';
    this.catColors.viewport = cs.getPropertyValue('--ink').trim() || '#22231f';
    this.catColors.signal = cs.getPropertyValue('--signal').trim() || '#be3b23';
    this.drawMinimap();
  }

  // ---------------------------------------------------------------------------------- transform

  private applyTransform(animate = false): void {
    this.world.classList.toggle('animating', animate);
    this.viewport.classList.toggle('animating', animate);
    this.world.style.transform = `translate(${this.pan.x}px, ${this.pan.y}px) scale(${this.zoom})`;
    const g = GRID * this.zoom;
    const big = g * 5;
    this.viewport.style.backgroundSize = `${g}px ${g}px, ${g}px ${g}px, ${big}px ${big}px, ${big}px ${big}px`;
    const pos = `${this.pan.x}px ${this.pan.y}px`;
    this.viewport.style.backgroundPosition = `${pos}, ${pos}, ${pos}, ${pos}`;
    this.viewport.style.setProperty('--zoom', String(this.zoom));
    this.root.classList.toggle('zoomed-out', this.zoom < 0.55);
    if (animate) setTimeout(() => this.world.classList.remove('animating'), 320);
    if (animate) setTimeout(() => this.viewport.classList.remove('animating'), 320);
    this.scheduleMinimap();
    for (const fn of this.viewListeners) fn();
  }

  private zoomAt(z: number, clientX: number, clientY: number, animate = false): void {
    const nz = clamp(z, MIN_ZOOM, MAX_ZOOM);
    const r = this.viewport.getBoundingClientRect();
    const cx = clientX - r.left;
    const cy = clientY - r.top;
    this.pan.x = cx - ((cx - this.pan.x) * nz) / this.zoom;
    this.pan.y = cy - ((cy - this.pan.y) * nz) / this.zoom;
    this.zoom = nz;
    this.applyTransform(animate);
  }

  private fitRect(b: { minX: number; minY: number; maxX: number; maxY: number }, maxZoom: number, animate: boolean): void {
    const r = this.viewport.getBoundingClientRect();
    const inset = r.width - this.rightInset > 420 ? this.rightInset : 0;
    const vw = Math.max(200, r.width - inset);
    const vh = Math.max(200, r.height);
    const pad = FIT_PAD;
    const bw = Math.max(1, b.maxX - b.minX);
    const bh = Math.max(1, b.maxY - b.minY);
    const z = clamp(Math.min((vw - pad * 2) / bw, (vh - pad * 2) / bh, maxZoom), MIN_ZOOM, MAX_ZOOM);
    this.zoom = z;
    this.pan.x = vw / 2 - ((b.minX + b.maxX) / 2) * z;
    this.pan.y = vh / 2 - ((b.minY + b.maxY) / 2) * z;
    this.applyTransform(animate);
  }

  private centerOn(wx: number, wy: number): void {
    const r = this.viewport.getBoundingClientRect();
    this.pan.x = r.width / 2 - wx * this.zoom;
    this.pan.y = r.height / 2 - wy * this.zoom;
    this.applyTransform();
  }

  // ---------------------------------------------------------------------------------- rendering

  private nodeSize(n: StudioNode): { width: number; height: number } {
    const v = this.views.get(n.id);
    const est = estimateNodeSize(n);
    return { width: est.width, height: Math.max(est.height, v?.height ?? 0) };
  }

  private dragDelta(id: string): { dx: number; dy: number } {
    if (this.mode.t === 'drag' && this.mode.moved && this.mode.ids.includes(id)) return { dx: this.mode.dx, dy: this.mode.dy };
    return { dx: 0, dy: 0 };
  }

  private placeNode(v: NodeView, n: StudioNode): void {
    const d = this.dragDelta(n.id);
    v.el.style.transform = `translate(${n.x + d.dx}px, ${n.y + d.dy}px)`;
  }

  sync(): void {
    const g = this.editor.graph;
    const seen = new Set<string>();
    const rebuilt: NodeView[] = [];
    const sctx = buildSummaryCtx(g);
    const stepNums = computeStepNumbers(g);
    for (const n of g.nodes) {
      seen.add(n.id);
      const stepNum = stepNums.get(n.id);
      const { sig, summary } = nodeSignature(n, g, sctx, stepNum);
      let v = this.views.get(n.id);
      if (!v) {
        const el = h('div', { class: 'node' });
        this.nodeLayer.append(el);
        v = { id: n.id, el, sig: '', ports: new Map(), badges: h('span'), height: 0, badgeSig: '' };
        this.views.set(n.id, v);
      }
      if (v.sig !== sig) {
        const built = buildNode(v.el, n, g, summary, stepNum);
        v.sig = sig;
        v.ports = built.ports;
        v.badges = built.badges;
        v.offsets = undefined;
        v.badgeSig = '';
        rebuilt.push(v);
      }
      this.placeNode(v, n);
    }
    for (const [id, v] of this.views) {
      if (!seen.has(id)) {
        v.el.remove();
        this.views.delete(id);
      }
    }
    for (const v of rebuilt) {
      v.height = v.el.offsetHeight;
      this.applyBadges(v);
    }
    this.syncEdges(g);
    this.syncSelection();
    this.emptyHint.classList.toggle('shown', g.nodes.length <= 1 && g.edges.length === 0);
    this.scheduleMinimap();
  }

  private applyBadges(v: NodeView): void {
    const d = this.derived;
    const errs = d?.errorNodes.get(v.id) ?? [];
    const critical = d?.criticalNodes.has(v.id) ?? false;
    const warns = [...(d?.warnNodes.get(v.id) ?? []), ...(d?.compileWarnNodes.get(v.id) ?? [])];
    const sig = JSON.stringify([errs, critical, warns]);
    if (sig === v.badgeSig) return;
    v.badgeSig = sig;
    v.el.classList.toggle('has-error', errs.length > 0);
    v.el.classList.toggle('critical', critical);
    v.el.classList.toggle('warned', warns.length > 0 && !critical);
    v.badges.replaceChildren();
    if (critical) v.badges.append(h('span', { class: 'nbadge nbadge-critical', title: `Critical:\n${(d?.report.warnings ?? []).filter((w) => w.severity === 'CRITICAL' && w.nodeIds?.includes(v.id)).map((w) => `- ${w.title.replace(/[`*]/g, '')}`).join('\n')}` }, '▲'));
    if (errs.length) v.badges.append(h('span', { class: 'nbadge nbadge-error', title: errs.map((e) => `Error: ${e}`).join('\n') }, '!'));
    else if (warns.length && !critical) v.badges.append(h('span', { class: 'nbadge nbadge-warn', title: warns.join('\n') }, '△'));
  }

  private ensureOffsets(v: NodeView): Map<string, { x: number; y: number }> {
    if (!v.offsets) {
      const m = new Map<string, { x: number; y: number }>();
      for (const [k, el] of v.ports) m.set(k, offsetWithin(el, v.el));
      v.offsets = m;
      v.height = v.el.offsetHeight || v.height;
    }
    return v.offsets;
  }

  /** World position of a port. */
  portPos(nodeId: string, dir: 'in' | 'out', port: string): { x: number; y: number } | undefined {
    const n = this.editor.node(nodeId);
    const v = this.views.get(nodeId);
    if (!n || !v) return undefined;
    const d = this.dragDelta(nodeId);
    const off = this.ensureOffsets(v).get(portKey(dir, port));
    if (off && (off.x !== 0 || off.y !== 0)) return { x: n.x + d.dx + off.x, y: n.y + d.dy + off.y };
    // Fallback geometry if layout isn't measurable yet.
    if (dir === 'in' && port === 'in') return { x: n.x + d.dx + CONTROL_IN_X, y: n.y + d.dy };
    if (dir === 'out' && port in CONTROL_OUT_X) return { x: n.x + d.dx + (CONTROL_OUT_X[port] ?? 24), y: n.y + d.dy + v.height };
    if (dir === 'out') return { x: n.x + d.dx + 248, y: n.y + d.dy + 41 };
    return { x: n.x + d.dx, y: n.y + d.dy + 60 };
  }

  private edgeGeometry(e: StudioEdge): { d: string; mid: { x: number; y: number } } | undefined {
    const a = this.portPos(e.fromNode, 'out', e.fromPort);
    const b = this.portPos(e.toNode, 'in', e.toPort);
    if (!a || !b) return undefined;
    return bezier(a, b, e.kind === 'data' ? 'h' : 'v');
  }

  private syncEdges(g: StudioGraph): void {
    const seen = new Set<string>();
    const connected = new Map<string, Set<string>>();
    const mark = (node: string, key: string) => {
      let set = connected.get(node);
      if (!set) connected.set(node, (set = new Set()));
      set.add(key);
    };
    for (const e of g.edges) {
      seen.add(e.id);
      mark(e.fromNode, portKey('out', e.fromPort));
      mark(e.toNode, portKey('in', e.toPort));
      let ev = this.edgeViews.get(e.id);
      const sig = `${e.kind}`;
      if (!ev || ev.sig !== sig) {
        ev?.g.remove();
        const path = s('path', { class: 'edge-path', 'marker-end': e.kind === 'data' ? undefined : `url(#arrow-${e.kind})` });
        const hit = s('path', { class: 'edge-hit', dataset: { edge: e.id } });
        const grp = s('g', { class: `edge edge-${e.kind}`, dataset: { edge: e.id } }, hit, path);
        if (e.kind === 'data') grp.prepend(s('path', { class: 'edge-flow' }));
        this.edgeLayer.append(grp);
        ev = { g: grp, path, hit, sig };
        this.edgeViews.set(e.id, ev);
      }
      this.updateEdge(e, ev);
    }
    for (const [id, ev] of this.edgeViews) {
      if (!seen.has(id)) {
        ev.g.remove();
        this.edgeViews.delete(id);
      }
    }
    for (const v of this.views.values()) {
      const set = connected.get(v.id);
      for (const [k, el] of v.ports) el.classList.toggle('connected', !!set?.has(k));
      v.el.classList.toggle('in-chain', !!set?.has('in:in') || !!set?.has('out:next'));
    }
  }

  private updateEdge(e: StudioEdge, ev: EdgeView): void {
    const geo = this.edgeGeometry(e);
    if (!geo) return;
    ev.path.setAttribute('d', geo.d);
    ev.hit.setAttribute('d', geo.d);
    const flow = ev.g.querySelector('.edge-flow');
    if (flow) flow.setAttribute('d', geo.d);
    if (this.hoverEdge === e.id) this.positionEdgeDelete(geo.mid, e.kind === 'data');
  }

  private updateEdgesFor(ids: Set<string>): void {
    for (const e of this.editor.graph.edges) {
      if (!ids.has(e.fromNode) && !ids.has(e.toNode)) continue;
      const ev = this.edgeViews.get(e.id);
      if (ev) this.updateEdge(e, ev);
    }
  }

  private syncSelection(): void {
    const sel = new Set(this.editor.selection.nodeIds);
    for (const v of this.views.values()) v.el.classList.toggle('selected', sel.has(v.id));
    for (const [id, ev] of this.edgeViews) ev.g.classList.toggle('selected', this.editor.selection.edgeId === id);
    this.root.classList.toggle('multi', sel.size > 1);
    this.syncTrace();
  }

  /** Highlights dataflow edges connected to hovered or selected nodes (muted at rest). */
  private syncTrace(): void {
    const seeds = new Set<string>(this.editor.selection.nodeIds);
    if (this.hoverNode) seeds.add(this.hoverNode);
    const activeEdges = new Set<string>();
    const activeNodes = new Set<string>(seeds);
    if (seeds.size > 0) {
      const edges = this.editor.graph.edges;
      // Walk upstream dataflow producers feeding any focused node, plus direct outgoing data edges.
      const stack = [...seeds];
      const visited = new Set<string>(seeds);
      while (stack.length) {
        const cur = stack.pop()!;
        for (const e of edges) {
          if (e.kind === 'data' && e.toNode === cur) {
            activeEdges.add(e.id);
            activeNodes.add(e.fromNode);
            if (!visited.has(e.fromNode)) {
              visited.add(e.fromNode);
              stack.push(e.fromNode);
            }
          }
        }
      }
      for (const e of edges) {
        if (e.kind === 'data' && seeds.has(e.fromNode)) {
          activeEdges.add(e.id);
          activeNodes.add(e.toNode);
        }
      }
    }
    this.edgeLayer.classList.toggle('has-trace', activeEdges.size > 0);
    for (const [id, ev] of this.edgeViews) ev.g.classList.toggle('trace-active', activeEdges.has(id));
    for (const [id, v] of this.views) v.el.classList.toggle('trace-related', activeEdges.size > 0 && activeNodes.has(id) && !seeds.has(id));
  }

  // ---------------------------------------------------------------------------------- events

  private bindEvents(): void {
    const vp = this.viewport;
    vp.addEventListener('wheel', (e) => this.onWheel(e), { passive: false });
    vp.addEventListener('pointerdown', (e) => this.onPointerDown(e));
    vp.addEventListener('pointermove', (e) => this.onPointerMove(e));
    vp.addEventListener('pointerup', (e) => this.onPointerUp(e));
    vp.addEventListener('pointercancel', (e) => this.onPointerUp(e));
    vp.addEventListener('pointerleave', () => {
      if (this.mode.t === 'none') this.hud.classList.remove('live');
    });
    vp.addEventListener('dblclick', (e) => this.onDoubleClick(e));
    vp.addEventListener('auxclick', (e) => {
      if (e.button === 1) e.preventDefault();
    });
    vp.addEventListener('dragover', (e) => {
      if (e.dataTransfer && Array.from(e.dataTransfer.types).includes(BLOCK_MIME)) {
        e.preventDefault();
        e.dataTransfer.dropEffect = 'copy';
        vp.classList.add('drop-target');
      }
    });
    vp.addEventListener('dragleave', (e) => {
      if (e.target === vp) vp.classList.remove('drop-target');
    });
    vp.addEventListener('drop', (e) => {
      vp.classList.remove('drop-target');
      const kind = e.dataTransfer?.getData(BLOCK_MIME);
      if (!kind) return;
      e.preventDefault();
      const w = this.clientToWorld(e.clientX, e.clientY);
      this.editor.addNode(kind as NodeKind, w.x - 30, w.y - 16);
      vp.focus({ preventScroll: true });
    });
    // Edge hover × badge + node hover dataflow highlight.
    this.nodeLayer.addEventListener('pointerover', (e) => {
      const id = (e.target as Element).closest<HTMLElement>('.node')?.dataset.nodeId;
      if (id !== this.hoverNode) {
        this.hoverNode = id;
        this.syncTrace();
      }
    });
    this.nodeLayer.addEventListener('pointerout', (e) => {
      const next = (e.relatedTarget as Element | null)?.closest<HTMLElement>('.node')?.dataset.nodeId;
      if (next !== this.hoverNode) {
        this.hoverNode = next;
        this.syncTrace();
      }
    });
    this.edgeLayer.addEventListener('pointerover', (e) => {
      const id = (e.target as Element).closest('[data-edge]')?.getAttribute('data-edge');
      if (id) this.showEdgeDelete(id);
    });
    this.edgeLayer.addEventListener('pointerout', () => this.scheduleHideEdgeDelete());
    this.edgeDelete.addEventListener('pointerenter', () => {
      if (this.hideEdgeTimer) clearTimeout(this.hideEdgeTimer);
    });
    this.edgeDelete.addEventListener('pointerleave', () => this.scheduleHideEdgeDelete());
    this.edgeDelete.addEventListener('pointerdown', (e) => e.stopPropagation());
    this.edgeDelete.addEventListener('click', (e) => {
      e.stopPropagation();
      if (this.hoverEdge) this.editor.deleteEdge(this.hoverEdge);
      this.hoverEdge = undefined;
      this.edgeDelete.classList.remove('shown');
    });
    window.addEventListener('keydown', (e) => {
      if (e.code === 'Space' && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement)) {
        if (!this.spaceDown && document.activeElement === vp) e.preventDefault();
        this.spaceDown = true;
        this.root.classList.add('space-pan');
      }
    });
    window.addEventListener('keyup', (e) => {
      if (e.code === 'Space') {
        this.spaceDown = false;
        this.root.classList.remove('space-pan');
      }
    });
    window.addEventListener('resize', () => this.scheduleMinimap());
  }

  private showEdgeDelete(id: string): void {
    if (this.mode.t !== 'none') return;
    if (this.hideEdgeTimer) clearTimeout(this.hideEdgeTimer);
    const e = this.editor.edge(id);
    if (!e) return;
    for (const [eid, ev] of this.edgeViews) ev.g.classList.toggle('hover', eid === id);
    this.hoverEdge = id;
    const geo = this.edgeGeometry(e);
    if (geo) this.positionEdgeDelete(geo.mid, e.kind === 'data');
    this.edgeDelete.classList.add('shown');
  }

  private scheduleHideEdgeDelete(): void {
    if (this.hideEdgeTimer) clearTimeout(this.hideEdgeTimer);
    this.hideEdgeTimer = setTimeout(() => {
      this.edgeDelete.classList.remove('shown');
      for (const ev of this.edgeViews.values()) ev.g.classList.remove('hover');
      this.hoverEdge = undefined;
    }, 260);
  }

  /** Places the hover "×" badge beside (not on top of) the edge midpoint so the edge stays clickable. */
  private positionEdgeDelete(p: { x: number; y: number }, horizontal: boolean): void {
    const k = 1 / Math.max(this.zoom, 0.6);
    const off = 18 * k;
    const x = horizontal ? p.x : p.x + off;
    const y = horizontal ? p.y - off : p.y;
    this.edgeDelete.style.transform = `translate(${x}px, ${y}px) translate(-50%, -50%) scale(${k})`;
  }

  private onWheel(e: WheelEvent): void {
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) {
      this.zoomAt(this.zoom * Math.exp(-e.deltaY * 0.01), e.clientX, e.clientY);
      return;
    }
    const lineMode = e.deltaMode === 1;
    const trackpadPan = !lineMode && (Math.abs(e.deltaX) > 0.5 || (Math.abs(e.deltaY) < 30 && !Number.isInteger(e.deltaY)));
    if (trackpadPan || e.shiftKey) {
      this.pan.x -= e.shiftKey && e.deltaX === 0 ? e.deltaY : e.deltaX;
      this.pan.y -= e.shiftKey && e.deltaX === 0 ? 0 : e.deltaY;
      this.applyTransform();
      return;
    }
    const dy = lineMode ? e.deltaY * 16 : e.deltaY;
    this.zoomAt(this.zoom * Math.exp(-dy * 0.0016), e.clientX, e.clientY);
  }

  private onDoubleClick(e: MouseEvent): void {
    // Pointer capture retargets dblclick to the viewport, so resolve the real element under the cursor.
    const under = document.elementFromPoint(e.clientX, e.clientY) ?? (e.target as Element);
    const label = under.closest('.node-label');
    const nodeEl = under.closest<HTMLElement>('.node');
    if (label && nodeEl?.dataset.nodeId) {
      this.startRename(nodeEl.dataset.nodeId, label as HTMLElement);
      return;
    }
    if (!nodeEl && !under.closest('[data-edge]') && !under.closest('.edge-delete')) this.fitView();
  }

  private startRename(id: string, labelEl: HTMLElement): void {
    const n = this.editor.node(id);
    if (!n) return;
    const input = h('input', { class: 'node-rename', value: n.label, spellcheck: false });
    labelEl.replaceWith(input);
    input.focus();
    input.select();
    let done = false;
    const finish = (commit: boolean) => {
      if (done) return;
      done = true;
      const v = input.value.trim();
      if (commit && v && v !== n.label) this.editor.updateNode(id, { label: v });
      else {
        input.replaceWith(labelEl);
      }
    };
    input.addEventListener('keydown', (ev) => {
      ev.stopPropagation();
      if (ev.key === 'Enter') finish(true);
      if (ev.key === 'Escape') finish(false);
    });
    input.addEventListener('blur', () => finish(true));
    input.addEventListener('pointerdown', (ev) => ev.stopPropagation());
  }

  private onPointerDown(e: PointerEvent): void {
    const target = e.target as Element;
    if (target.closest('.node-rename')) return;
    this.viewport.focus({ preventScroll: true });
    const isMiddle = e.button === 1;
    if (e.button === 2) return;
    const portEl = target.closest<HTMLElement>('.port');
    const nodeEl = target.closest<HTMLElement>('.node');
    const edgeEl = target.closest('[data-edge]');

    if (isMiddle || (this.spaceDown && e.button === 0)) {
      e.preventDefault();
      this.mode = { t: 'pan', sx: e.clientX, sy: e.clientY, px: this.pan.x, py: this.pan.y, moved: false, clearOnClick: false };
      this.capture(e);
      return;
    }
    if (portEl && e.button === 0) {
      e.preventDefault();
      const d = portEl.dataset;
      const node = d.node!;
      const dir = d.dir as 'in' | 'out';
      const pkind = d.pkind as 'data' | 'control';
      const w = this.clientToWorld(e.clientX, e.clientY);
      this.mode = { t: 'connect', node, port: d.port!, dir, pkind, x: w.x, y: w.y };
      this.root.classList.add('connecting', `connecting-${pkind}`);
      this.markCompatible();
      this.updateGhost();
      this.capture(e);
      return;
    }
    if (nodeEl && e.button === 0) {
      const id = nodeEl.dataset.nodeId!;
      const sel = this.editor.selection.nodeIds;
      const wasSelected = sel.includes(id);
      if (e.shiftKey || e.metaKey || e.ctrlKey) {
        if (wasSelected) this.editor.select(sel.filter((x) => x !== id));
        else this.editor.select([id], true);
      } else if (!wasSelected) this.editor.select([id]);
      const ids = this.editor.selection.nodeIds.includes(id) ? [...this.editor.selection.nodeIds] : [];
      this.mode = { t: 'drag', ids, sx: e.clientX, sy: e.clientY, dx: 0, dy: 0, moved: false, clickId: id, shift: e.shiftKey || e.metaKey || e.ctrlKey, wasSelected };
      this.capture(e);
      return;
    }
    if (edgeEl && e.button === 0) {
      const id = edgeEl.getAttribute('data-edge');
      if (id) this.editor.selectEdge(id);
      return;
    }
    if (e.button === 0) {
      if (e.shiftKey) {
        const w = this.clientToWorld(e.clientX, e.clientY);
        this.mode = { t: 'marquee', sx: w.x, sy: w.y, x: w.x, y: w.y, base: [...this.editor.selection.nodeIds] };
        this.updateMarquee();
        this.marquee.classList.add('shown');
      } else {
        this.mode = { t: 'pan', sx: e.clientX, sy: e.clientY, px: this.pan.x, py: this.pan.y, moved: false, clearOnClick: true };
      }
      this.capture(e);
    }
  }

  private capture(e: PointerEvent): void {
    try {
      this.viewport.setPointerCapture(e.pointerId);
    } catch {
      /* ignore */
    }
  }

  private onPointerMove(e: PointerEvent): void {
    const w = this.clientToWorld(e.clientX, e.clientY);
    this.hud.textContent = `x ${Math.round(w.x)} · y ${Math.round(w.y)} · ${Math.round(this.zoom * 100)}%`;
    this.hud.classList.add('live');
    const m = this.mode;
    if (m.t === 'none') return;
    if (m.t === 'pan') {
      const dx = e.clientX - m.sx;
      const dy = e.clientY - m.sy;
      if (!m.moved && Math.hypot(dx, dy) < 3) return;
      m.moved = true;
      this.root.classList.add('panning');
      this.pan.x = m.px + dx;
      this.pan.y = m.py + dy;
      this.applyTransform();
      return;
    }
    this.pendingMove = { clientX: e.clientX, clientY: e.clientY };
    this.scheduleDragFrame();
  }

  private dragFrame(): void {
    const p = this.pendingMove;
    const m = this.mode;
    if (!p) return;
    if (m.t === 'drag') {
      const dx = (p.clientX - m.sx) / this.zoom;
      const dy = (p.clientY - m.sy) / this.zoom;
      if (!m.moved && Math.hypot(p.clientX - m.sx, p.clientY - m.sy) < 3) return;
      if (!m.moved) {
        m.moved = true;
        this.root.classList.add('dragging-nodes');
        for (const id of m.ids) this.views.get(id)?.el.classList.add('dragging');
      }
      m.dx = dx;
      m.dy = dy;
      const ids = new Set(m.ids);
      for (const id of ids) {
        const n = this.editor.node(id);
        const v = this.views.get(id);
        if (n && v) this.placeNode(v, n);
      }
      this.updateEdgesFor(ids);
      this.scheduleMinimap();
    } else if (m.t === 'marquee') {
      const w = this.clientToWorld(p.clientX, p.clientY);
      m.x = w.x;
      m.y = w.y;
      this.updateMarquee();
    } else if (m.t === 'connect') {
      const w = this.clientToWorld(p.clientX, p.clientY);
      m.x = w.x;
      m.y = w.y;
      m.target = this.findTarget(p.clientX, p.clientY);
      for (const v of this.views.values()) for (const el of v.ports.values()) el.classList.remove('hot');
      if (m.target) {
        const tdir = m.dir === 'out' ? 'in' : 'out';
        this.views.get(m.target.node)?.ports.get(portKey(tdir, m.target.port))?.classList.add('hot');
      }
      this.updateGhost();
    }
  }

  private onPointerUp(e: PointerEvent): void {
    const m = this.mode;
    if (this.pendingMove) this.dragFrame();
    this.pendingMove = undefined;
    this.mode = { t: 'none' };
    try {
      this.viewport.releasePointerCapture(e.pointerId);
    } catch {
      /* ignore */
    }
    this.root.classList.remove('panning', 'dragging-nodes', 'connecting', 'connecting-data', 'connecting-control');
    if (m.t === 'pan') {
      if (!m.moved && m.clearOnClick && e.type === 'pointerup') this.editor.clearSelection();
    } else if (m.t === 'drag') {
      for (const id of m.ids) this.views.get(id)?.el.classList.remove('dragging');
      if (m.moved && (m.dx !== 0 || m.dy !== 0) && e.type === 'pointerup') {
        this.editor.moveNodes(m.ids, m.dx, m.dy, `drag:${m.ids.join(',')}:${Date.now()}`);
        this.editor.endCoalesce();
      } else if (m.moved) {
        this.sync();
      } else if (!m.shift && m.wasSelected && this.editor.selection.nodeIds.length > 1) {
        this.editor.select([m.clickId]);
      }
    } else if (m.t === 'marquee') {
      this.marquee.classList.remove('shown');
    } else if (m.t === 'connect') {
      this.ghost.setAttribute('d', '');
      this.ghost.removeAttribute('marker-end');
      for (const v of this.views.values()) for (const el of v.ports.values()) el.classList.remove('compat', 'hot');
      this.root.querySelectorAll('.node.compat-node').forEach((el) => el.classList.remove('compat-node'));
      if (m.target && e.type === 'pointerup') {
        const res = m.dir === 'out' ? this.editor.connect(m.node, m.port, m.target.node, m.target.port) : this.editor.connect(m.target.node, m.target.port, m.node, m.port);
        if (!res.ok) toast(res.error ?? 'Those ports do not connect', 'error');
      }
    }
  }

  private updateMarquee(): void {
    const m = this.mode;
    if (m.t !== 'marquee') return;
    const x0 = Math.min(m.sx, m.x);
    const y0 = Math.min(m.sy, m.y);
    const x1 = Math.max(m.sx, m.x);
    const y1 = Math.max(m.sy, m.y);
    this.marquee.style.left = `${x0 * this.zoom + this.pan.x}px`;
    this.marquee.style.top = `${y0 * this.zoom + this.pan.y}px`;
    this.marquee.style.width = `${(x1 - x0) * this.zoom}px`;
    this.marquee.style.height = `${(y1 - y0) * this.zoom}px`;
    const hits: string[] = [];
    for (const n of this.editor.graph.nodes) {
      const sz = this.nodeSize(n);
      if (n.x < x1 && n.x + sz.width > x0 && n.y < y1 && n.y + sz.height > y0) hits.push(n.id);
    }
    const next = [...new Set([...m.base, ...hits])];
    const cur = this.editor.selection.nodeIds;
    if (next.length !== cur.length || next.some((id, i) => cur[i] !== id)) this.editor.select(next);
  }

  private isCompatible(nodeId: string, portName: string, dir: 'in' | 'out', pkind: string): boolean {
    const m = this.mode;
    if (m.t !== 'connect') return false;
    return nodeId !== m.node && dir !== m.dir && pkind === m.pkind && !!portName;
  }

  private markCompatible(): void {
    for (const v of this.views.values()) {
      let any = false;
      for (const el of v.ports.values()) {
        const ok = this.isCompatible(el.dataset.node!, el.dataset.port!, el.dataset.dir as 'in' | 'out', el.dataset.pkind!);
        el.classList.toggle('compat', ok);
        any ||= ok;
      }
      v.el.classList.toggle('compat-node', any);
    }
  }

  private findTarget(clientX: number, clientY: number): { node: string; port: string } | undefined {
    const m = this.mode;
    if (m.t !== 'connect') return undefined;
    const tdir = m.dir === 'out' ? 'in' : 'out';
    const hit = document.elementFromPoint(clientX, clientY);
    const portEl = hit?.closest<HTMLElement>('.port');
    if (portEl && this.isCompatible(portEl.dataset.node!, portEl.dataset.port!, portEl.dataset.dir as 'in' | 'out', portEl.dataset.pkind!)) return { node: portEl.dataset.node!, port: portEl.dataset.port! };
    const w = this.clientToWorld(clientX, clientY);
    const radius = 30 / this.zoom;
    let best: { node: string; port: string; d: number } | undefined;
    for (const v of this.views.values()) {
      if (v.id === m.node) continue;
      for (const [key, el] of v.ports) {
        if (!key.startsWith(`${tdir}:`) || el.dataset.pkind !== m.pkind) continue;
        const p = this.portPos(v.id, tdir, el.dataset.port!);
        if (!p) continue;
        const d = Math.hypot(p.x - w.x, p.y - w.y);
        if (d < radius && (!best || d < best.d)) best = { node: v.id, port: el.dataset.port!, d };
      }
    }
    if (best) return { node: best.node, port: best.port };
    // Dropping a flow wire anywhere on a block body attaches to its top notch.
    const nodeEl = hit?.closest<HTMLElement>('.node');
    if (nodeEl && m.pkind === 'control' && m.dir === 'out' && nodeEl.dataset.nodeId !== m.node && this.views.get(nodeEl.dataset.nodeId!)?.ports.has('in:in')) return { node: nodeEl.dataset.nodeId!, port: 'in' };
    return undefined;
  }

  private updateGhost(): void {
    const m = this.mode;
    if (m.t !== 'connect') return;
    const from = this.portPos(m.node, m.dir, m.port);
    if (!from) return;
    const tdir = m.dir === 'out' ? 'in' : 'out';
    const to = m.target ? (this.portPos(m.target.node, tdir, m.target.port) ?? { x: m.x, y: m.y }) : { x: m.x, y: m.y };
    const [a, b] = m.dir === 'out' ? [from, to] : [to, from];
    const geo = bezier(a, b, m.pkind === 'data' ? 'h' : 'v');
    this.ghost.setAttribute('d', geo.d);
    this.ghost.setAttribute('class', `edge-ghost ghost-${m.pkind}${m.target ? ' locked' : ''}`);
  }

  // ---------------------------------------------------------------------------------- minimap

  private mmTransform(): { scale: number; ox: number; oy: number; vb: { x0: number; y0: number; x1: number; y1: number } } {
    const g = this.editor.graph;
    const b = graphBounds(g);
    const r = this.viewport.getBoundingClientRect();
    const v0 = this.clientToWorld(r.left, r.top);
    const v1 = this.clientToWorld(r.right, r.bottom);
    const x0 = Math.min(b.minX, v0.x) - 40;
    const y0 = Math.min(b.minY, v0.y) - 40;
    const x1 = Math.max(b.maxX, v1.x) + 40;
    const y1 = Math.max(b.maxY, v1.y) + 40;
    const W = this.minimap.width;
    const H = this.minimap.height;
    const scale = Math.min(W / (x1 - x0), H / (y1 - y0));
    const ox = (W - (x1 - x0) * scale) / 2 - x0 * scale;
    const oy = (H - (y1 - y0) * scale) / 2 - y0 * scale;
    return { scale, ox, oy, vb: { x0: v0.x, y0: v0.y, x1: v1.x, y1: v1.y } };
  }

  private drawMinimap(): void {
    const ctx = this.minimap.getContext('2d');
    if (!ctx) return;
    const W = this.minimap.width;
    const H = this.minimap.height;
    ctx.clearRect(0, 0, W, H);
    const { scale, ox, oy, vb } = this.mmTransform();
    const sel = new Set(this.editor.selection.nodeIds);
    for (const n of this.editor.graph.nodes) {
      const sz = this.nodeSize(n);
      const d = this.dragDelta(n.id);
      ctx.fillStyle = this.catColors[n.category] ?? '#888';
      ctx.globalAlpha = sel.has(n.id) ? 1 : this.derived?.criticalNodes.has(n.id) ? 0.95 : 0.7;
      ctx.fillRect(ox + (n.x + d.dx) * scale, oy + (n.y + d.dy) * scale, Math.max(2, sz.width * scale), Math.max(2, sz.height * scale));
      if (this.derived?.criticalNodes.has(n.id) || this.derived?.errorNodes.has(n.id)) {
        ctx.globalAlpha = 1;
        ctx.strokeStyle = this.catColors.signal ?? '#be3b23';
        ctx.lineWidth = 1.5;
        ctx.strokeRect(ox + (n.x + d.dx) * scale, oy + (n.y + d.dy) * scale, Math.max(2, sz.width * scale), Math.max(2, sz.height * scale));
      }
    }
    ctx.globalAlpha = 1;
    ctx.strokeStyle = this.catColors.viewport ?? '#22231f';
    ctx.lineWidth = 1;
    const rx = ox + vb.x0 * scale;
    const ry = oy + vb.y0 * scale;
    ctx.strokeRect(Math.round(rx) + 0.5, Math.round(ry) + 0.5, Math.round((vb.x1 - vb.x0) * scale), Math.round((vb.y1 - vb.y0) * scale));
  }

  private bindMinimap(): void {
    let active = false;
    const go = (e: PointerEvent) => {
      const r = this.minimap.getBoundingClientRect();
      const { scale, ox, oy } = this.mmTransform();
      const px = ((e.clientX - r.left) / r.width) * this.minimap.width;
      const py = ((e.clientY - r.top) / r.height) * this.minimap.height;
      this.centerOn((px - ox) / scale, (py - oy) / scale);
    };
    this.minimap.addEventListener('pointerdown', (e) => {
      active = true;
      this.minimap.setPointerCapture(e.pointerId);
      go(e);
    });
    this.minimap.addEventListener('pointermove', (e) => {
      if (active) go(e);
    });
    const end = () => {
      active = false;
    };
    this.minimap.addEventListener('pointerup', end);
    this.minimap.addEventListener('pointercancel', end);
    this.minimap.addEventListener('wheel', (e) => {
      e.preventDefault();
      this.zoomBy(Math.exp(-e.deltaY * 0.002));
    }, { passive: false });
  }
}

/** Cubic Bézier between two ports (`v` = flow, top-to-bottom; `h` = data, left-to-right). */
export function bezier(a: { x: number; y: number }, b: { x: number; y: number }, dir: 'h' | 'v'): { d: string; mid: { x: number; y: number } } {
  let c1: { x: number; y: number };
  let c2: { x: number; y: number };
  if (dir === 'v') {
    const dy = b.y >= a.y ? Math.max(28, (b.y - a.y) * 0.5) : Math.max(70, (a.y - b.y) * 0.35);
    c1 = { x: a.x, y: a.y + dy };
    c2 = { x: b.x, y: b.y - dy };
  } else {
    const dx = b.x >= a.x ? Math.max(40, (b.x - a.x) * 0.5) : Math.max(90, (a.x - b.x) * 0.4);
    c1 = { x: a.x + dx, y: a.y };
    c2 = { x: b.x - dx, y: b.y };
  }
  const mid = { x: 0.125 * a.x + 0.375 * c1.x + 0.375 * c2.x + 0.125 * b.x, y: 0.125 * a.y + 0.375 * c1.y + 0.375 * c2.y + 0.125 * b.y };
  const f = (n: number) => n.toFixed(1);
  return { d: `M${f(a.x)} ${f(a.y)} C${f(c1.x)} ${f(c1.y)} ${f(c2.x)} ${f(c2.y)} ${f(b.x)} ${f(b.y)}`, mid };
}
