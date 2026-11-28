/** Right panel tab 3: generated `@jac0xb/ballista` TypeScript SDK code. */

import { generateBallistaSdkCode } from '../../graph/codegen.js';
import type { AppContext, Derived } from '../context.js';
import { copyText, downloadBlob, h, slug } from '../dom.js';
import { highlightLines } from '../highlight.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';
import { renderErrors } from './report.js';

let cache: { version: number; code: string; error?: string } | undefined;

export function renderSdk(ctx: AppContext, d: Derived): HTMLElement[] {
  if (!cache || cache.version !== d.version) {
    try {
      cache = { version: d.version, code: generateBallistaSdkCode(ctx.editor.graph, d.compile) };
    } catch (e) {
      cache = { version: d.version, code: '', error: e instanceof Error ? e.message : String(e) };
    }
  }
  const code = cache.code;
  const name = slug(ctx.editor.graph.meta.name || ctx.editor.graph.meta.id);
  const out: HTMLElement[] = [];
  if (!d.compile.ok) out.push(renderErrors(d.compile.errors, (ids) => ctx.canvas.focusNodes(ids), 'Graph does not compile'));
  out.push(
    h(
      'div',
      { class: 'tab-toolbar' },
      h('span', { class: 'muted small' }, h('code', null, '@jac0xb/ballista'), ` · ${code ? code.split('\n').length : 0} lines`),
      h(
        'div',
        { class: 'btn-row' },
        h('button', { type: 'button', class: 'btn btn-sm', disabled: !code, onClick: async () => toast((await copyText(code)) ? 'Copied' : 'Copy failed', 'success', 1600) }, icon('copy', 13), 'Copy'),
        h('button', { type: 'button', class: 'btn btn-sm', disabled: !code, onClick: () => downloadBlob(`${name}.ts`, code, 'text/typescript') }, icon('download', 13), `${name}.ts`),
      ),
    ),
  );
  if (cache.error) out.push(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Code generation failed: ${cache.error}`)));
  if (!code && !cache.error) {
    out.push(h('div', { class: 'empty-state' }, h('strong', null, 'No SDK code'), h('span', { class: 'muted small' }, 'The generator returned nothing for this graph.')));
    return out;
  }
  const lines = highlightLines(code);
  const gutter = h('div', { class: 'code-gutter', 'aria-hidden': 'true' }, ...lines.map((_, i) => h('div', null, String(i + 1))));
  out.push(h('div', { class: 'code-view mono', dataset: { scrollKey: 'sdk' } }, gutter, h('div', { class: 'code-lines' }, ...lines)));
  return out;
}
