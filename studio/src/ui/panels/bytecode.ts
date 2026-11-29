/** Right panel tab 4: BVM2 bytecode — compact size meter, sections, hashes, manifest & disassembly accordions. */

import { CAPABILITY_BITS, INLINE_COMFORT_BYTES, MAX_TEMPLATE_PAYLOAD_LEN, MAX_WORST_CASE_VM_CU, SINGLE_TX_CREATE_BYTES } from '../../bvm2/constants.js';
import { base64Encode, hexEncode } from '../../bvm2/crypto.js';
import type { CapabilityManifest, SectionLayout } from '../../bvm2/wire.js';
import type { AppContext, Derived } from '../context.js';
import { parseDisassembly } from '../disasm.js';
import { copyText, downloadBlob, fmtInt, h, slug } from '../dom.js';
import { icon } from '../icons.js';
import { toast } from '../toast.js';
import { accordion, copyChip, renderErrors } from './report.js';

const SECTIONS: { key: keyof Omit<SectionLayout, 'total'>; label: string }[] = [
  { key: 'header', label: 'Header' },
  { key: 'accounts', label: 'Accounts' },
  { key: 'inputs', label: 'Inputs' },
  { key: 'consts', label: 'Consts' },
  { key: 'code', label: 'Code' },
  { key: 'cpis', label: 'CPIs' },
  { key: 'cpiAccounts', label: 'CPI accts' },
  { key: 'segments', label: 'Segments' },
  { key: 'pubkeys', label: 'Pubkeys' },
  { key: 'blob', label: 'Blob' },
];

/** Piecewise scale so all three thresholds are legible on one bar. */
function sizePos(bytes: number): number {
  const stops: [number, number][] = [
    [0, 0],
    [INLINE_COMFORT_BYTES, 0.26],
    [SINGLE_TX_CREATE_BYTES, 0.55],
    [MAX_TEMPLATE_PAYLOAD_LEN, 1],
  ];
  for (let i = 1; i < stops.length; i += 1) {
    const [b0, p0] = stops[i - 1]!;
    const [b1, p1] = stops[i]!;
    if (bytes <= b1) return p0 + ((bytes - b0) / (b1 - b0)) * (p1 - p0);
  }
  return 1;
}

export function renderSizeMeter(bytes: number): HTMLElement {
  const mode = bytes <= INLINE_COMFORT_BYTES ? 'inline' : bytes <= SINGLE_TX_CREATE_BYTES ? 'single' : bytes <= MAX_TEMPLATE_PAYLOAD_LEN ? 'chunked' : 'too-large';
  const zones = [
    { id: 'inline', label: 'RunInline', range: `≤ ${INLINE_COMFORT_BYTES} B`, from: 0, to: sizePos(INLINE_COMFORT_BYTES) },
    { id: 'single', label: '1-tx create', range: `≤ ${SINGLE_TX_CREATE_BYTES} B`, from: sizePos(INLINE_COMFORT_BYTES), to: sizePos(SINGLE_TX_CREATE_BYTES) },
    { id: 'chunked', label: 'Chunked', range: `≤ ${fmtInt(MAX_TEMPLATE_PAYLOAD_LEN)} B`, from: sizePos(SINGLE_TX_CREATE_BYTES), to: 1 },
  ];
  const pos = Math.min(1, sizePos(bytes));
  return h(
    'div',
    { class: `size-meter mode-${mode}` },
    h(
      'div',
      { class: 'size-head' },
      h('span', { class: 'size-num mono' }, fmtInt(bytes), h('small', null, ' B')),
      h('span', { class: `mode-chip mode-${mode}` }, mode === 'inline' ? 'Fits RunInline' : mode === 'single' ? '1-tx CreateTemplate' : mode === 'chunked' ? 'Chunked upload' : 'Too large'),
    ),
    h(
      'div',
      { class: 'size-track' },
      ...zones.map((z) => h('div', { class: ['size-zone', `zone-${z.id}`, z.id === mode && 'current'], style: { left: `${z.from * 100}%`, width: `${(z.to - z.from) * 100}%` } })),
      h('div', { class: 'size-fill', style: { width: `${pos * 100}%` } }),
      h('div', { class: 'size-marker', style: { left: `${pos * 100}%` } }),
      ...[INLINE_COMFORT_BYTES, SINGLE_TX_CREATE_BYTES].map((t) => h('div', { class: 'size-tick', style: { left: `${sizePos(t) * 100}%` } })),
    ),
    h('div', { class: 'size-legend' }, ...zones.map((z) => h('div', { class: ['size-leg', z.id === mode && 'current'], style: { left: `${z.from * 100}%`, width: `${(z.to - z.from) * 100}%` } }, h('strong', null, z.range), h('span', null, z.label)))),
  );
}

export function renderSections(sizes: SectionLayout): HTMLElement {
  const total = Math.max(1, sizes.total);
  const active = SECTIONS.filter((s) => sizes[s.key] > 0);
  return h(
    'div',
    { class: 'sections' },
    h('div', { class: 'stack-bar' }, ...active.map((s) => h('div', { class: `stack-seg sec-${s.key}`, style: { width: `${(sizes[s.key] / total) * 100}%` }, title: `${s.label}: ${sizes[s.key]} B (${((sizes[s.key] / total) * 100).toFixed(1)}%)` }))),
    h('div', { class: 'stack-legend' }, ...active.map((s) => h('div', { class: 'leg' }, h('span', { class: `leg-sw sec-${s.key}` }), h('span', { class: 'leg-name' }, s.label), h('span', { class: 'leg-val mono' }, `${sizes[s.key]} B`)))),
  );
}

const CAP_CODES: Record<number, string> = {
  0: 'PRG',
  1: 'RPIN',
  2: 'RDSC',
  3: 'NSRE',
  4: 'NCBR',
  5: 'NCLK',
  6: 'GSCN',
  7: 'NSDL',
  8: 'NDYN',
  9: 'SRO',
  10: '0CPI',
  11: 'IMM',
  12: 'VELG',
  16: 'UGRP',
  17: 'DSGN',
  18: 'INTR',
  19: 'CLK',
  20: 'EMIT',
  21: 'RET',
  22: 'BAT',
  23: 'GRPS',
  24: 'VSGN',
  25: 'GSTA',
  26: 'DBNT',
};

export function renderCapGrid(flags: number): HTMLElement {
  const cells: HTMLElement[] = [];
  for (let bit = 0; bit < 32; bit += 1) {
    const info = CAPABILITY_BITS.find((b) => b.bit === bit);
    const set = ((flags >>> bit) & 1) === 1;
    cells.push(
      h(
        'div',
        { class: ['cap-cell', info ? `cap-${info.kind}` : 'cap-reserved', set && 'set'], title: info ? `bit ${bit} · ${info.name}${set ? ' — SET' : ' — clear'}\n${info.description}` : `bit ${bit} · reserved` },
        h('span', { class: 'cap-bit mono' }, String(bit)),
        h('span', { class: 'cap-name mono' }, info ? (CAP_CODES[bit] ?? '?') : '·'),
      ),
    );
  }
  const setBits = CAPABILITY_BITS.filter((b) => ((flags >>> b.bit) & 1) === 1);
  const missing = CAPABILITY_BITS.filter((b) => b.kind === 'guarantee' && ((flags >>> b.bit) & 1) === 0);
  return h(
    'div',
    { class: 'cap-wrap' },
    h('div', { class: 'cap-grid' }, ...cells),
    h('div', { class: 'cap-legend small' }, h('span', null, h('span', { class: 'leg-sw cap-g' }), 'guarantee (0–12)'), h('span', null, h('span', { class: 'leg-sw cap-e' }), 'effect (16–26)'), h('span', null, h('span', { class: 'leg-sw cap-r' }), 'reserved')),
    h(
      'div',
      { class: 'cap-list' },
      ...setBits.map((b) => h('span', { class: `cap-tag cap-${b.kind}`, title: `${b.name}\n${b.description}` }, h('span', { class: 'mono' }, CAP_CODES[b.bit] ?? b.bit), b.short)),
      ...missing.map((b) => h('span', { class: 'cap-tag cap-missing', title: `${b.name} is NOT set\n${b.description}` }, h('span', { class: 'mono' }, CAP_CODES[b.bit] ?? b.bit), b.short)),
    ),
  );
}

export function renderManifest(m: CapabilityManifest): HTMLElement[] {
  const cuPct = Math.min(1, m.worstCaseVmCu / MAX_WORST_CASE_VM_CU);
  return [
    h('div', { class: 'meter-row' }, h('span', { class: 'small' }, 'worst_case_vm_cu'), h('span', { class: 'mono small' }, `${fmtInt(m.worstCaseVmCu)} / ${fmtInt(MAX_WORST_CASE_VM_CU)} CU`)),
    h('div', { class: ['meter', cuPct > 0.75 && 'meter-hot'] }, h('div', { class: 'meter-fill', style: { width: `${Math.max(cuPct * 100, 0.6)}%` } })),
    h(
      'div',
      { class: 'kv-grid small' },
      ...(
        [
          ['cap_flags', `0x${(m.capFlags >>> 0).toString(16).padStart(8, '0')}`],
          ['max_expanded_cpis', m.maxExpandedCpis],
          ['max_cpi_accounts', m.maxCpiAccounts],
          ['max_signer_slots', m.maxSignerSlots],
          ['max_writable_slots', m.maxWritableSlots],
          ['pinned_callee_count', m.pinnedCalleeCount],
          ['max_cpi_data_len', m.maxCpiDataLen],
        ] as [string, string | number][]
      ).map(([k, v]) => h('div', { class: 'kv' }, h('span', { class: 'kv-k mono' }, k), h('span', { class: 'kv-v mono' }, String(v)))),
    ),
  ];
}

export function renderDisassembly(text: string | undefined, onPc?: (pc: number) => void, pcNodeMap?: Record<number, string>): HTMLElement {
  const { lines } = parseDisassembly(text);
  if (!lines.length) return h('div', { class: 'muted small' }, 'No disassembly.');
  return h(
    'div',
    { class: 'disasm mono', dataset: { scrollKey: 'disasm' } },
    ...lines.map((l) => {
      if (l.kind === 'code' && l.pc !== undefined) {
        const node = pcNodeMap?.[l.pc];
        const clickable = !!(node && onPc);
        return h(
          clickable ? 'button' : 'div',
          { class: ['dl', 'dl-code', clickable && 'clickable'], type: clickable ? 'button' : undefined, title: node ? `Jump to block ${node}` : undefined, onClick: clickable ? () => onPc!(l.pc!) : undefined },
          h('span', { class: 'dl-pc' }, String(l.pc).padStart(4, '0')),
          h('span', { class: 'dl-text' }, highlightAsm(l.text.replace(/^\s*\d+:\s?/, ''))),
        );
      }
      return h('div', { class: ['dl', `dl-${l.kind}`, `sec-t-${l.section.toLowerCase()}`] }, l.text || ' ');
    }),
  );
}

function highlightAsm(text: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  const m = /^(\S+)(.*)$/.exec(text);
  if (!m) {
    frag.append(text);
    return frag;
  }
  frag.append(h('span', { class: 'asm-op' }, m[1]!));
  const rest = m[2]!;
  const re = /\b([wqkb]\d+|a\d+|r\d+|i\d+|pk\d+|cpi\d+|g\d+)\b|(0x[0-9a-f]+|\b\d+\b)/gi;
  let last = 0;
  let mm: RegExpExecArray | null;
  while ((mm = re.exec(rest)) !== null) {
    if (mm.index > last) frag.append(rest.slice(last, mm.index));
    frag.append(h('span', { class: mm[1] ? 'asm-reg' : 'asm-num' }, mm[0]));
    last = mm.index + mm[0].length;
  }
  frag.append(rest.slice(last));
  return frag;
}

export function renderBytecode(ctx: AppContext, d: Derived): HTMLElement[] {
  const c = d.compile;
  const focus = (ids: string[]) => ctx.canvas.focusNodes(ids);
  if (!c.ok || !c.bytes) return [renderErrors(c.errors, focus, 'No bytecode')];
  const bytes = c.bytes;
  const name = slug(ctx.editor.graph.meta.name || ctx.editor.graph.meta.id);
  const actions = h(
    'div',
    { class: 'btn-row wrap' },
    h('button', { type: 'button', class: 'btn btn-xs', onClick: async () => toast((await copyText(hexEncode(bytes))) ? 'Copied hex' : 'Copy failed', 'success', 1600) }, icon('copy', 12), 'Hex'),
    h('button', { type: 'button', class: 'btn btn-xs', onClick: async () => toast((await copyText(base64Encode(bytes))) ? 'Copied base64' : 'Copy failed', 'success', 1600) }, icon('copy', 12), 'Base64'),
    h('button', { type: 'button', class: 'btn btn-xs', onClick: () => downloadBlob(`${name}.bvm2`, bytes) }, icon('download', 12), '.bvm2'),
    c.headerBytes
      ? h(
          'button',
          {
            type: 'button',
            class: 'btn btn-xs',
            title: '128-byte TemplateAccount header + payload',
            onClick: () => {
              const all = new Uint8Array(c.headerBytes!.length + bytes.length);
              all.set(c.headerBytes!, 0);
              all.set(bytes, c.headerBytes!.length);
              downloadBlob(`${name}.template-account.bin`, all);
            },
          },
          icon('download', 12),
          'Account bin',
        )
      : null,
  );

  const out: (HTMLElement | null)[] = [
    h('section', { class: 'bc-hero' }, renderSizeMeter(bytes.length), actions),
  ];

  if (c.warnings.length) {
    out.push(
      h(
        'section',
        { class: 'report-warnings' },
        h('div', { class: 'section-head' }, h('span', { class: 'section-kicker mono is-warn' }, `Compiler warnings · ${c.warnings.length}`)),
        ...c.warnings.map((w) =>
          h('button', { type: 'button', class: ['diag diag-warn', w.nodeId && 'clickable'], onClick: () => w.nodeId && focus([w.nodeId]) }, icon('alert', 13), h('span', null, w.message)),
        ),
      ),
    );
  }

  if (c.sizes) {
    out.push(
      h(
        'section',
        { class: 'bc-section' },
        h('div', { class: 'section-head' }, h('span', { class: 'section-kicker mono' }, 'Sections')),
        renderSections(c.sizes),
      ),
    );
  }

  out.push(
    h(
      'div',
      { class: 'copy-stack' },
      copyChip('payload_hash', c.payloadHashHex ?? '', { short: true }),
      c.manifest ? copyChip('callee_set_hash', hexEncode(c.manifest.calleeSetHash), { short: true }) : null,
    ),
  );

  const instCount = c.verify?.instructionCount ?? c.parsed?.instructions.length;
  const capHex = c.manifest ? `0x${(c.manifest.capFlags >>> 0).toString(16).padStart(8, '0')}` : '';
  const capMeta = c.manifest ? `${capHex} · ${fmtInt(c.manifest.worstCaseVmCu)} CU` : undefined;

  const accordions = [
    c.manifest
      ? accordion(
          { key: 'bc-manifest', title: 'CapabilityManifest', summary: capMeta, summaryTone: 'muted', open: false },
          renderCapGrid(c.manifest.capFlags),
          ...renderManifest(c.manifest),
        )
      : null,
    accordion(
      { key: 'bc-disasm', title: 'Disassembly', summary: instCount !== undefined ? `${instCount} insts` : undefined, summaryTone: 'muted', open: true },
      h('p', { class: 'muted small' }, 'Click a CODE line to jump to its block.'),
      renderDisassembly(
        c.disassembly,
        (pc) => {
          const id = c.pcNodeMap[pc];
          if (id) ctx.canvas.focusNodes([id]);
        },
        c.pcNodeMap,
      ),
    ),
  ].filter((x): x is HTMLElement => !!x);

  if (accordions.length) out.push(h('div', { class: 'report-accordions' }, ...accordions));
  return out.filter((x): x is HTMLElement => !!x);
}
