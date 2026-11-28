/** Ballista Studio browser entry point. */

import { emptyGraph, type StudioGraph } from './graph/types.js';
import { StudioEditor } from './state/editor.js';
import { DEFAULT_TEMPLATE_ID, libraryTemplate, TEMPLATE_LIBRARY } from './templates/library.js';
import { mountApp } from './ui/app.js';
import { currentSearch, templateFromQuery } from './ui/query.js';

declare global {
  interface Window {
    ballistaStudio?: { editor: StudioEditor };
  }
}

const DEFAULT_TEMPLATE = DEFAULT_TEMPLATE_ID; // 'starter-top-up'

/** Opens `?template=<id>` when it names a library template, else the default starter. */
function initialGraph(): StudioGraph {
  const requested = templateFromQuery(currentSearch());
  if (requested && !libraryTemplate(requested)) console.warn(`Ballista Studio: unknown ?template=${requested}; opening ${DEFAULT_TEMPLATE}`);
  try {
    const t = (requested ? libraryTemplate(requested) : undefined) ?? libraryTemplate(DEFAULT_TEMPLATE) ?? TEMPLATE_LIBRARY[0];
    return t ? t.build() : emptyGraph();
  } catch (e) {
    console.error('Could not build the initial template', e);
    return emptyGraph();
  }
}

function boot(): void {
  const root = document.getElementById('app');
  if (!root) throw new Error('Ballista Studio: #app not found');
  const editor = new StudioEditor(initialGraph());
  const ctx = mountApp(root, editor);
  window.ballistaStudio = { editor };
  requestAnimationFrame(() => {
    ctx.canvas.fitView(false);
    document.documentElement.classList.add('ready');
  });
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot, { once: true });
else boot();
