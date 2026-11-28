/** Right panel tab 2: paste raw BVM2 / TemplateAccount bytes, decode, explain, load into the flowchart. */

import { hexEncode } from '../../bvm2/crypto.js';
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

  const input = h('textarea', { class: 'field-input field-textarea mono decode-input', rows: '6', spellcheck: false, placeholder: 'BVM2 bytecode or a TemplateAccount (128 B header + payload), hex or base64' });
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
    const chips = h(
      'div',
      { class: 'summary-pills' },
      h('span', { class: 'pill' }, `encoding: ${r.encoding}`),
      h('span', { class: 'pill' }, r.payloadKind === 'templateAccount' ? 'TemplateAccount' : 'Raw BVM2 program'),
      h('span', { class: 'pill' }, `${fmtInt(r.rawBytes.length)} B`),
      h('span', { class: ['pill', r.ok ? 'pill-ok' : 'pill-bad'] }, r.ok ? '✓ verified' : '✕ failed'),
    );
    const primary = h(
      'button',
      {
        type: 'button',
        class: 'btn btn-primary',
        disabled: !r.ok && !r.program.length,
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
