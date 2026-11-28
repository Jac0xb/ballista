/** Reusable renderers for a `NaturalLanguageReport` (Signing Preview & Paste-and-Decode). */

import type { CompileDiagnostic } from '../../graph/compiler.js';
import type { NaturalLanguageReport, RiskWarning, ScoreCard, Severity, WalkthroughKind, WalkthroughStep } from '../../nl/types.js';
import { copyText, h, plainText, richText } from '../dom.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';

export type FocusFn = ((nodeIds: string[]) => void) | undefined;

const SEVERITIES: Severity[] = ['CRITICAL', 'HIGH', 'MEDIUM', 'INFO'];
const WALK_GLYPH: Record<WalkthroughKind, string> = {
  setup: 'AC',
  input: 'IN',
  read: 'RD',
  math: 'MA',
  guard: 'RQ',
  branch: 'IF',
  loop: 'LP',
  cpi: 'CPI',
  security: 'SC',
  output: 'OUT',
  trailer: 'PC',
  info: 'i',
};

export function card(title: string, _iconName: string | undefined, ...children: (Node | null | undefined | false)[]): HTMLElement {
  return h('section', { class: 'rcard' }, h('header', { class: 'rcard-head' }, h('h3', null, title)), ...children.filter((c): c is Node => !!c));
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
    h('header', { class: 'rcard-head' }, h('h3', null, `${title}`), h('span', { class: 'num' }, `${errors.length} error${errors.length === 1 ? '' : 's'}`)),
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

const MUTABILITY_TEXT: Record<string, string> = {
  immutable: 'Immutable',
  closable: 'Closable',
  unknown: 'Mutability unknown (bare bytecode)',
};

export function renderSummary(r: NaturalLanguageReport): HTMLElement {
  const counts = r.counts;
  const mut = r.mutability ?? (r.immutable ? 'immutable' : 'unknown');
  const modeShort =
    r.executionMode === 'inline'
      ? 'RunInline'
      : r.executionMode === 'single-tx'
        ? '1-tx create'
        : r.executionMode === 'chunked'
          ? 'Chunked'
          : 'Too large';
  const cuText = r.manifest ? `max ${r.manifest.worstCaseVmCu.toLocaleString('en-US')} CU` : undefined;
  const specPills: (HTMLElement | null)[] = [
    r.payloadBytes > 0 ? h('span', { class: 'spec-pill mono', title: r.executionModeLabel }, `${r.payloadBytes.toLocaleString('en-US')} B · ${modeShort}`) : null,
    cuText ? h('span', { class: 'spec-pill mono', title: 'Static worst-case VM compute bound' }, cuText) : null,
    r.vaultEligible ? h('span', { class: 'spec-pill spec-vault', title: 'Satisfies all 6 Strict Vault Gate requirements (CAP_VAULT_ELIGIBLE)' }, 'VAULT ELIGIBLE') : null,
    mut === 'unknown'
      ? h('span', { class: 'spec-pill spec-mut', title: 'Bare bytecode does not encode CreateTemplate flags; verify CAP_IMMUTABLE on-chain via RunChecked' }, 'Bare bytecode · verify CAP_IMMUTABLE on-chain')
      : null,
  ];
  const signerList = [
    ...r.signers,
    ...(r.vaultSigners ?? []).map((v) => `${v} (vault PDA)`),
  ];
  return h(
    'section',
    { class: `rcard rcard-summary ${counts.critical ? 'is-critical' : counts.high ? 'is-high' : ''}` },
    h('header', { class: 'rcard-head' }, h('h3', null, r.title || 'Summary'), h('span', { class: `mut-chip mut-${mut}` }, MUTABILITY_TEXT[mut] ?? mut)),
    r.executiveSummary ? h('p', { class: 'exec-summary' }, ...richText(r.executiveSummary)) : h('p', { class: 'muted' }, 'No summary yet.'),
    specPills.some(Boolean) ? h('div', { class: 'spec-pills' }, ...specPills) : null,
    h(
      'dl',
      { class: 'summary-facts' },
      h('div', null, h('dt', null, 'Signers'), h('dd', null, signerList.length ? signerList.join(', ') : 'none')),
      h('div', null, h('dt', null, 'Checks'), h('dd', null, h('span', { class: 'num' }, String(r.preChecks ?? 0)), ' before CPI · ', h('span', { class: 'num' }, String(r.postChecks ?? 0)), ' after')),
      counts.critical || counts.high || counts.medium
        ? h(
            'div',
            null,
            h('dt', null, 'Warnings'),
            h(
              'dd',
              { class: 'sev-line' },
              counts.critical ? h('span', { class: 'sev-text sev-critical' }, `${counts.critical} critical`) : null,
              counts.high ? h('span', { class: 'sev-text sev-high' }, `${counts.high} high`) : null,
              counts.medium ? h('span', { class: 'sev-text sev-medium' }, `${counts.medium} medium`) : null,
            ),
          )
        : null,
    ),
  );
}

export function renderScorecard(cards: ScoreCard[], focus: FocusFn): HTMLElement | null {
  if (!cards.length) return null;
  return card(
    'Scorecard',
    'shield',
    h(
      'div',
      { class: 'score-grid' },
      ...cards.map((c) => {
        const clickable = !!(c.nodeIds?.length && focus);
        return h(
          clickable ? 'button' : 'div',
          { class: ['score', `st-${c.status}`, clickable && 'clickable'], type: clickable ? 'button' : undefined, title: plainText(c.detail), onClick: clickable ? () => focus?.(c.nodeIds!) : undefined },
          h('div', { class: 'score-top' }, h('span', { class: 'score-dot' }), h('span', { class: 'score-title' }, c.title)),
          h('div', { class: 'score-value' }, ...richText(c.value)),
          c.meter !== undefined ? h('div', { class: 'meter' }, h('div', { class: 'meter-fill', style: { width: `${Math.max(0, Math.min(1, c.meter)) * 100}%` } })) : null,
          h('div', { class: 'score-detail' }, ...richText(c.detail)),
        );
      }),
    ),
  );
}

export function renderSquads(r: NaturalLanguageReport): HTMLElement {
  const sq = r.squads;
  return h(
    'section',
    { class: `rcard rcard-squads sq-${sq.status.toLowerCase()}` },
    h('header', { class: 'rcard-head' }, h('h3', null, 'Squads v4 readiness')),
    h('div', { class: 'squads-status' }, h('span', { class: `sq-chip sq-${sq.status.toLowerCase()}` }, sq.status), h('span', { class: 'muted small' }, sq.status === 'READY' ? 'Ready to propose as an immutable RunChecked envelope.' : sq.status === 'CAUTION' ? 'Read the reasons before proposing.' : 'Do not propose this.')),
    copyChip('RunChecked required_cap_flags', sq.requiredCapFlagsHex),
    copyChip('payload_hash', sq.payloadHashHex || r.payloadHashHex, { short: true }),
    sq.reasons.length ? h('ul', { class: 'reason-list' }, ...sq.reasons.map((x) => h('li', null, ...richText(x)))) : null,
  );
}

export function renderWarnings(warnings: RiskWarning[], focus: FocusFn): HTMLElement {
  if (!warnings.length) return card('Warnings', 'shieldAlert', h('div', { class: 'all-clear' }, 'No warnings.'));
  const groups = SEVERITIES.map((s) => ({ s, items: warnings.filter((w) => w.severity === s) })).filter((g) => g.items.length);
  return card(
    'Warnings',
    'shieldAlert',
    ...groups.map((g) =>
      h(
        'div',
        { class: 'warn-group' },
        h('div', { class: 'warn-group-head' }, h('span', { class: `sev-chip sev-${g.s.toLowerCase()}` }, g.s), h('span', { class: 'muted small' }, `${g.items.length}`)),
        ...g.items.map((w) =>
          h(
            'details',
            { class: `warn sev-b-${w.severity.toLowerCase()}`, open: w.severity === 'CRITICAL' },
            h(
              'summary',
              null,
              h('span', { class: 'warn-title' }, ...richText(w.title)),
              w.nodeIds?.length && focus
                ? h(
                    'button',
                    {
                      type: 'button',
                      class: 'btn btn-xs btn-ghost warn-focus',
                      title: 'Show on sheet',
                      onClick: (e: MouseEvent) => {
                        e.preventDefault();
                        focus(w.nodeIds!);
                      },
                    },
                    `Show ${w.nodeIds.length}`,
                  )
                : null,
            ),
            h('p', { class: 'warn-detail' }, ...richText(w.detail)),
            w.remediation ? h('p', { class: 'warn-fix' }, h('span', { class: 'warn-fix-label' }, 'Fix'), ...richText(w.remediation)) : null,
            w.pcs?.length ? h('div', { class: 'warn-pcs mono' }, `pc ${w.pcs.map((p) => String(p).padStart(4, '0')).join(', ')}`) : null,
          ),
        ),
      ),
    ),
  );
}

export function renderWalkthrough(steps: WalkthroughStep[], focus: FocusFn): HTMLElement | null {
  if (!steps.length) return null;
  const list = (items: WalkthroughStep[], depth: number): HTMLElement =>
    h(
      'ol',
      { class: `walk walk-d${depth}` },
      ...items.map((s) => {
        const clickable = !!(s.nodeIds?.length && focus);
        return h(
          'li',
          { class: ['walk-step', s.severity && `sev-t-${s.severity.toLowerCase()}`] },
          h(
            clickable ? 'button' : 'div',
            { class: ['walk-line', clickable && 'clickable'], type: clickable ? 'button' : undefined, onClick: clickable ? () => focus?.(s.nodeIds!) : undefined, title: s.pc !== undefined ? `pc ${s.pc}` : undefined },
            h('span', { class: `walk-num mono` }, s.number),
            h('span', { class: `walk-glyph wk-${s.kind}`, title: s.kind }, WALK_GLYPH[s.kind] ?? '•'),
            h('span', { class: 'walk-text' }, ...richText(s.text)),
            s.severity && s.severity !== 'INFO' ? h('span', { class: `sev-chip sev-${s.severity.toLowerCase()}` }, s.severity) : null,
          ),
          s.children?.length ? list(s.children, depth + 1) : null,
        );
      }),
    );
  return card('Walkthrough', 'file', list(steps, 0));
}

export function renderAccounts(r: NaturalLanguageReport): HTMLElement | null {
  if (!r.accounts.length) return null;
  return card(
    'Accounts',
    'database',
    h(
      'div',
      { class: 'acct-table' },
      ...r.accounts.map((a) =>
        h(
          'div',
          { class: 'acct-line' },
          h('span', { class: 'slot-chip mono' }, a.slot),
          h('span', { class: 'acct-name' }, a.name, a.knownAs ? h('span', { class: 'muted small' }, ` · ${a.knownAs}`) : null),
          h('span', { class: 'acct-role small' }, ...richText(a.role)),
          h('span', { class: 'acct-flags' }, ...a.flags.map((f) => h('span', { class: 'mini-chip' }, f)), ...a.pins.map((p) => h('span', { class: 'mini-chip pin', title: p }, p.length > 28 ? `${p.slice(0, 26)}…` : p))),
        ),
      ),
    ),
  );
}

/** Full report body (used by the decode tab). */
export function renderReport(r: NaturalLanguageReport, focus: FocusFn): HTMLElement[] {
  const out: (HTMLElement | null)[] = [];
  if (r.error) out.push(h('section', { class: 'rcard rcard-errors' }, h('header', { class: 'rcard-head' }, h('h3', null, 'Report error')), h('p', null, r.error)));
  out.push(renderSummary(r), renderWarnings(r.warnings, focus), renderScorecard(r.scorecard, focus), renderSquads(r), renderWalkthrough(r.walkthrough, focus), renderAccounts(r));
  return out.filter((x): x is HTMLElement => !!x);
}
