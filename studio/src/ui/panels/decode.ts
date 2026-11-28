/** Right panel tab 2: paste raw BVM2 / TemplateAccount bytes, decode, explain, load into the flowchart. */

import { EMPTY_BOUND_PARAMS_HASH, GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED } from '../../bvm2/constants.js';
import { compareBytes, encodeBase58, hexEncode, sha256 } from '../../bvm2/crypto.js';
import { encodeGrantAccount } from '../../bvm2/wire.js';
import { decodePastedTemplate, type DecodeResult } from '../../decode.js';
import { compileGraphToBvm2 } from '../../graph/compiler.js';
import { libraryTemplate } from '../../templates/library.js';
import type { AppContext } from '../context.js';
import { debounce, fmtInt, h, richText } from '../dom.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';
import { renderCapGrid, renderDisassembly, renderManifest, renderSizeMeter } from './bytecode.js';
import { card, copyChip, renderReport } from './report.js';

export function createDecodePanel(ctx: AppContext): HTMLElement {
  let result: DecodeResult | undefined;
  let thrown: string | undefined;

  const input = h('textarea', { class: 'field-input field-textarea mono decode-input', rows: '6', spellcheck: false, placeholder: 'BVM2 bytecode, TemplateAccount (128 B + payload), or GrantAccount (200–328 B), hex or base64' });
  const trailer = h('input', { class: 'field-input mono', type: 'text', spellcheck: false, placeholder: 'Optional Lighthouse trailer (hex / base64)' });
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
      resultEl.append(h('div', { class: 'empty-state' }, h('strong', null, 'Nothing decoded'), h('span', { class: 'muted small' }, 'Paste bytes or load a preset.')));
      return;
    }
    if (thrown || !result) {
      resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Decoder error: ${thrown ?? 'unknown'}`)));
      return;
    }
    const r = result;
    const focus = undefined;
    const kindLabel =
      r.payloadKind === 'grantAccount' ? 'GrantAccount (Phase 2)' : r.payloadKind === 'templateAccount' ? 'TemplateAccount' : 'Raw BVM2 program';
    const chips = h(
      'div',
      { class: 'summary-pills' },
      h('span', { class: 'pill' }, `encoding: ${r.encoding}`),
      h('span', { class: 'pill' }, kindLabel),
      h('span', { class: 'pill' }, `${fmtInt(r.rawBytes.length)} B`),
      h('span', { class: ['pill', r.ok ? 'pill-ok' : 'pill-bad'] }, r.ok ? '✓ verified' : '✕ failed'),
    );
    const canLoadGraph = r.payloadKind !== 'grantAccount' && (r.ok || r.program.length > 0);
    const primary = h(
      'button',
      {
        type: 'button',
        class: 'btn btn-primary',
        disabled: !canLoadGraph,
        title: r.payloadKind === 'grantAccount' ? 'GrantAccount holds authorization state, not BVM2 bytecode' : 'Decompile into the visual editor',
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
      icon('blocks', 14),
      'Load into Flowchart',
    );
    resultEl.append(h('div', { class: 'decode-head' }, chips, primary));
    if (r.error) resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, r.error)));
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
          ? 'None (no expiry)'
          : `${gh.expiryTs.toString()} (${new Date(Number(gh.expiryTs) * 1000).toISOString().replace('.000Z', 'Z')})`;
      resultEl.append(
        card(
          'GrantAccount (Phase 2 PolicyVault)',
          'lock',
          h('div', { class: 'flag-row' }, ...flagChips),
          copyChip('owner', encodeBase58(gh.owner), { short: true }),
          copyChip('policy_template', encodeBase58(gh.policyTemplate), { short: true }),
          copyChip('template_payload_hash', hexEncode(gh.templatePayloadHash), { short: true }),
          copyChip('delegate', isPub ? 'PUBLIC (any permissionless caller)' : encodeBase58(gh.delegate), { short: !isPub }),
          copyChip('bound_params_hash', isEmptyBound ? `empty (${hexEncode(gh.boundParamsHash).slice(0, 12)}…)` : hexEncode(gh.boundParamsHash), { short: !isEmptyBound }),
          h(
            'div',
            { class: 'kv-grid small' },
            ...(
              [
                ['version', `${gh.version} (disc=${gh.discriminator})`],
                ['runs', `${gh.runsUsed} / ${gh.maxRuns === 0 ? 'unlimited' : gh.maxRuns}`],
                ['salt · grant_id', `${gh.salt} · ${gh.grantId}`],
                ['bump · vault_bump', `${gh.bump} · ${gh.vaultBump}`],
                ['ready_slot', gh.readySlot === 0n ? '0 (immediate)' : fmtInt(Number(gh.readySlot))],
                ['expiry_ts', expiryLabel],
                ['state_len', `${gh.stateLen} B`],
              ] as [string, string | number][]
            ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, String(v)))),
          ),
          r.grantAccount.state.length > 0 ? copyChip(`grant.state (${r.grantAccount.state.length} B)`, hexEncode(r.grantAccount.state)) : null,
          r.grantAccount.issues.length
            ? h('ul', { class: 'reason-list bad' }, ...r.grantAccount.issues.map((x) => h('li', null, x)))
            : h('div', { class: 'all-clear small' }, icon('check', 13), 'All 7 strict GrantAccount invariants pass.'),
        ),
      );
    }
    if (r.header) {
      const hd = r.header;
      resultEl.append(
        card(
          'TemplateAccount header',
          'database',
          h(
            'div',
            { class: 'kv-grid small' },
            ...(
              [
                ['version', hd.version],
                ['state', hd.state === 1 ? 'FINALIZED (1)' : hd.state === 0 ? 'UPLOADING (0)' : String(hd.state)],
                ['flags', `0x${hd.flags.toString(16).padStart(2, '0')}${hd.flags & 1 ? ' · immutable' : ''}`],
                ['template_id', hd.templateId],
                ['payload_len', fmtInt(hd.payloadLen)],
                ['written_len', fmtInt(hd.writtenLen)],
                ['bump', hd.bump],
              ] as [string, string | number][]
            ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, String(v)))),
          ),
          copyChip('payload_hash', hexEncode(hd.payloadHash), { short: true }),
          r.headerIssues.length ? h('ul', { class: 'reason-list bad' }, ...r.headerIssues.map((x) => h('li', null, x))) : h('div', { class: 'all-clear small' }, icon('check', 13), 'Header is consistent with the payload.'),
        ),
      );
    }
    if (r.verify) {
      const v = r.verify;
      resultEl.append(
        card(
          'Static verifier',
          'shield',
          v.ok
            ? h('div', { class: 'all-clear' }, icon('check', 15), `Verified · ${v.instructionCount} instructions · ${v.callees.length} pinned callee${v.callees.length === 1 ? '' : 's'}`)
            : h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `${v.error?.name ?? 'Error'} (${v.error?.code ?? '?'})${v.error?.pc !== undefined ? ` at pc ${v.error.pc}` : ''}: ${v.error?.message ?? ''}`)),
        ),
      );
    }
    if (r.program.length) resultEl.append(card('Payload size', 'bytes', renderSizeMeter(r.program.length)));
    if (r.manifest) resultEl.append(card('CapabilityManifest', 'shield', renderCapGrid(r.manifest.capFlags), ...renderManifest(r.manifest), copyChip('callee_set_hash', hexEncode(r.manifest.calleeSetHash), { short: true })));
    if (r.trailerError) resultEl.append(h('div', { class: 'diag diag-error' }, icon('alert', 13), h('span', null, `Trailer: ${r.trailerError}`)));
    if (r.postConditions?.length) {
      const expls = r.report?.postConditions ?? [];
      const rows = r.report
        ? expls.map((e) =>
            h(
              'div',
              { class: 'pc-row pc-row-readonly' },
              h(
                'div',
                { class: 'pc-row-head' },
                h('span', { class: 'slot-chip mono' }, `#${e.index}`),
                h('span', { class: 'mini-chip mono', title: `on ${e.account}` }, e.wireKind),
                h('span', { class: 'mini-chip mono', title: 'Encoded record size' }, `${e.recordBytes} B`),
              ),
              h('p', { class: 'pc-expl' }, h('span', null, ...richText(e.text))),
            ),
          )
        : r.postConditions.map((p, i) => h('div', { class: 'pc-row pc-row-readonly' }, h('div', { class: 'pc-row-head' }, h('span', { class: 'slot-chip mono' }, `#${i}`), h('span', { class: 'mini-chip mono' }, p.kind), h('span', { class: 'muted small' }, `account #${p.account}`))));
      const total = r.trailerBytes ? ` · ${r.trailerBytes.length} B` : '';
      resultEl.append(card(`Post-conditions · ${r.postConditions.length}${total}`, 'lighthouse', ...rows));
    }
    if (r.report) resultEl.append(...renderReport(r.report, focus));
    if (r.disassembly) resultEl.append(card('Disassembly', 'code', renderDisassembly(r.disassembly)));
  }

  renderResult();
  return h(
    'div',
    { class: 'decode' },
    h(
      'section',
      { class: 'rcard' },
      h('header', { class: 'rcard-head' }, h('h3', null, 'Paste & decode')),
      h('p', { class: 'muted small' }, 'Read a template before you sign it.'),
      input,
      trailer,
      h(
        'div',
        { class: 'btn-row wrap' },
        h('button', { type: 'button', class: 'btn btn-primary btn-sm', onClick: run }, icon('eye', 13), 'Decode'),
        h(
          'button',
          {
            type: 'button',
            class: 'btn btn-sm',
            onClick: () => {
              const c = ctx.editor.compile();
              load(c.bytes ? hexEncode(c.bytes) : '', 'Current graph', c.trailerBytes?.length ? hexEncode(c.trailerBytes) : '');
            },
          },
          'Load Current',
        ),
        h('button', { type: 'button', class: 'btn btn-sm btn-danger-ghost', onClick: () => load(presetHex('unsafe-red-flag-demo'), 'Red-flag demo') }, 'Load Red-Flag Hex'),
        h('button', { type: 'button', class: 'btn btn-sm', onClick: () => load(presetHex('merkle-allowlist-inline'), 'Merkle inline') }, 'Load Merkle Inline Hex'),
        h('button', { type: 'button', class: 'btn btn-sm', onClick: () => load(sampleGrantHex(), 'Sample Grant') }, 'Load Sample Grant Hex'),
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
