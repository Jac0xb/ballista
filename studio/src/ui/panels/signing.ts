/** Right panel tab 1: Signing Preview. */

import type { AppContext, Derived } from '../context.js';
import { copyText, h } from '../dom.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';
import { formatReportMarkdown } from '../../nl/explain.js';
import { renderAccounts, renderErrors, renderScorecard, renderSquads, renderSummary, renderWalkthrough, renderWarnings } from './report.js';
import { renderTrailerBuilder } from './trailer.js';

export function renderSigning(ctx: AppContext, d: Derived): HTMLElement[] {
  const focus = (ids: string[]) => ctx.canvas.focusNodes(ids);
  const r = d.report;
  const out: (HTMLElement | null)[] = [];
  if (!d.compile.ok) out.push(renderErrors(d.compile.errors, focus));
  out.push(
    h(
      'div',
      { class: 'tab-toolbar' },
      h('span', { class: 'muted small' }, 'What the signer agrees to.'),
      h(
        'button',
        {
          type: 'button',
          class: 'btn btn-xs btn-ghost',
          title: 'Copy the full signing report as Markdown',
          onClick: async () => {
            let md = '';
            try {
              md = formatReportMarkdown(r);
            } catch {
              md = '';
            }
            if (!md) md = `# ${r.title}\n\n${r.executiveSummary}`;
            toast((await copyText(md)) ? 'Copied as Markdown' : 'Copy failed', 'success', 1800);
          },
        },
        icon('copy', 12),
        'Markdown',
      ),
    ),
  );
  out.push(renderSummary(r), renderScorecard(r.scorecard, focus), renderSquads(r), renderWarnings(r.warnings, focus), renderWalkthrough(r.walkthrough, focus), renderTrailerBuilder(ctx, d), renderAccounts(r));
  return out.filter((x): x is HTMLElement => !!x);
}
