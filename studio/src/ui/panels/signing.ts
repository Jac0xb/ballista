/** Right panel tab 1: Signing Preview — calm, wallet-style progressive disclosure. */

import { formatReportMarkdown } from '../../nl/explain.js';
import type { AppContext, Derived } from '../context.js';
import { copyText, h } from '../dom.js';
import { toast } from '../toast.js';
import { renderAccountsInputsAccordion, renderChecksAccordion, renderErrors, renderSummary, renderWalkthrough, renderWarnings } from './report.js';
import { renderTrailerBuilder } from './trailer.js';

export function renderSigning(ctx: AppContext, d: Derived): HTMLElement[] {
  const focus = (ids: string[]) => ctx.canvas.focusNodes(ids);
  const r = d.report;
  const out: (HTMLElement | null)[] = [];

  if (!d.compile.ok) out.push(renderErrors(d.compile.errors, focus));

  const onCopyMarkdown = async () => {
    let md = '';
    try {
      md = formatReportMarkdown(r);
    } catch {
      md = '';
    }
    if (!md) md = `# ${r.title}\n\n${r.executiveSummary}`;
    toast((await copyText(md)) ? 'Copied report as Markdown' : 'Copy failed', 'success', 1800);
  };

  // Above the fold: ONLY 3 crisp, breathing elements:
  // 1. Verdict + Action-First Summary
  // 2. Real Warnings (CRITICAL / HIGH / MEDIUM only — omitted when clear)
  // 3. Clean Execution Steps ("What happens")
  out.push(
    renderSummary(r, { onCopyMarkdown }),
    renderWarnings(r.warnings, focus),
    renderWalkthrough(r.walkthrough, focus, { compactTrailer: true }),
  );

  // Power-user & audit details tucked behind clean accordions:
  const accordions = [
    renderChecksAccordion(r, focus),
    renderAccountsInputsAccordion(r),
    renderTrailerBuilder(ctx, d),
  ].filter((x): x is HTMLElement => !!x);

  if (accordions.length) out.push(h('div', { class: 'report-accordions' }, ...accordions));
  return out.filter((x): x is HTMLElement => !!x);
}
