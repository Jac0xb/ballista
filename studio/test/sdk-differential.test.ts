/**
 * Differential test against the live `@jac0xb/ballista` SDK sources (read-only, `../clients/js`):
 * every SDK example template is compiled by the SDK, then checked against Studio's independent
 * verifier (manifest + WC-CU), disassembler (byte-for-byte) and decompiler (recompile fixpoint).
 */
import { describe, expect, it } from 'vitest';

import { disassembleTemplate } from '../src/bvm2/disassemble.js';
import { BALLISTA_PROGRAM_ID, TEMPLATE_FLAG_IMMUTABLE } from '../src/bvm2/constants.js';
import { decodeAddress, hexEncode } from '../src/bvm2/crypto.js';
import { verifyProgram } from '../src/bvm2/verify.js';
import { compileGraphToBvm2 } from '../src/graph/compiler.js';
import { decompileBvm2ToGraph } from '../src/graph/decompiler.js';

const root = new URL('../../clients/js/', import.meta.url).pathname;

interface Sdk {
  compileTemplate: (t: unknown, opts?: { templateFlags?: number }) => { bytes: Uint8Array };
  computeCapabilityManifest: (p: unknown, o?: unknown) => { capFlags: number; worstCaseVmCu: number; maxExpandedCpis: number; maxCpiAccounts: number; maxSignerSlots: number; maxWritableSlots: number; pinnedCalleeCount: number; maxCpiDataLen: number; calleeSetHash: Uint8Array };
  parseProgram: (b: Uint8Array) => unknown;
  disassembleTemplate: (b: Uint8Array, m?: unknown) => string;
}

async function corpus(sdk: Sdk): Promise<[string, Uint8Array, number][]> {
  const out: [string, Uint8Array, number][] = [];
  for (const rel of ['examples/protocols/index.ts', 'examples/scenarios/index.ts']) {
    const mod = (await import(/* @vite-ignore */ `${root}${rel}`)) as Record<string, unknown>;
    for (const [name, value] of Object.entries(mod)) {
      if (value && typeof value === 'object' && Array.isArray((value as { steps?: unknown }).steps)) {
        out.push([`${rel.split('/')[1]}:${name}`, sdk.compileTemplate(value).bytes, 0]);
      }
    }
  }
  for (const rel of ['examples/ai-agent-payment-vault.ts', 'examples/deferred-squads-swap.ts', 'examples/pyth-stop-loss-intent.ts']) {
    const mod = (await import(/* @vite-ignore */ `${root}${rel}`)) as Record<string, unknown>;
    for (const [name, value] of Object.entries(mod)) {
      if (value && typeof value === 'object' && Array.isArray((value as { steps?: unknown }).steps)) {
        out.push([`phase2:${name}`, sdk.compileTemplate(value, { templateFlags: TEMPLATE_FLAG_IMMUTABLE }).bytes, TEMPLATE_FLAG_IMMUTABLE]);
      }
    }
  }
  return out;
}

describe('differential vs the @jac0xb/ballista SDK', () => {
  it('matches the SDK manifest, WC-CU and canonical disassembly on every example; decompiles to a fixpoint', async () => {
    const sdk = (await import(/* @vite-ignore */ `${root}src/index.ts`)) as Sdk;
    const entries = await corpus(sdk);
    expect(entries.length).toBeGreaterThanOrEqual(15);
    for (const [name, bytes, templateFlags] of entries) {
      const ours = verifyProgram(bytes, { templateFlags });
      expect(ours.ok, `${name}: ${ours.error?.message}`).toBe(true);
      // Self-reentry needs the Ballista ID (one scenario nests a Ballista run inside a CPI).
      const theirs = sdk.computeCapabilityManifest(sdk.parseProgram(bytes), { selfProgramId: decodeAddress(BALLISTA_PROGRAM_ID), templateFlags });
      const m = ours.manifest!;
      expect({ ...m, reserved: undefined, calleeSetHash: hexEncode(m.calleeSetHash) }, name).toEqual({ ...theirs, reserved: undefined, calleeSetHash: hexEncode(theirs.calleeSetHash) });
      expect(disassembleTemplate(bytes, m), name).toBe(sdk.disassembleTemplate(bytes, theirs));
      const immutable = (templateFlags & TEMPLATE_FLAG_IMMUTABLE) !== 0;
      const r1 = compileGraphToBvm2(decompileBvm2ToGraph(bytes, { immutable }));
      expect(r1.ok, `${name}: ${r1.errors.map((e) => e.message).join('; ')}`).toBe(true);
      expect(r1.manifest!.capFlags, name).toBe(m.capFlags);
      const r2 = compileGraphToBvm2(decompileBvm2ToGraph(r1.bytes!, { immutable }));
      expect(hexEncode(r2.bytes!), name).toBe(hexEncode(r1.bytes!));
    }
  });
});
