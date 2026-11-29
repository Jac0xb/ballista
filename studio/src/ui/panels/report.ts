/** Reusable calm, wallet-style renderers for a `NaturalLanguageReport` (Signing Preview & Paste-and-Decode). */

import type { CompileDiagnostic } from '../../graph/compiler.js';
import { knownProgram } from '../../nl/registry.js';
import type { NaturalLanguageReport, RiskWarning, ScoreCard, Severity, WalkthroughStep } from '../../nl/types.js';
import { copyText, h, plainText, richText } from '../dom.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';

export type FocusFn = ((nodeIds: string[]) => void) | undefined;

export interface VerdictInfo {
  label: string;
  tone: 'ready' | 'vault' | 'caution' | 'unsafe';
  title: string;
}

export interface PartitionedWalkthrough {
  executionSteps: WalkthroughStep[];
  inputItems: WalkthroughStep[];
}

export interface ChecksSummaryInfo {
  text: string;
  tone: 'ok' | 'warn' | 'bad';
  defaultOpen: boolean;
}

export interface SummaryOptions {
  onCopyMarkdown?: () => void;
  showTitle?: boolean;
}

export interface ReportOptions extends SummaryOptions {
  /** Extra blocks placed inside the Safety & Capability Checks accordion (e.g. decoded header / verifier). */
  checkExtras?: (Node | null | undefined | false)[];
  /** Optional read-only post-condition accordion (used by Decode; Signing uses the interactive trailer builder). */
  includePostConditions?: boolean;
}

const SEV_SHORT: Record<Severity, string> = {
  CRITICAL: 'CRIT',
  HIGH: 'HIGH',
  MEDIUM: 'MED',
  INFO: 'INFO',
};

// --- pure view-model helpers (testable without DOM) ----------------------------------------------------

export function reportVerdict(r: NaturalLanguageReport): VerdictInfo {
  if (!r.ok) {
    return { label: 'ERROR', tone: 'unsafe', title: r.error || 'Template failed verification' };
  }
  if (r.squads.status === 'UNSAFE') {
    return { label: 'UNSAFE', tone: 'unsafe', title: 'Critical security issues — do not sign' };
  }
  if (r.squads.status === 'CAUTION') {
    return { label: 'CAUTION', tone: 'caution', title: r.squads.reasons[0] || 'Review cautions before signing' };
  }
  if (r.vaultEligible && r.usesVaultFeatures) {
    return { label: 'VAULT ELIGIBLE', tone: 'vault', title: 'Satisfies all 6 Strict Vault Gate requirements (CAP_VAULT_ELIGIBLE)' };
  }
  return {
    label: 'READY',
    tone: 'ready',
    title: r.vaultEligible ? 'Ready to sign · satisfies all 6 Strict Vault Gate requirements' : 'Ready to sign',
  };
}

function conciseProgramName(p: { name: string; address: string }): string {
  if (p.name.length <= 16) return p.name;
  return knownProgram(p.address)?.short ?? p.name;
}

export function reportMetaLine(r: NaturalLanguageReport): { text: string; tooltip: string } {
  const parts: string[] = [];
  const tipParts: string[] = [];
  const modeShort =
    r.executionMode === 'inline'
      ? 'RunInline'
      : r.executionMode === 'single-tx'
        ? '1-tx create'
        : r.executionMode === 'chunked'
          ? 'Chunked'
          : 'Too large';

  if (r.payloadBytes > 0) {
    parts.push(`${r.payloadBytes.toLocaleString('en-US')} B · ${modeShort}`);
    tipParts.push(r.executionModeLabel);
  }
  if (r.manifest) {
    const cu = `max ${r.manifest.worstCaseVmCu.toLocaleString('en-US')} CU`;
    parts.push(cu);
    tipParts.push(`Static worst-case VM compute: ${cu}`);
  }
  if (r.unpinnedPrograms.length > 0) {
    const label = `${r.unpinnedPrograms.length} unpinned`;
    parts.push(label);
    tipParts.push(`Unpinned callee${r.unpinnedPrograms.length === 1 ? '' : 's'}: ${r.unpinnedPrograms.join(', ')}`);
  } else if (r.pinnedPrograms.length === 1) {
    const p = r.pinnedPrograms[0]!;
    parts.push(conciseProgramName(p));
    tipParts.push(`Pinned callee: ${p.name}`);
  } else if (r.pinnedPrograms.length > 1) {
    const joined = r.pinnedPrograms.map(conciseProgramName).join(', ');
    parts.push(joined.length <= 24 ? joined : `${r.pinnedPrograms.length} programs`);
    tipParts.push(`Pinned callees: ${r.pinnedPrograms.map((p) => p.name).join(', ')}`);
  } else if (r.ok) {
    parts.push('No external calls');
  }
  if (r.mutability === 'closable') {
    parts.push('Closable');
    tipParts.push('Closable template — creator can replace code at this address');
  } else if (r.mutability === 'unknown' && r.ok) {
    parts.push('Bare bytecode');
    tipParts.push('Bare bytecode does not encode CreateTemplate flags; verify CAP_IMMUTABLE on-chain');
  }
  return { text: parts.join(' · '), tooltip: tipParts.join('\n') };
}

export function partitionWarnings(warnings: RiskWarning[]): { actionable: RiskWarning[]; info: RiskWarning[]; hasHighRisk: boolean } {
  const actionable = warnings.filter((w) => w.severity !== 'INFO');
  const info = warnings.filter((w) => w.severity === 'INFO');
  const hasHighRisk = actionable.some((w) => w.severity === 'CRITICAL' || w.severity === 'HIGH');
  return { actionable, info, hasHighRisk };
}

function renumberClone(steps: WalkthroughStep[], prefix = ''): WalkthroughStep[] {
  return steps.map((s, i) => {
    const num = prefix ? `${prefix}.${i + 1}` : `${i + 1}`;
    return {
      ...s,
      number: num,
      children: s.children?.length ? renumberClone(s.children, num) : undefined,
    };
  });
}

export function partitionWalkthrough(steps: WalkthroughStep[], opts: { compactTrailer?: boolean } = {}): PartitionedWalkthrough {
  const inputItems: WalkthroughStep[] = [];
  const rawExec: WalkthroughStep[] = [];
  for (const s of steps) {
    if (s.kind === 'setup') continue;
    if (s.kind === 'input') {
      if (s.children?.length) inputItems.push(...s.children);
      else inputItems.push(s);
      continue;
    }
    if (s.kind === 'trailer' && opts.compactTrailer && s.children?.length) {
      rawExec.push({
        ...s,
        text: `Enforce **${s.children.length} Lighthouse post-condition${s.children.length === 1 ? '' : 's'}** after the run (any failure reverts).`,
        children: undefined,
      });
      continue;
    }
    rawExec.push(s);
  }
  return { executionSteps: renumberClone(rawExec), inputItems };
}

export function checksSummary(r: NaturalLanguageReport): ChecksSummaryInfo {
  const total = r.scorecard.length;
  const failed = r.scorecard.filter((c) => c.status === 'fail').length;
  const warned = r.scorecard.filter((c) => c.status === 'warn').length;
  const issues = failed + warned;
  const hasHighRisk = r.counts.critical > 0 || r.counts.high > 0;
  if (issues === 0 && !hasHighRisk) {
    return { text: total ? `${total}/${total} passed` : 'Passed', tone: 'ok', defaultOpen: false };
  }
  if (failed > 0 || hasHighRisk) {
    const count = Math.max(issues, r.counts.critical + r.counts.high);
    return { text: `${count} issue${count === 1 ? '' : 's'}`, tone: 'bad', defaultOpen: hasHighRisk };
  }
  return { text: `${issues} caution${issues === 1 ? '' : 's'}`, tone: 'warn', defaultOpen: false };
}

// --- shared primitives --------------------------------------------------------------------------------

export function card(title: string, _iconName: string | undefined, ...children: (Node | null | undefined | false)[]): HTMLElement {
  return h('section', { class: 'rcard' }, h('header', { class: 'rcard-head' }, h('h3', null, title)), ...children.filter((c): c is Node => !!c));
}

export function accordion(
  opts: {
    key: string;
    title: string;
    summary?: string;
    summaryTone?: 'ok' | 'warn' | 'bad' | 'muted';
    open?: boolean;
    forceOpen?: boolean;
    className?: string;
  },
  ...children: (Node | null | undefined | false)[]
): HTMLElement {
  return h(
    'details',
    {
      class: ['acc', opts.className],
      open: opts.open,
      dataset: { accKey: opts.key, accForceOpen: opts.forceOpen ? 'true' : 'false' },
    },
    h(
      'summary',
      { class: 'acc-head' },
      h('span', { class: 'acc-caret', 'aria-hidden': 'true' }),
      h('span', { class: 'acc-title' }, opts.title),
      opts.summary ? h('span', { class: ['acc-meta mono', opts.summaryTone && `tone-${opts.summaryTone}`] }, opts.summary) : null,
    ),
    h('div', { class: 'acc-body' }, ...children.filter((c): c is Node => !!c)),
  );
}

export function copyChip(label: string, value: string, opts: { short?: boolean } = {}): HTMLElement {
  const shown = opts.short && value.length > 20 ? `${value.slice(0, 10)}…${value.slice(-8)}` : value;
  return h(
    'div',
    { class: 'copy-row' },
    h('span', { class: 'copy-label' }, label),
    h('code', { class: 'copy-value mono', title: value }, shown || '—'),
    h(
      'button',
      {
        type: 'button',
        class: 'icon-btn',
        title: `Copy ${label}`,
        disabled: !value,
        onClick: async () => toast((await copyText(value)) ? 'Copied' : 'Copy failed', 'success', 1400),
      },
      icon('copy', 13),
    ),
  );
}

export function renderErrors(errors: CompileDiagnostic[], focus: FocusFn, title = 'Compile failed'): HTMLElement {
  return h(
    'section',
    { class: 'rcard rcard-errors' },
    h('header', { class: 'rcard-head' }, h('h3', null, title), h('span', { class: 'num' }, `${errors.length} error${errors.length === 1 ? '' : 's'}`)),
    h('p', { class: 'muted small' }, 'Click an error to find its block.'),
    h(
      'ol',
      { class: 'err-list' },
      ...errors.map((e) =>
        h(
          'li',
          null,
          h(
            'button',
            { type: 'button', class: ['err-item', e.nodeId && 'clickable'], disabled: !e.nodeId || !focus, onClick: () => e.nodeId && focus?.([e.nodeId]) },
            h('span', { class: 'err-dot' }),
            h('span', { class: 'err-msg' }, e.message),
            e.nodeId ? h('span', { class: 'err-target mono' }, e.nodeId) : e.accountName ? h('span', { class: 'err-target mono' }, e.accountName) : null,
          ),
        ),
      ),
    ),
  );
}

// --- Element 1: Verdict + Action-First Summary --------------------------------------------------------

export function renderSummary(r: NaturalLanguageReport, opts: SummaryOptions = {}): HTMLElement {
  const verdict = reportVerdict(r);
  const meta = reportMetaLine(r);
  return h(
    'section',
    { class: `report-hero tone-${verdict.tone}` },
    h(
      'div',
      { class: 'verdict-row' },
      h('span', { class: `verdict-pill verdict-${verdict.tone}`, title: verdict.title }, verdict.label),
      meta.text ? h('span', { class: 'verdict-meta mono', title: meta.tooltip }, meta.text) : null,
      opts.onCopyMarkdown
        ? h(
            'button',
            {
              type: 'button',
              class: 'icon-btn verdict-copy',
              title: 'Copy full signing report as Markdown',
              'aria-label': 'Copy signing report as Markdown',
              onClick: opts.onCopyMarkdown,
            },
            icon('copy', 13),
          )
        : null,
    ),
    opts.showTitle && r.title ? h('h3', { class: 'report-title' }, r.title) : null,
    r.executiveSummary ? h('p', { class: 'exec-summary' }, ...richText(r.executiveSummary)) : h('p', { class: 'muted' }, 'No summary yet.'),
  );
}

// --- Element 2: Real Warnings ONLY (CRITICAL / HIGH / MEDIUM) -----------------------------------------

export function renderWarnings(warnings: RiskWarning[], focus: FocusFn): HTMLElement | null {
  const { actionable } = partitionWarnings(warnings);
  if (!actionable.length) return null;

  const crit = actionable.filter((w) => w.severity === 'CRITICAL').length;
  const high = actionable.filter((w) => w.severity === 'HIGH').length;
  const med = actionable.filter((w) => w.severity === 'MEDIUM').length;
  const countParts = [
    crit ? `${crit} critical` : '',
    high ? `${high} high` : '',
    med ? `${med} medium` : '',
  ].filter(Boolean);

  return h(
    'section',
    { class: 'report-warnings' },
    h(
      'div',
      { class: 'section-head' },
      h('span', { class: ['section-kicker mono', crit ? 'is-crit' : 'is-warn'] }, 'Warnings'),
      h('span', { class: 'section-meta mono' }, countParts.join(' · ')),
    ),
    h(
      'div',
      { class: 'warn-stack' },
      ...actionable.map((w) =>
        h(
          'details',
          { class: `warn sev-b-${w.severity.toLowerCase()}`, open: w.severity === 'CRITICAL' },
          h(
            'summary',
            null,
            h('span', { class: `sev-chip sev-${w.severity.toLowerCase()}` }, SEV_SHORT[w.severity]),
            h('span', { class: 'warn-title' }, ...richText(w.title)),
            w.nodeIds?.length && focus
              ? h(
                  'button',
                  {
                    type: 'button',
                    class: 'btn btn-xs btn-ghost warn-focus',
                    title: 'Highlight block on sheet',
                    onClick: (e: MouseEvent) => {
                      e.preventDefault();
                      e.stopPropagation();
                      focus(w.nodeIds!);
                    },
                  },
                  'Show',
                )
              : null,
          ),
          h('p', { class: 'warn-detail' }, ...richText(w.detail)),
          w.remediation
            ? h(
                'p',
                { class: 'warn-fix' },
                h('span', { class: 'warn-fix-label' }, 'Fix'),
                ...richText(w.remediation),
                w.pcs?.length ? h('span', { class: 'warn-pcs-inline mono' }, ` · pc ${w.pcs.map((p) => String(p).padStart(4, '0')).join(', ')}`) : null,
              )
            : null,
        ),
      ),
    ),
  );
}

// --- Element 3: Clean Execution Steps ("What happens") ------------------------------------------------

export function renderWalkthrough(steps: WalkthroughStep[], focus: FocusFn, opts: { compactTrailer?: boolean } = {}): HTMLElement | null {
  const { executionSteps } = partitionWalkthrough(steps, opts);
  if (!executionSteps.length) return null;

  const list = (items: WalkthroughStep[], depth: number): HTMLElement =>
    h(
      'ol',
      { class: `walk walk-d${depth}` },
      ...items.map((s) => {
        const clickable = !!(s.nodeIds?.length && focus);
        return h(
          'li',
          { class: ['walk-step', `wk-s-${s.kind}`, s.severity && `sev-t-${s.severity.toLowerCase()}`] },
          h(
            clickable ? 'button' : 'div',
            {
              class: ['walk-line', clickable && 'clickable'],
              type: clickable ? 'button' : undefined,
              onClick: clickable ? () => focus?.(s.nodeIds!) : undefined,
              title: clickable ? `Click to highlight block${s.pc !== undefined ? ` (pc ${s.pc})` : ''}` : s.pc !== undefined ? `pc ${s.pc}` : undefined,
            },
            h('span', { class: 'walk-num mono' }, s.number),
            h('span', { class: 'walk-text' }, ...richText(s.text)),
            s.severity && s.severity !== 'INFO' ? h('span', { class: `sev-chip sev-${s.severity.toLowerCase()}` }, SEV_SHORT[s.severity]) : null,
          ),
          s.children?.length ? list(s.children, depth + 1) : null,
        );
      }),
    );

  return h(
    'section',
    { class: 'report-steps' },
    h(
      'div',
      { class: 'section-head' },
      h('h3', { class: 'section-kicker mono' }, 'What happens'),
      h('span', { class: 'section-meta mono' }, `${executionSteps.length} step${executionSteps.length === 1 ? '' : 's'}`),
    ),
    list(executionSteps, 0),
  );
}

// --- Accordion 1: Safety & Capability Checks (Scorecard + Squads + Hashes + INFO notes) ---------------

function renderCompactScorecard(cards: ScoreCard[], focus: FocusFn): HTMLElement | null {
  if (!cards.length) return null;
  return h(
    'div',
    { class: 'check-list' },
    ...cards.map((c) => {
      const clickable = !!(c.nodeIds?.length && focus);
      const showDetail = c.status === 'fail' || c.status === 'warn';
      return h(
        clickable ? 'button' : 'div',
        {
          class: ['check-row', `st-${c.status}`, clickable && 'clickable'],
          type: clickable ? 'button' : undefined,
          title: plainText(c.detail),
          onClick: clickable ? () => focus?.(c.nodeIds!) : undefined,
        },
        h(
          'div',
          { class: 'check-main' },
          h('span', { class: 'check-dot' }),
          h('span', { class: 'check-title' }, c.title),
          h('span', { class: 'check-val mono' }, ...richText(c.value)),
        ),
        showDetail ? h('div', { class: 'check-detail' }, ...richText(c.detail)) : null,
      );
    }),
  );
}

export function renderChecksAccordion(
  r: NaturalLanguageReport,
  focus: FocusFn,
  extras: (Node | null | undefined | false)[] = [],
): HTMLElement {
  const summary = checksSummary(r);
  const { info } = partitionWarnings(r.warnings);
  const sq = r.squads;
  const payloadHash = sq.payloadHashHex || r.payloadHashHex;

  return accordion(
    {
      key: 'checks',
      title: 'Safety & Capability Checks',
      summary: summary.text,
      summaryTone: summary.tone,
      open: summary.defaultOpen,
      forceOpen: summary.defaultOpen,
      className: summary.defaultOpen ? 'acc-alert' : undefined,
    },
    renderCompactScorecard(r.scorecard, focus),
    h(
      'div',
      { class: 'check-sub' },
      h(
        'div',
        { class: 'check-sub-head' },
        h('span', { class: 'mono' }, 'Squads v4 / RunChecked'),
        h('span', { class: `sq-pill sq-${sq.status.toLowerCase()} mono` }, sq.status),
      ),
      sq.reasons.length ? h('ul', { class: 'reason-list compact' }, ...sq.reasons.map((x) => h('li', null, ...richText(x)))) : null,
      h(
        'div',
        { class: 'copy-stack' },
        copyChip('required_cap_flags', sq.requiredCapFlagsHex),
        payloadHash ? copyChip('payload_hash', payloadHash, { short: true }) : null,
        r.calleeSetHashHex ? copyChip('callee_set_hash', r.calleeSetHashHex, { short: true }) : null,
      ),
    ),
    info.length
      ? h(
          'div',
          { class: 'check-sub' },
          h('div', { class: 'check-sub-head' }, h('span', { class: 'mono' }, `Notes (${info.length})`)),
          h(
            'div',
            { class: 'info-notes' },
            ...info.map((w) =>
              h(
                'div',
                { class: 'info-note' },
                h(
                  'div',
                  { class: 'info-note-head' },
                  h('span', { class: 'info-note-title' }, ...richText(w.title)),
                  w.nodeIds?.length && focus
                    ? h(
                        'button',
                        {
                          type: 'button',
                          class: 'btn btn-xs btn-ghost',
                          title: 'Highlight block on sheet',
                          onClick: () => focus(w.nodeIds!),
                        },
                        'Show',
                      )
                    : null,
                ),
                h('p', { class: 'info-note-detail' }, ...richText(w.detail)),
              ),
            ),
          ),
        )
      : null,
    ...extras,
  );
}

// --- Accordion 2: Accounts & Inputs -------------------------------------------------------------------

export function renderAccountsInputsAccordion(r: NaturalLanguageReport): HTMLElement | null {
  const { inputItems } = partitionWalkthrough(r.walkthrough);
  const total = r.accounts.length + inputItems.length;
  if (total === 0) return null;

  const metaParts = [
    r.accounts.length ? `${r.accounts.length} acct${r.accounts.length === 1 ? '' : 's'}` : '',
    inputItems.length ? `${inputItems.length} input${inputItems.length === 1 ? '' : 's'}` : '',
  ].filter(Boolean);

  return accordion(
    {
      key: 'accounts',
      title: `Accounts & Inputs (${total})`,
      summary: metaParts.join(' · '),
      summaryTone: 'muted',
      open: false,
    },
    r.accounts.length
      ? h(
          'div',
          { class: 'acct-table' },
          ...r.accounts.map((a) =>
            h(
              'div',
              { class: 'acct-line' },
              h('span', { class: 'slot-chip mono' }, a.slot),
              h('span', { class: 'acct-name' }, a.name, a.knownAs ? h('span', { class: 'muted small' }, ` · ${a.knownAs}`) : null),
              h('span', { class: 'acct-role small' }, ...richText(a.role)),
              a.flags.length || a.pins.length
                ? h(
                    'span',
                    { class: 'acct-flags' },
                    ...a.flags.map((f) => h('span', { class: 'mini-chip' }, f)),
                    ...a.pins.map((p) => h('span', { class: 'mini-chip pin', title: p }, p.length > 28 ? `${p.slice(0, 26)}…` : p)),
                  )
                : null,
            ),
          ),
        )
      : null,
    inputItems.length
      ? h(
          'div',
          { class: 'check-sub' },
          h('div', { class: 'check-sub-head' }, h('span', { class: 'mono' }, 'Caller inputs & groups')),
          h(
            'ul',
            { class: 'input-ref-list' },
            ...inputItems.map((it) => h('li', null, ...richText(it.text))),
          ),
        )
      : null,
  );
}

// --- Read-only Post-Conditions Accordion (used by Decode tab) -----------------------------------------

export function renderReadonlyPostConditions(r: NaturalLanguageReport): HTMLElement | null {
  if (!r.postConditions.length) return null;
  const totalBytes = r.trailerBytes ? ` · ${r.trailerBytes} B` : '';
  return accordion(
    {
      key: 'decoded-pc',
      title: 'Lighthouse Post-Conditions',
      summary: `${r.postConditions.length} attached${totalBytes}`,
      summaryTone: 'ok',
      open: true,
    },
    h(
      'div',
      { class: 'pc-compact-list' },
      ...r.postConditions.map((e) =>
        h(
          'div',
          { class: 'pc-compact-row' },
          h('span', { class: 'slot-chip mono' }, `#${e.index}`),
          h('div', { class: 'pc-compact-text' }, ...richText(e.text)),
          h('span', { class: 'mini-chip mono', title: `${e.wireKind} on ${e.account}` }, `${e.recordBytes} B`),
        ),
      ),
    ),
  );
}

/** Full calm wallet-style report (used by Decode tab). */
export function renderReport(r: NaturalLanguageReport, focus: FocusFn, opts: ReportOptions = {}): HTMLElement[] {
  const out: (HTMLElement | null)[] = [];
  if (r.error) {
    out.push(h('section', { class: 'rcard rcard-errors' }, h('header', { class: 'rcard-head' }, h('h3', null, 'Report error')), h('p', null, r.error)));
  }
  const hasPc = Boolean(opts.includePostConditions && r.postConditions.length > 0);
  out.push(
    renderSummary(r, opts),
    renderWarnings(r.warnings, focus),
    renderWalkthrough(r.walkthrough, focus, { compactTrailer: hasPc }),
  );
  const accordions = [
    renderChecksAccordion(r, focus, opts.checkExtras),
    renderAccountsInputsAccordion(r),
    hasPc ? renderReadonlyPostConditions(r) : null,
  ].filter((x): x is HTMLElement => !!x);
  if (accordions.length) out.push(h('div', { class: 'report-accordions' }, ...accordions));
  return out.filter((x): x is HTMLElement => !!x);
}
