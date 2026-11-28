/** Left panel "Blocks" tab: searchable, category-grouped block palette (drag or click to add). */

import { BLOCK_DEFINITIONS, CATEGORY_INFO, type NodeCategory } from '../graph/types.js';
import { BLOCK_MIME } from './canvas.js';
import type { AppContext } from './context.js';
import { h } from './dom.js';
import { icon, KIND_GLYPH } from './icons.js';

const ORDER: NodeCategory[] = ['inputs', 'accounts', 'logic', 'control', 'security', 'vault', 'cpi'];

export function createPalette(ctx: AppContext): HTMLElement {
  let query = '';
  let addCount = 0;
  const collapsed = new Set<NodeCategory>();
  const list = h('div', { class: 'palette-list', dataset: { scrollKey: 'palette' } });
  const search = h('input', { class: 'field-input search-input', type: 'search', placeholder: 'Search blocks', spellcheck: false, 'aria-label': 'Search blocks' });
  search.addEventListener('input', () => {
    query = search.value.trim().toLowerCase();
    render();
  });
  search.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      const first = list.querySelector<HTMLElement>('.block-card');
      first?.click();
    }
    if (e.key === 'Escape') {
      search.value = '';
      query = '';
      render();
    }
  });

  const addAtCenter = (kind: (typeof BLOCK_DEFINITIONS)[number]['kind']) => {
    const c = ctx.canvas.viewportCenter();
    const off = (addCount % 6) * 28;
    addCount += 1;
    ctx.editor.addNode(kind, c.x - 124 + off, c.y - 40 + off);
  };

  function render() {
    list.replaceChildren();
    const terms = query.split(/\s+/).filter(Boolean);
    let total = 0;
    for (const cat of ORDER) {
      const defs = BLOCK_DEFINITIONS.filter((d) => d.category === cat).filter((d) => {
        if (!terms.length) return true;
        const hay = `${d.title} ${d.keywords} ${d.opcode} ${d.kind} ${d.description}`.toLowerCase();
        return terms.every((t) => hay.includes(t));
      });
      if (!defs.length) continue;
      total += defs.length;
      const info = CATEGORY_INFO[cat];
      const isCollapsed = collapsed.has(cat) && !terms.length;
      const header = h(
        'button',
        {
          type: 'button',
          class: `palette-cat cat-${cat}${isCollapsed ? ' collapsed' : ''}`,
          'aria-expanded': isCollapsed ? 'false' : 'true',
          onClick: () => {
            if (collapsed.has(cat)) collapsed.delete(cat);
            else collapsed.add(cat);
            render();
          },
        },
        h('span', { class: 'cat-swatch' }),
        h('span', { class: 'cat-title' }, info.title),
        h('span', { class: 'cat-count' }, String(defs.length)),
        icon(isCollapsed ? 'chevronRight' : 'chevronDown', 14, 'cat-chev'),
      );
      list.append(header);
      if (isCollapsed) continue;
      const grid = h('div', { class: 'palette-blocks' });
      for (const d of defs) {
        const card = h(
          'div',
          {
            class: `block-card cat-${cat}`,
            draggable: true,
            tabindex: '0',
            role: 'button',
            title: `${d.description}\nDrag onto the sheet, or click to add.`,
            onClick: () => addAtCenter(d.kind),
            onKeydown: (e: KeyboardEvent) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                addAtCenter(d.kind);
              }
            },
          },
          h('div', { class: 'block-card-head' }, h('span', { class: 'block-glyph' }, KIND_GLYPH[d.kind]), h('span', { class: 'block-title' }, d.title), h('span', { class: 'op-chip' }, d.opcode.split(' / ')[0]!)),
          h('div', { class: 'block-desc' }, d.description),
        );
        card.addEventListener('dragstart', (e) => {
          if (!e.dataTransfer) return;
          e.dataTransfer.setData(BLOCK_MIME, d.kind);
          e.dataTransfer.setData('text/plain', d.title);
          e.dataTransfer.effectAllowed = 'copy';
          card.classList.add('dragging');
        });
        card.addEventListener('dragend', () => card.classList.remove('dragging'));
        grid.append(card);
      }
      list.append(grid);
    }
    if (!total) list.append(h('div', { class: 'empty-note' }, `No blocks match "${query}".`));
  }
  render();
  return h('div', { class: 'palette' }, h('div', { class: 'palette-search' }, icon('search', 14, 'search-icon'), search), list, h('div', { class: 'palette-foot' }, 'Drag onto the sheet, or click to add'));
}
