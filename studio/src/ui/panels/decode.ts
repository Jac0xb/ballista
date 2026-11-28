/** Right panel tab 2: paste raw BVM2 / TemplateAccount / GrantAccount / FeeConfig bytes, decode, explain, load into flowchart. */

import {
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  EMPTY_BOUND_PARAMS_HASH,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  GRANT_FLAG_REVOKED,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_TEMPLATE_FEE_LAMPORTS,
} from '../../bvm2/constants.js';
import { compareBytes, encodeBase58, hexEncode, sha256 } from '../../bvm2/crypto.js';
import { encodeFeeConfigAccount, encodeGrantAccount } from '../../bvm2/wire.js';
import { decodePastedTemplate, type DecodeResult } from '../../decode.js';
import { compileGraphToBvm2 } from '../../graph/compiler.js';
import { libraryTemplate } from '../../templates/library.js';
import type { AppContext } from '../context.js';
import { debounce, fmtInt, h } from '../dom.js';
import { icon } from '../icons.js';
import { openMenu } from '../popover.js';
import { toast } from '../toast.js';
import { renderCapGrid, renderDisassembly, renderManifest, renderSizeMeter } from './bytecode.js';
import { accordion, copyChip, renderReport } from './report.js';

function formatSolLamports(lamports: bigint): string {
  const whole = lamports / 1_000_000_000n;
  const frac = (lamports % 1_000_000_000n).toString().padStart(9, '0').replace(/0+$/, '');
  const sol = frac ? `${whole.toLocaleString('en-US')}.${frac}` : whole.toLocaleString('en-US');
  return `${sol} SOL (${lamports.toLocaleString('en-US')} ${lamports === 1n ? 'lamport' : 'lamports'})`;
}

export function createDecodePanel(ctx: AppContext): HTMLElement {
  let result: DecodeResult | undefined;
  let thrown: string | undefined;

  const input = h('textarea', {
    class: 'field-input field-textarea mono decode-input',
    rows: '4',
    spellcheck: false,
    placeholder: 'Paste BVM2 bytecode, TemplateAccount (128 B + payload), GrantAccount (200–328 B), or FeeConfig (88 B) in hex or base64',
  });
  const trailer = h('input', {
    class: 'field-input mono',
    type: 'text',
    spellcheck: false,
    placeholder: 'Optional Lighthouse trailer (hex / base64)',
  });
  const resultEl = h('div', { class: 'decode-result' });

  const run = () => {
    const text = input.value.trim();
    result = undefined;
    thrown = undefined;
    if (text) {
      try {
        result = decodePastedTemplate(text, trailer.value.trim() || undefined);
      } catch (e) {
        thrown = e instanceof Error ? e.message : String(e);
      }
    }
    renderResult();
  };
  const auto = debounce(run, 280);
  input.addEventListener('input', auto);
  trailer.addEventListener('input', auto);

  const presetHex = (id: string) => {
    const t = libraryTemplate(id);
    if (!t) return '';
    const r = compileGraphToBvm2(t.build());
    return r.bytes ? hexEncode(r.bytes) : '';
  };

  const sampleGrantHex = () => {
    const t = libraryTemplate('vault-ai-payment-agent');
    const c = t ? compileGraphToBvm2(t.build()) : undefined;
    const hash = c?.bytes ? sha256(c.bytes) : new Uint8Array(32);
    const owner = Uint8Array.from({ length: 32 }, (_, i) => (i + 1) & 0xff);
    const policyTemplate = Uint8Array.from({ length: 32 }, (_, i) => (i * 3 + 7) & 0xff);
    const delegate = Uint8Array.from({ length: 32 }, (_, i) => (i * 5 + 11) & 0xff);
    const boundHash = sha256(new Uint8Array([0x00, 0xca, 0x9a, 0x3b, 0, 0, 0, 0, 0x00, 0xca, 0x9a, 0x3b, 0, 0, 0, 0]));
    const state = new Uint8Array(16);
    const dv = new DataView(state.buffer);
    dv.setBigInt64(0, 1_760_000_000n, true);
    dv.setBigUint64(8, 250_000_000n, true);
    return hexEncode(
      encodeGrantAccount(
        {
          owner,
          policyTemplate,
          templatePayloadHash: hash,
          delegate,
          boundParamsHash: boundHash,
          salt: 0,
          grantId: 1,
          bump: 254,
          vaultBump: 253,
          flags: 0,
          stateLen: 16,
          runsUsed: 2,
          maxRuns: 100,
          expiryTs: 1_790_000_000n,
          readySlot: 0n,
        },
        state,
      ),
    );
  };

  const sampleFeeConfigHex = () => {
    const authority = Uint8Array.from({ length: 32 }, (_, i) => (i * 7 + 13) & 0xff);
    const treasury = Uint8Array.from({ length: 32 }, (_, i) => (i * 11 + 19) & 0xff);
    return hexEncode(
      encodeFeeConfigAccount({
        bump: 254,
        flags: 0,
        authority,
        treasury,
        templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
        grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
      }),
    );
  };

  const load = (hex: string, label: string, trailerHex = '') => {
    if (!hex) {
      toast(`${label} does not compile`, 'error');
      return;
    }
    input.value = hex;
    trailer.value = trailerHex;
    run();
  };

  function renderResult() {
    resultEl.replaceChildren();
    if (!input.value.trim()) {
      resultEl.append(
        h('div', { class: 'empty-state' }, h('strong', null, 'Paste bytes to inspect'), h('span', { class: 'muted small' }, 'Decodes BVM2 programs, TemplateAccounts, GrantAccounts, and FeeConfig accounts.')),
      );
      return;
    }
    if (thrown || !result) {
      resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Decoder error: ${thrown ?? 'unknown'}`)));
      return;
    }
    const r = result;
    const focus = undefined;
    const kindLabel =
      r.payloadKind === 'feeConfig'
        ? 'FeeConfig'
        : r.payloadKind === 'grantAccount'
          ? 'GrantAccount'
          : r.payloadKind === 'templateAccount'
            ? 'TemplateAccount'
            : 'Raw BVM2';
    const meta = h(
      'div',
      { class: 'decode-meta mono' },
      h('span', { class: ['decode-state', r.ok ? 'is-ok' : 'is-bad'] }, r.ok ? '✓ Verified' : '✕ Failed'),
      h('span', { class: 'muted' }, ` · ${kindLabel} · ${fmtInt(r.rawBytes.length)} B · ${r.encoding}`),
    );

    const canLoadGraph = r.payloadKind !== 'grantAccount' && r.payloadKind !== 'feeConfig' && (r.ok || r.program.length > 0);
    const loadBtn = canLoadGraph
      ? h(
          'button',
          {
            type: 'button',
            class: 'btn btn-primary btn-sm',
            title: 'Decompile into the visual editor',
            onClick: () => {
              try {
                const g = r.toGraph();
                ctx.editor.load(g, { resetHistory: false, label: 'Load decoded template' });
                requestAnimationFrame(() => ctx.canvas.fitView());
                toast(`Loaded ${g.nodes.length} blocks`, 'success');
              } catch (e) {
                toast(`Could not decompile: ${e instanceof Error ? e.message : String(e)}`, 'error', 5000);
              }
            },
          },
          icon('blocks', 13),
          'Load into editor',
        )
      : null;

    resultEl.append(h('div', { class: 'decode-bar' }, meta, loadBtn));

    if (r.error) resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, r.error)));
    if (r.trailerError) resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Trailer: ${r.trailerError}`)));
    if (r.verify && !r.verify.ok) {
      const v = r.verify;
      resultEl.append(
        h(
          'div',
          { class: 'diag diag-error' },
          icon('alert', 13),
          h('span', null, `Verifier rejected: ${v.error?.name ?? 'Error'} (${v.error?.code ?? '?'})${v.error?.pc !== undefined ? ` at pc ${v.error.pc}` : ''}: ${v.error?.message ?? ''}`),
        ),
      );
    }
    if (r.headerIssues.length) {
      resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Header issues: ${r.headerIssues.join(', ')}`)));
    }

    // FeeConfig account view
    if (r.feeConfig) {
      const fh = r.feeConfig.header;
      const isFrozen = r.feeConfig.frozen;
      const treasuryZero = fh.treasury.every((b) => b === 0);
      const templateCapOk = fh.templateFeeLamports <= MAX_TEMPLATE_FEE_LAMPORTS;
      const grantCapOk = fh.grantFeeLamports <= MAX_GRANT_FEE_LAMPORTS;
      const capsOk = templateCapOk && grantCapOk;
      const statusChips = [
        isFrozen ? h('span', { class: 'mini-chip pin' }, 'FROZEN') : h('span', { class: 'mini-chip' }, 'UPDATABLE'),
        capsOk ? h('span', { class: 'mini-chip pin' }, 'CAPS RESPECTED') : h('span', { class: 'mini-chip sev-critical' }, 'CAP EXCEEDED'),
        fh.flags === 0
          ? h('span', { class: 'mini-chip' }, 'FLAGS 0x00')
          : h('span', { class: 'mini-chip sev-critical' }, `FLAGS 0x${fh.flags.toString(16).padStart(2, '0')}`),
      ];

      resultEl.append(
        h(
          'section',
          { class: 'grant-view' },
          h(
            'div',
            { class: 'verdict-row' },
            h(
              'span',
              { class: ['verdict-pill', r.feeConfig.issues.length ? 'verdict-caution' : isFrozen ? 'verdict-ready' : 'verdict-vault'] },
              r.feeConfig.issues.length ? 'INVALID' : isFrozen ? 'FROZEN' : 'FEE CONFIG',
            ),
            h(
              'span',
              { class: 'verdict-meta mono' },
              `v${fh.version} · bump ${fh.bump} · ${isFrozen ? 'authority frozen' : 'updatable'}`,
            ),
          ),
          h('div', { class: 'flag-row' }, ...statusChips),
          h(
            'div',
            { class: 'copy-stack' },
            copyChip('authority', isFrozen ? 'FROZEN (permanently locked)' : encodeBase58(fh.authority), { short: !isFrozen }),
            copyChip('treasury', treasuryZero ? 'INVALID (all zeros)' : encodeBase58(fh.treasury), { short: !treasuryZero }),
          ),
          h(
            'div',
            { class: 'kv-grid small' },
            ...(
              [
                ['template_fee', formatSolLamports(fh.templateFeeLamports)],
                ['grant_fee', formatSolLamports(fh.grantFeeLamports)],
                ['template_fee cap', `≤ ${formatSolLamports(MAX_TEMPLATE_FEE_LAMPORTS)}`],
                ['grant_fee cap', `≤ ${formatSolLamports(MAX_GRANT_FEE_LAMPORTS)}`],
                ['caps respected', capsOk ? 'Yes (within protocol caps)' : 'No (exceeds hard cap)'],
                ['bump · flags', `${fh.bump} · 0x${fh.flags.toString(16).padStart(2, '0')}`],
              ] as [string, string][]
            ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, v))),
          ),
          r.feeConfig.issues.length
            ? h('ul', { class: 'reason-list bad' }, ...r.feeConfig.issues.map((x) => h('li', null, x)))
            : h('div', { class: 'all-clear small' }, icon('check', 13), 'All 7 strict FeeConfig invariants pass (caps respected).'),
        ),
      );
      return;
    }

    // GrantAccount view
    if (r.grantAccount) {
      const gh = r.grantAccount.header;
      const isPub = (gh.flags & GRANT_FLAG_PUBLIC_DELEGATE) !== 0;
      const isAuto = (gh.flags & GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST) !== 0;
      const isRevoked = (gh.flags & GRANT_FLAG_REVOKED) !== 0;
      const flagChips = [
        isAuto ? h('span', { class: 'mini-chip pin' }, 'AUTO_CLOSE_ON_EXHAUST') : null,
        isPub ? h('span', { class: 'mini-chip pin' }, 'PUBLIC_DELEGATE') : null,
        isRevoked ? h('span', { class: 'mini-chip sev-critical' }, 'REVOKED') : null,
        !isAuto && !isPub && !isRevoked ? h('span', { class: 'mini-chip' }, 'STANDARD (0x00)') : null,
      ].filter((x): x is HTMLElement => !!x);
      const isEmptyBound = compareBytes(gh.boundParamsHash, EMPTY_BOUND_PARAMS_HASH) === 0;
      const expiryLabel =
        gh.expiryTs === 0n
          ? 'None'
          : `${gh.expiryTs.toString()} (${new Date(Number(gh.expiryTs) * 1000).toISOString().replace('.000Z', 'Z')})`;

      resultEl.append(
        h(
          'section',
          { class: 'grant-view' },
          h(
            'div',
            { class: 'verdict-row' },
            h('span', { class: ['verdict-pill', isRevoked ? 'verdict-unsafe' : r.grantAccount.issues.length ? 'verdict-caution' : 'verdict-vault'] }, isRevoked ? 'REVOKED' : r.grantAccount.issues.length ? 'INVALID' : 'GRANT ACCOUNT'),
            h('span', { class: 'verdict-meta mono' }, `v${gh.version} · runs ${gh.runsUsed}/${gh.maxRuns === 0 ? '∞' : gh.maxRuns} · ${gh.stateLen} B state`),
          ),
          h('div', { class: 'flag-row' }, ...flagChips),
          h(
            'div',
            { class: 'copy-stack' },
            copyChip('owner', encodeBase58(gh.owner), { short: true }),
            copyChip('policy_template', encodeBase58(gh.policyTemplate), { short: true }),
            copyChip('template_payload_hash', hexEncode(gh.templatePayloadHash), { short: true }),
            copyChip('delegate', isPub ? 'PUBLIC (permissionless)' : encodeBase58(gh.delegate), { short: !isPub }),
            copyChip('bound_params_hash', isEmptyBound ? `empty (${hexEncode(gh.boundParamsHash).slice(0, 12)}…)` : hexEncode(gh.boundParamsHash), { short: !isEmptyBound }),
            r.grantAccount.state.length > 0 ? copyChip(`grant.state (${r.grantAccount.state.length} B)`, hexEncode(r.grantAccount.state)) : null,
          ),
          h(
            'div',
            { class: 'kv-grid small' },
            ...(
              [
                ['salt · grant_id', `${gh.salt} · ${gh.grantId}`],
                ['bump · vault_bump', `${gh.bump} · ${gh.vaultBump}`],
                ['ready_slot', gh.readySlot === 0n ? '0 (immediate)' : fmtInt(Number(gh.readySlot))],
                ['expiry_ts', expiryLabel],
              ] as [string, string | number][]
            ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, String(v)))),
          ),
          r.grantAccount.issues.length
            ? h('ul', { class: 'reason-list bad' }, ...r.grantAccount.issues.map((x) => h('li', null, x)))
            : h('div', { class: 'all-clear small' }, icon('check', 13), 'All 7 strict GrantAccount invariants pass.'),
        ),
      );
      return;
    }

    // Build optional TemplateAccount header + verifier details to tuck into the checks accordion
    const checkExtras: (Node | null | undefined | false)[] = [];
    if (r.verify?.ok) {
      checkExtras.push(
        h(
          'div',
          { class: 'check-sub' },
          h('div', { class: 'check-sub-head' }, h('span', { class: 'mono' }, 'Static verifier'), h('span', { class: 'mono tone-ok' }, 'Verified')),
          h('p', { class: 'muted small' }, `${r.verify.instructionCount} instructions · ${r.verify.callees.length} pinned callee${r.verify.callees.length === 1 ? '' : 's'}`),
        ),
      );
    }
    if (r.header) {
      const hd = r.header;
      checkExtras.push(
        h(
          'div',
          { class: 'check-sub' },
          h('div', { class: 'check-sub-head' }, h('span', { class: 'mono' }, 'TemplateAccount header'), h('span', { class: 'mono muted' }, `v${hd.version}`)),
          h(
            'div',
            { class: 'kv-grid small' },
            ...(
              [
                ['state', hd.state === 1 ? 'FINALIZED (1)' : hd.state === 0 ? 'UPLOADING (0)' : String(hd.state)],
                ['flags', `0x${hd.flags.toString(16).padStart(2, '0')}${hd.flags & 1 ? ' · immutable' : ''}`],
                ['template_id', hd.templateId],
                ['payload_len', `${fmtInt(hd.payloadLen)} B`],
                ['written_len', `${fmtInt(hd.writtenLen)} B`],
                ['bump', hd.bump],
              ] as [string, string | number][]
            ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, String(v)))),
          ),
        ),
      );
    }

    // Calm wallet-style report (Verdict + Summary, Real Warnings, What Happens, Accordions)
    if (r.report) {
      resultEl.append(...renderReport(r.report, focus, { checkExtras, includePostConditions: true }));
    }

    // Deep binary artifacts tucked behind collapsed accordions
    const techAccordions: HTMLElement[] = [];
    if (r.program.length || r.manifest) {
      const capHex = r.manifest ? `0x${(r.manifest.capFlags >>> 0).toString(16).padStart(8, '0')}` : '';
      const techSummary = [r.program.length ? `${fmtInt(r.program.length)} B` : '', capHex].filter(Boolean).join(' · ');
      techAccordions.push(
        accordion(
          { key: 'decode-manifest', title: 'Binary & CapabilityManifest', summary: techSummary, summaryTone: 'muted', open: false },
          r.program.length ? renderSizeMeter(r.program.length) : null,
          r.manifest ? renderCapGrid(r.manifest.capFlags) : null,
          ...(r.manifest ? renderManifest(r.manifest) : []),
        ),
      );
    }
    if (r.disassembly) {
      const instSummary = r.verify?.ok ? `${r.verify.instructionCount} insts` : undefined;
      techAccordions.push(
        accordion(
          { key: 'decode-disasm', title: 'Disassembly', summary: instSummary, summaryTone: 'muted', open: false },
          renderDisassembly(r.disassembly),
        ),
      );
    }
    if (techAccordions.length) resultEl.append(h('div', { class: 'report-accordions' }, ...techAccordions));
  }

  const samplesBtn: HTMLButtonElement = h(
    'button',
    {
      type: 'button',
      class: 'btn btn-sm',
      onClick: () =>
        openMenu(
          samplesBtn,
          [
            {
              label: 'Current editor graph',
              detail: 'Compile and inspect the active template.',
              onSelect: () => {
                const c = ctx.editor.compile();
                load(c.bytes ? hexEncode(c.bytes) : '', 'Current graph', c.trailerBytes?.length ? hexEncode(c.trailerBytes) : '');
              },
            },
            {
              label: 'Red-Flag Demo (hex)',
              detail: 'Unpinned CPI, clock branch & unscanned group.',
              onSelect: () => load(presetHex('unsafe-red-flag-demo'), 'Red-flag demo'),
            },
            {
              label: 'Merkle Allowlist Inline (hex)',
              detail: 'Compact RunInline BVM2 bytecode.',
              onSelect: () => load(presetHex('merkle-allowlist-inline'), 'Merkle inline'),
            },
            {
              label: 'Sample GrantAccount (hex)',
              detail: 'PolicyVault authorization header & inline state.',
              onSelect: () => load(sampleGrantHex(), 'Sample Grant'),
            },
            {
              label: 'Sample FeeConfig (hex)',
              detail: 'Protocol creation fee schedule (0.01 SOL template / 0.002 SOL grant).',
              onSelect: () => load(sampleFeeConfigHex(), 'Sample FeeConfig'),
            },
          ],
          { width: 290 },
        ),
    },
    'Samples',
    icon('chevronDown', 12),
  );

  renderResult();
  return h(
    'div',
    { class: 'decode' },
    h(
      'section',
      { class: 'decode-box' },
      input,
      trailer,
      h(
        'div',
        { class: 'btn-row' },
        h('button', { type: 'button', class: 'btn btn-primary btn-sm', onClick: run }, icon('eye', 13), 'Decode'),
        samplesBtn,
        h(
          'button',
          {
            type: 'button',
            class: 'btn btn-sm btn-ghost',
            onClick: () => {
              input.value = '';
              trailer.value = '';
              run();
            },
          },
          'Clear',
        ),
      ),
    ),
    resultEl,
  );
}
