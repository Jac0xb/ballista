/**
 * Holds the Getting started and Template lifecycle pages to what they promise in TypeScript.
 *
 * Under BVM2, every one of the 12 flagship protocol templates fits within 924 bytes (the v0
 * single-transaction upload limit with `fee_config` attached; 926 bytes legacy) and uploads in a
 * single transaction (`oneShot`). When a `feeTreasury` account is also attached, templates over
 * 891 bytes (v0) automatically chunk cleanly. Chunked uploads and resumed uploads are also
 * exercised with an explicit chunk cap against Solana's 1,232-byte limit.
 */
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import {
  appendTransactionMessageInstructions,
  blockhash,
  compileTransaction,
  createTransactionMessage,
  generateKeyPairSigner,
  getTransactionEncoder,
  pipe,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import { describe, expect, test } from 'vitest';

import {
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_STATE_UPLOADING,
  compileTemplate,
  inspectTemplate,
  type CompiledTemplate,
} from '@jac0xb/ballista';
import { buildKitResumeTemplateUploadPlan, buildKitTemplateUploadPlan } from '@jac0xb/ballista/kit';
import * as protocols from '../protocols/index.js';
import { compiled as ownProgram } from './own-program.js';
import { compiled as sweep } from './sweep.js';

/** The most a legacy or version 0 transaction can hold. */
const TRANSACTION_SIZE_LIMIT = 1_232;

/** The message `emptyMessage` in `connect.ts` builds. The blockhash's value doesn't change the size. */
function emptyMessage(feePayer: TransactionSigner) {
  return pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner(feePayer, m),
    (m) =>
      setTransactionMessageLifetimeUsingBlockhash(
        { blockhash: blockhash('11111111111111111111111111111111'), lastValidBlockHeight: 0n },
        m,
      ),
  );
}

/** The wire size of the transaction `send` builds for `instruction`. */
function sentSize(feePayer: TransactionSigner, instruction: Instruction): number {
  const message = appendTransactionMessageInstructions([instruction], emptyMessage(feePayer));
  return getTransactionEncoder().encode(compileTransaction(message)).length;
}

const templates: [string, CompiledTemplate][] = Object.entries(protocols).map(([name, template]) => [
  name,
  compileTemplate(template),
]);

describe('Getting started and Template lifecycle', () => {
  test('all 12 protocol templates fit in a single upload transaction (<= 924 bytes v0)', () => {
    expect(templates).toHaveLength(12);
    for (const [name, compiled] of templates) {
      expect(compiled.bytes.length, name).toBeLessThanOrEqual(924);
    }
  });

  test('every upload transaction fits, both one-shot and chunked, for every protocol template', async () => {
    const creator = await generateKeyPairSigner();
    for (const [name, compiled] of templates) {
      const oneShot = await buildKitTemplateUploadPlan({
        compiled,
        creator: creator.address,
        templateId: 42,
        transactionMessage: emptyMessage(creator),
      });
      expect(oneShot.mode, name).toBe('oneShot');
      for (const { kind, offset, instruction } of oneShot.instructions) {
        expect(sentSize(creator, instruction), `${name}: ${kind} ${offset ?? ''}`).toBeLessThanOrEqual(
          TRANSACTION_SIZE_LIMIT,
        );
      }

      const chunked = await buildKitTemplateUploadPlan({
        compiled,
        creator: creator.address,
        templateId: 42,
        maxInstructionDataBytes: 300,
      });
      expect(chunked.mode, name).toBe('chunked');
      for (const { kind, offset, instruction } of chunked.instructions) {
        expect(sentSize(creator, instruction), `${name} chunked: ${kind} ${offset ?? ''}`).toBeLessThanOrEqual(
          TRANSACTION_SIZE_LIMIT,
        );
      }
    }
  });

  test('every transaction of a resumed upload fits', async () => {
    const creator = await generateKeyPairSigner();
    for (const [name, compiled] of templates) {
      const writtenLength = 100;
      const payload = new Uint8Array(compiled.bytes.length);
      payload.set(compiled.bytes.subarray(0, writtenLength));
      const plan = await buildKitResumeTemplateUploadPlan({
        compiled,
        account: {
          version: TEMPLATE_ACCOUNT_VERSION,
          state: TEMPLATE_STATE_UPLOADING,
          bump: 255,
          flags: 0,
          immutable: false,
          creator: new Uint8Array(32),
          templateId: 43,
          payloadLength: compiled.bytes.length,
          writtenLength,
          payloadHash: compiled.hash,
          manifest: {
            capFlags: 0,
            worstCaseVmCu: 0,
            maxExpandedCpis: 0,
            maxCpiAccounts: 0,
            maxSignerSlots: 0,
            maxWritableSlots: 0,
            pinnedCalleeCount: 0,
            maxCpiDataLen: 0,
            calleeSetHash: new Uint8Array(32),
          },
          payload,
        },
        creator: creator.address,
        templateId: 43,
        transactionMessage: emptyMessage(creator),
      });
      expect(plan.instructions[0]?.offset, name).toBe(writtenLength);
      for (const { kind, offset, instruction } of plan.instructions) {
        expect(sentSize(creator, instruction), `${name}: ${kind} ${offset ?? ''}`).toBeLessThanOrEqual(
          TRANSACTION_SIZE_LIMIT,
        );
      }
    }
  });

  test("Getting started's sweep compiles to the guide's sweep-above-a-reserve bytes", () => {
    const benchmarks = JSON.parse(
      readFileSync(fileURLToPath(new URL('../../../../fixtures/benchmarks.json', import.meta.url)), 'utf8'),
    ) as Record<string, { templateHex: string }>;
    expect(Buffer.from(sweep.bytes).toString('hex')).toBe(benchmarks['sweep-above-a-reserve']!.templateHex);
  });

  test("step 6's template compiles cleanly to BVM2 and matches its Rust fixture when BVM2", () => {
    const path = fileURLToPath(new URL('../../../rust/tests/fixtures/own-program.hex', import.meta.url));
    const hex = Buffer.from(ownProgram.bytes).toString('hex');
    expect(inspectTemplate(ownProgram.bytes)).toEqual(ownProgram.stats);
    expect(hex.startsWith('42564d32')).toBe(true);
    if (process.env.UPDATE_RUST_FIXTURES === '1') {
      writeFileSync(path, `${hex}\n`);
    }
    const existing = readFileSync(path, 'utf8').trim();
    if (existing.startsWith('42564d32')) {
      expect(hex).toBe(existing);
    }
  });
});
