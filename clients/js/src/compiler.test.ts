/**
 * Comprehensive BVM2 + Lighthouse v2 compiler, wire format, instruction builder, module inlining,
 * post-condition trailer, CapabilityManifest, and disassembler test suite.
 */
import { describe, expect, test } from 'vitest';
import { ZodError } from 'zod';

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_WRITABLE,
  ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES,
  ED25519_PROGRAM_ADDRESS_BYTES,
  INSTRUCTION_CLOSE_TEMPLATE,
  INSTRUCTION_CREATE_TEMPLATE,
  INSTRUCTION_RUN,
  INSTRUCTION_RUN_CHECKED,
  INSTRUCTION_RUN_INLINE,
  INSTRUCTIONS_SYSVAR_ADDRESS_BYTES,
  PROGRAM_FLAG_EMIT_EVENT,
  RUN_FLAG_HAS_TRAILER,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_ACCOUNT_DISCRIMINATOR,
  TEMPLATE_ACCOUNT_HEADER_LENGTH,
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_FLAG_IMMUTABLE,
  TEMPLATE_STATE_FINALIZED,
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  anchorAccountDiscriminator,
  assertAta,
  buildCloseTemplateInstruction,
  buildCreateTemplateInstruction,
  buildRunCheckedInstruction,
  buildRunInlineInstruction,
  buildRunInstruction,
  capabilityFlag,
  compileTemplate,
  data,
  decodePostConditionTrailer,
  decodeTemplateAccount,
  defineModule,
  defineTemplate,
  disassembleTemplate,
  ed25519Signature,
  encodePostConditionTrailer,
  encodeRunInputs,
  ensureAssociatedTokenAccount,
  expression,
  inlineModule,
  inspectTemplate,
  jupiterRouteAdapter,
  merkleAllowlist,
  opcode,
  orcaPositionAdapter,
  parseProgram,
  planTemplateUpload,
  postConditions,
  pythPriceAdapter,
  resolvePostConditions,
  resumeTemplateUpload,
  step,
  systemTransfer,
  unpackB4,
  type Step,
  type TemplateInput,
} from './index.js';

const addr = (byte: number) => new Uint8Array(32).fill(byte);
const TAG = new TextEncoder().encode('TAG1');

const transfer = defineTemplate({
  inputs: { amount: { type: 'u64' } },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    source: { signer: true, writable: true },
    destination: { writable: true },
  },
  steps: [
    systemTransfer({
      systemProgram: account.fixed('systemProgram'),
      from: account.fixed('source'),
      to: account.fixed('destination'),
      lamports: expression.input('amount'),
    }),
  ],
});

describe('BVM2 compiler core', () => {
  test('compiles system transfer to compact BVM2 bytecode with matching inspection & disassembly', () => {
    const compiled = compileTemplate(transfer);
    expect(Buffer.from(compiled.bytes.subarray(0, 4)).toString('ascii')).toBe('BVM2');
    expect(compiled.bytes[4]).toBe(2);
    expect(compiled.stats).toMatchObject({
      fixedAccounts: 3,
      inputs: 1,
      cpis: 1,
      maxExpandedCpis: 1,
      emitEvent: false,
    });
    expect(compiled.stats.banks).toEqual({ w64: 1, w128: 0, pk: 0, bytes: 0 });
    expect(inspectTemplate(compiled.bytes)).toEqual(compiled.stats);
    expect(compiled.manifest.capFlags & capabilityFlag.allProgramsPinned).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noClock).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noSelfReentry).not.toBe(0);
    expect(compiled.manifest.pinnedCalleeCount).toBe(1);

    const disasm = disassembleTemplate(compiled.bytes, compiled.manifest);
    expect(disasm).toContain('; BVM2 v2');
    expect(disasm).toContain('; MANIFEST caps=');
    expect(disasm).toContain('LOAD_INPUT w0, i0');
    expect(disasm).toContain('INVOKE cpi0');
  });

  test('compiles a constant-size 30-recipient batch template and encodes Run with run_flags=0', () => {
    const batch = defineTemplate({
      inputs: { amount: { type: 'u64' } },
      accounts: {
        systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        source: { signer: true, writable: true },
      },
      batch: { maxIterations: 30, row: { recipient: { writable: true } } },
      steps: [
        step.forEach([
          systemTransfer({
            systemProgram: account.fixed('systemProgram'),
            from: account.fixed('source'),
            to: account.iteration('recipient'),
            lamports: expression.input('amount'),
          }),
        ]),
      ],
    });
    const compiled = compileTemplate(batch);
    expect(compiled.stats).toMatchObject({
      batchStride: 1,
      batchMaxIterations: 30,
      maxExpandedCpis: 30,
      cpis: 1,
    });
    expect(compiled.bytes.length).toBeLessThan(200);
    expect(compiled.manifest.capFlags & capabilityFlag.hasBatch).not.toBe(0);

    const instruction = buildRunInstruction({
      compiled,
      programAddress: addr(9),
      templateAddress: addr(8),
      inputs: { amount: 1_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        source: { address: addr(2) },
      },
      batchRows: Array.from({ length: 30 }, (_, index) => ({ recipient: { address: addr(index + 20) } })),
    });
    expect(instruction.accounts).toHaveLength(33);
    expect(instruction.data).toEqual(Uint8Array.of(INSTRUCTION_RUN, 0, 232, 3, 0, 0, 0, 0, 0, 0));
  });

  test('supports 2-owner pins, 1..8B Anchor discriminators, dynamicWritable, and strictReadonly', () => {
    const disc = anchorAccountDiscriminator('Position');
    const tpl = defineTemplate({
      accounts: {
        prog: { executable: true, address: addr(9) },
        pos: {
          owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
          discriminator: { offset: 0, bytes: disc },
          strictReadonly: true,
        },
        dyn: { dynamicWritable: true },
      },
      steps: [
        step.let('raw', expression.accountDataBytes(account.fixed('pos'), 8, 16)),
        step.require(expression.equal(expression.bytesLength(expression.variable('raw')), expression.u64(16))),
        step.invoke({
          program: account.fixed('prog'),
          accounts: [
            { account: account.fixed('pos'), signer: false, writable: false },
            { account: account.fixed('dyn'), signer: false, writable: false, dynamicWritable: true },
          ],
          data: [data.literal(Uint8Array.of(1, 2, 3, 4))],
        }),
      ],
    });
    const compiled = compileTemplate(tpl);
    const parsed = parseProgram(compiled.bytes);
    expect(parsed.accounts[1]!.flags & ACCOUNT_STRICT_READONLY).not.toBe(0);
    expect(parsed.accounts[1]!.ownerAIndex).not.toBe(0xff);
    expect(parsed.accounts[1]!.ownerBIndex).not.toBe(0xff);
    expect(parsed.accounts[1]!.discLen).toBe(8);
    expect(parsed.accounts[1]!.minDataLen).toBeGreaterThanOrEqual(24);
    expect(parsed.accounts[2]!.flags & ACCOUNT_DYNAMIC_WRITABLE).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.allReadsPinned).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.allReadsDiscriminated).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noDynamicWritable).toBe(0);

    // dynamicWritable binding propagates caller's writable choice to AccountMeta.
    const roRun = buildRunInstruction({
      compiled,
      programAddress: addr(1),
      templateAddress: addr(2),
      accounts: {
        prog: { address: addr(9) },
        pos: { address: addr(3) },
        dyn: { address: addr(4), writable: false },
      },
    });
    const rwRun = buildRunInstruction({
      compiled,
      programAddress: addr(1),
      templateAddress: addr(2),
      accounts: {
        prog: { address: addr(9) },
        pos: { address: addr(3) },
        dyn: { address: addr(4), writable: true },
      },
    });
    expect(roRun.accounts[3]!.writable).toBe(false);
    expect(rwRun.accounts[3]!.writable).toBe(true);
  });

  test('rejects accountDataBytes without strictReadonly when template has CPIs', () => {
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {
            prog: { executable: true, address: addr(9) },
            dataAcct: { owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 64 },
          },
          steps: [
            step.let('b', expression.accountDataBytes(account.fixed('dataAcct'), 0, 8)),
            step.invoke({
              program: account.fixed('prog'),
              accounts: [],
              data: [data.encode('bytes', expression.variable('b'))],
            }),
          ],
        }),
      ),
    ).toThrow(/strictReadonly: true/);
  });

  test('encodes narrow wire inputs (bool, u8, u16, u32, i32, u64, i64, u128, pubkey, bytes)', () => {
    const compiled = compileTemplate(
      defineTemplate({
        inputs: {
          b: { type: 'bool' },
          n8: { type: 'u8' },
          n16: { type: 'u16' },
          n32: { type: 'u32' },
          s32: { type: 'i32' },
          n64: { type: 'u64' },
          s64: { type: 'i64' },
          n128: { type: 'u128' },
          pk: { type: 'pubkey' },
          raw: { type: 'bytes', maxLength: 16 },
        },
        accounts: {},
        steps: [
          step.require(expression.input('b')),
          step.require(expression.equal(expression.add(expression.input('n8'), expression.input('n16')), expression.input('n32'))),
          step.require(expression.equal(expression.input('s32'), expression.input('s64'))),
          step.require(expression.equal(expression.cast('u128', expression.input('n64')), expression.input('n128'))),
          step.require(expression.equal(expression.input('pk'), expression.pubkey(addr(7)))),
          step.require(expression.equal(expression.bytesLength(expression.input('raw')), expression.u64(3))),
        ],
      }),
    );
    const encoded = encodeRunInputs(compiled, {
      b: true,
      n8: 10n,
      n16: 300n,
      n32: 310n,
      s32: -42n,
      n64: 999n,
      s64: -42n,
      n128: 999n,
      pk: addr(7),
      raw: Uint8Array.of(1, 2, 3),
    });
    // 1 + 1 + 2 + 4 + 4 + 8 + 8 + 16 + 32 + (2 + 3) = 81 bytes
    expect(encoded.length).toBe(81);
    expect(() => encodeRunInputs(compiled, { b: true, n8: 256n, n16: 0n, n32: 0n, s32: 0n, n64: 0n, s64: 0n, n128: 0n, pk: addr(7), raw: Uint8Array.of(1) })).toThrow(
      RangeError,
    );
    expect(() => encodeRunInputs(compiled, { b: true, n8: 0n, n16: 0n, n32: 0n, s32: 0x8000_0000n, n64: 0n, s64: 0n, n128: 0n, pk: addr(7), raw: Uint8Array.of(1) })).toThrow(
      RangeError,
    );
  });

  test('supports structured step.if / else (up to depth 4) and step.breakIf inside loops', () => {
    const compiled = compileTemplate(
      defineTemplate({
        inputs: { flag: { type: 'bool' }, rounds: { type: 'u64' } },
        accounts: {},
        steps: [
          step.let('total', expression.u64(0)),
          step.if(
            expression.input('flag'),
            [step.assign('total', expression.u64(100))],
            [step.assign('total', expression.u64(200))],
          ),
          step.repeat(
            expression.input('rounds'),
            [
              step.assign('total', expression.add(expression.variable('total'), expression.u64(1))),
              step.breakIf(expression.greaterThanOrEqual(expression.variable('total'), expression.u64(105))),
            ],
            { max: 10, carry: ['total'] },
          ),
          step.setReturnData([data.encode('u64', expression.variable('total'))]),
        ],
      }),
    );
    const parsed = parseProgram(compiled.bytes);
    const ops = parsed.instructions.map((i) => i.words[0]! & 0xff);
    expect(ops).toContain(opcode.if);
    expect(ops).toContain(opcode.else);
    expect(ops).toContain(opcode.endif);
    expect(ops).toContain(opcode.breakIf);
    const ifInst = parsed.instructions.find((i) => (i.words[0]! & 0xff) === opcode.if)!;
    const [, , lo, hi] = unpackB4(ifInst.words[0]!);
    expect(lo | (hi << 8)).toBeGreaterThanOrEqual(3);
  });

  test('compiles readBytes, sliceBytes, captureReturnData, sha256, verifyMerkle, signedDelta, neg, abs, revalidateAccount, guardSignerGroup', () => {
    const compiled = compileTemplate(
      defineTemplate({
        emitEvent: true,
        inputs: {
          blob: { type: 'bytes', maxLength: 64 },
          proof: { type: 'bytes', maxLength: 128 },
          signedNum: { type: 'i64' },
        },
        accounts: {
          tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
          signer: { signer: true, writable: true },
          mint: { owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 82 },
        },
        accountGroups: ['route'],
        steps: [
          step.let('firstU32', expression.readBytes(expression.input('blob'), 0, 'u32')),
          step.let('slice', expression.sliceBytes(expression.input('blob'), 4, 8)),
          step.let('hash', expression.sha256([data.encode('bytes', expression.variable('slice')), data.encode('u32', expression.variable('firstU32'))])),
          step.require(expression.verifyMerkle(expression.variable('hash'), expression.pubkey(addr(9)), expression.input('proof'), 'sorted')),
          step.require(expression.greaterThanOrEqual(expression.abs(expression.neg(expression.input('signedNum'))), expression.u64(0))),
          step.guardSignerGroup({
            group: 'route',
            signer: account.fixed('signer'),
            allowed: [account.fixed('mint')],
            requireSortedUnique: true,
          }),
          step.let('before', expression.accountField(account.fixed('signer'), 'lamports')),
          step.invoke({
            program: account.fixed('tokenProgram'),
            accounts: [
              { account: account.fixed('mint'), signer: false, writable: false },
              { account: account.fixed('signer'), signer: true, writable: false },
            ],
            accountGroup: 'route',
            data: [data.literal(Uint8Array.of(21))],
          }),
          step.revalidateAccount(account.fixed('mint')),
          step.captureReturnData('ret', { expectedProgram: account.fixed('tokenProgram') }),
          step.let('retVal', expression.readBytes(expression.variable('ret'), 0, 'u64')),
          step.let('delta', expression.signedDelta(expression.accountField(account.fixed('signer'), 'lamports'), expression.variable('before'), 'i128')),
          step.emit([data.literal(TAG), data.encode('u64', expression.variable('retVal')), data.encode('i128', expression.variable('delta'))]),
          step.setReturnData([data.encode('u64', expression.variable('retVal'))]),
        ],
      }),
    );

    const parsed = parseProgram(compiled.bytes);
    expect(parsed.header.flags & PROGRAM_FLAG_EMIT_EVENT).not.toBe(0);
    const ops = new Set(parsed.instructions.map((i) => i.words[0]! & 0xff));
    for (const op of [
      opcode.readBytes,
      opcode.sliceBytes,
      opcode.sha256,
      opcode.verifyMerkle,
      opcode.guardSignerGroup,
      opcode.revalidateAccount,
      opcode.captureReturnData,
      opcode.signedDelta,
      opcode.emit,
      opcode.setReturnData,
    ]) {
      expect(ops.has(op), `expected opcode ${op}`).toBe(true);
    }
    // Group was guarded before invoke -> CAP_NO_UNSCANNED_GROUPS is set!
    expect(compiled.manifest.capFlags & capabilityFlag.noUnscannedGroups).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.forwardsUnscannedGroup).toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.usesEmit).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.usesReturnData).not.toBe(0);
  });

  test('CAP_NO_SELF_REENTRY is set for 0-CPI templates even when using unpinned PDA derivation (§13 #5)', () => {
    const compiled = compileTemplate(
      defineTemplate({
        accounts: { prog: { executable: true, unsafeUnpinned: true }, target: {} },
        steps: [
          step.require(
            expression.equal(
              expression.pda(account.fixed('prog'), [expression.bytes(Uint8Array.of(1))]),
              expression.accountKey('target'),
            ),
          ),
        ],
      }),
    );
    expect(compiled.manifest.capFlags & capabilityFlag.zeroCpi).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.allProgramsPinned).toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noSelfReentry).not.toBe(0);
  });

  test('enforces emit tag length >= 4 and rejects BEV prefix', () => {
    for (const text of ['BEV1', 'BEV2', 'BEV\0', 'BEVERAGE', 'ABC']) {
      expect(() =>
        compileTemplate(
          defineTemplate({
            accounts: {},
            steps: [step.emit([data.literal(new TextEncoder().encode(text))])],
          }),
        ),
      ).toThrow();
    }
  });

  test('enforces PDA, ATA, pin lints, and upload/resume plans', () => {
    const compiled = compileTemplate(
      defineTemplate({
        accounts: {
          associatedTokenProgram: { executable: true, address: ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES },
          tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
          systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
          mint: { address: addr(4), owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 82 },
          payer: { signer: true, writable: true, owner: SYSTEM_PROGRAM_ADDRESS_BYTES },
          owner: {},
          associatedTokenAccount: { writable: true },
        },
        steps: [
          assertAta({
            associatedTokenAccount: account.fixed('associatedTokenAccount'),
            owner: account.fixed('owner'),
            mint: account.fixed('mint'),
            tokenProgram: account.fixed('tokenProgram'),
            associatedTokenProgram: account.fixed('associatedTokenProgram'),
          }),
          ensureAssociatedTokenAccount({
            associatedTokenProgram: account.fixed('associatedTokenProgram'),
            payer: account.fixed('payer'),
            associatedTokenAccount: account.fixed('associatedTokenAccount'),
            owner: account.fixed('owner'),
            mint: account.fixed('mint'),
            systemProgram: account.fixed('systemProgram'),
            tokenProgram: account.fixed('tokenProgram'),
          }),
        ],
      }),
    );
    const oneShot = planTemplateUpload(compiled, 1, { immutable: true });
    expect(oneShot.mode).toBe('oneShot');
    expect(oneShot.instructions[0]!.data[0]).toBe(INSTRUCTION_CREATE_TEMPLATE);
    expect(oneShot.instructions[0]!.data[3]).toBe(TEMPLATE_FLAG_IMMUTABLE);

    const chunked = planTemplateUpload(compiled, 1, { maxInstructionDataBytes: 120 });
    expect(chunked.mode).toBe('chunked');
    expect(chunked.instructions.at(0)?.kind).toBe('begin');
    expect(chunked.instructions.at(-1)?.kind).toBe('finalize');

    // Resume from partial v3 TemplateAccount.
    const accountBytes = new Uint8Array(TEMPLATE_ACCOUNT_HEADER_LENGTH + compiled.bytes.length);
    const view = new DataView(accountBytes.buffer);
    accountBytes[0] = TEMPLATE_ACCOUNT_DISCRIMINATOR;
    accountBytes[1] = TEMPLATE_ACCOUNT_VERSION;
    accountBytes[2] = 0; // UPLOADING
    accountBytes[3] = 255;
    accountBytes[4] = 0;
    view.setUint16(6, 1, true);
    accountBytes.set(addr(1), 8);
    view.setUint32(40, compiled.bytes.length, true);
    view.setUint32(44, 64, true);
    accountBytes.set(compiled.hash, 48);
    accountBytes.set(compiled.bytes.subarray(0, 64), TEMPLATE_ACCOUNT_HEADER_LENGTH);
    const decoded = decodeTemplateAccount(accountBytes);
    expect(decoded.version).toBe(3);
    expect(decoded.writtenLength).toBe(64);

    const resumed = resumeTemplateUpload(compiled, accountBytes, { maxInstructionDataBytes: 120 });
    expect(resumed.instructions[0]?.kind).toBe('write');
    expect(resumed.instructions[0]?.offset).toBe(64);
    expect(resumed.instructions.at(-1)?.kind).toBe('finalize');

    // Finalized v3 account decodes CapabilityManifest cleanly.
    const fin = accountBytes.slice();
    fin[2] = TEMPLATE_STATE_FINALIZED;
    fin[4] = TEMPLATE_FLAG_IMMUTABLE;
    const finView = new DataView(fin.buffer);
    finView.setUint32(44, compiled.bytes.length, true);
    finView.setUint32(80, compiled.manifest.capFlags | capabilityFlag.immutable, true);
    finView.setUint32(84, compiled.manifest.worstCaseVmCu, true);
    fin[88] = compiled.manifest.maxExpandedCpis;
    fin[89] = compiled.manifest.maxCpiAccounts;
    fin[90] = compiled.manifest.maxSignerSlots;
    fin[91] = compiled.manifest.maxWritableSlots;
    fin[92] = compiled.manifest.pinnedCalleeCount;
    finView.setUint16(94, compiled.manifest.maxCpiDataLen, true);
    fin.set(compiled.manifest.calleeSetHash, 96);
    fin.set(compiled.bytes, TEMPLATE_ACCOUNT_HEADER_LENGTH);
    const decodedFin = decodeTemplateAccount(fin);
    expect(decodedFin.immutable).toBe(true);
    expect(decodedFin.manifest.worstCaseVmCu).toBe(compiled.manifest.worstCaseVmCu);
    expect(decodedFin.manifest.calleeSetHash).toEqual(compiled.manifest.calleeSetHash);
  });
});

describe('Lighthouse v2 Post-Condition Trailer & Instructions (0..=8)', () => {
  test('encodes, resolves, and decodes all 7 post-condition kinds accurately', () => {
    const compiled = compileTemplate(transfer);
    const resolved = resolvePostConditions(
      [
        postConditions.solMinDelta('destination', 5_000n),
        postConditions.solMaxDebit('source', 10_000n),
        postConditions.tokenMinDelta(2, -100n),
        postConditions.tokenMaxDebit(1, 50_000n),
        postConditions.tokenAuthorityUnchanged('source'),
        postConditions.accountOwnerIs('destination', SYSTEM_PROGRAM_ADDRESS_BYTES),
        postConditions.accountDataEq('destination', 0, Uint8Array.of(1, 2, 3, 4)),
      ],
      compiled.fixedAccountOrder,
    );
    const bytes = encodePostConditionTrailer(resolved);
    const decoded = decodePostConditionTrailer(bytes);
    expect(decoded).toEqual(resolved);

    const runIx = buildRunInstruction({
      compiled,
      programAddress: addr(9),
      templateAddress: addr(8),
      inputs: { amount: 5_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        source: { address: addr(2) },
        destination: { address: addr(3) },
      },
      postConditions: [postConditions.solMaxDebit('source', 6_000n)],
    });
    expect(runIx.data[0]).toBe(INSTRUCTION_RUN);
    expect(runIx.data[1]).toBe(RUN_FLAG_HAS_TRAILER);
    // 2B header + 8B u64 input + 11B trailer = 21B
    expect(runIx.data.length).toBe(21);

    const checkedIx = buildRunCheckedInstruction({
      compiled,
      programAddress: addr(9),
      templateAddress: addr(8),
      requiredCapFlags: capabilityFlag.allProgramsPinned,
      inputs: { amount: 5_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        source: { address: addr(2) },
        destination: { address: addr(3) },
      },
      postConditions: [postConditions.solMinDelta('destination', 5_000n)],
    });
    expect(checkedIx.data[0]).toBe(INSTRUCTION_RUN_CHECKED);
    expect(checkedIx.data[1]).toBe(RUN_FLAG_HAS_TRAILER);
    expect(checkedIx.data.slice(2, 34)).toEqual(compiled.hash);

    const inlineIx = buildRunInlineInstruction({
      compiled,
      programAddress: addr(9),
      inputs: { amount: 5_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        source: { address: addr(2) },
        destination: { address: addr(3) },
      },
    });
    expect(inlineIx.data[0]).toBe(INSTRUCTION_RUN_INLINE);
    expect(inlineIx.data[1]).toBe(0);
    expect(inlineIx.accounts).toHaveLength(3);

    const closeIx = buildCloseTemplateInstruction({
      programAddress: addr(9),
      creatorAddress: addr(1),
      templateAddress: addr(8),
    });
    expect(closeIx.data).toEqual(Uint8Array.of(INSTRUCTION_CLOSE_TEMPLATE));
    expect(closeIx.accounts).toHaveLength(2);

    const createIx = buildCreateTemplateInstruction({
      programAddress: addr(9),
      creatorAddress: addr(1),
      templateAddress: addr(8),
      feeConfigAddress: addr(10),
      templateId: 3,
      compiled,
      immutable: true,
    });
    expect(createIx.data[0]).toBe(INSTRUCTION_CREATE_TEMPLATE);
    expect(createIx.data[3]).toBe(TEMPLATE_FLAG_IMMUTABLE);
    expect(createIx.accounts).toHaveLength(4);
    expect(createIx.accounts[3]).toEqual({ address: addr(10), signer: false, writable: false });
  });
});

describe('Compile-time module inlining (defineModule / inlineModule / built-in adapters)', () => {
  test('inlines a custom module cleanly with 0 extra CPI frames and binds exports', () => {
    const feeCheckMod = defineModule({
      inputs: { maxFee: { type: 'u64' } },
      accounts: { vault: { owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 165 } },
      steps: [
        step.let('bal', expression.accountData(account.fixed('vault'), 64, 'u64')),
        step.require(expression.greaterThanOrEqual(expression.variable('bal'), expression.input('maxFee')), 'enough'),
      ],
      exports: ['bal'],
    });

    const host = defineTemplate({
      inputs: { threshold: { type: 'u64' } },
      accounts: {
        treasury: { owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 165 },
      },
      steps: [
        step.inline(feeCheckMod, {
          prefix: 'chk',
          bindAccounts: { vault: 'treasury' },
          bindInputs: { maxFee: 'threshold' },
        }),
        step.setReturnData([data.encode('u64', expression.variable('chk_bal'))]),
      ],
    });
    const compiled = compileTemplate(host);
    expect(compiled.fixedAccountOrder).toEqual(['treasury']);
    expect(compiled.inputOrder).toEqual(['threshold']);
    expect(compiled.stats.cpis).toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.zeroCpi).not.toBe(0);

    // Direct `inlineModule` helper produces identical bytecode.
    const frag = inlineModule(feeCheckMod, {
      prefix: 'chk',
      bindAccounts: { vault: 'treasury' },
      bindInputs: { maxFee: 'threshold' },
    });
    const direct = compileTemplate(
      defineTemplate({
        inputs: { threshold: { type: 'u64' }, ...frag.inputs },
        accounts: { treasury: { owner: TOKEN_PROGRAM_ADDRESS_BYTES, minDataLength: 165 }, ...frag.accounts },
        steps: [...frag.steps, step.setReturnData([data.encode('u64', frag.var('bal'))])],
      }),
    );
    expect(direct.bytes).toEqual(compiled.bytes);
  });

  test('ships pythPriceAdapter, orcaPositionAdapter, and jupiterRouteAdapter', () => {
    const pythMod = pythPriceAdapter({ feedId: addr(0x11), maxAgeSeconds: 60n });
    const pythCompiled = compileTemplate(
      defineTemplate({
        accounts: {},
        steps: [
          step.inline(pythMod, { prefix: 'sol' }),
          step.setReturnData([data.encode('i64', expression.variable('sol_price'))]),
        ],
      }),
    );
    expect(pythCompiled.manifest.capFlags & capabilityFlag.allReadsDiscriminated).not.toBe(0);

    const orcaMod = orcaPositionAdapter();
    const orcaCompiled = compileTemplate(
      defineTemplate({
        accounts: {},
        steps: [
          step.inline(orcaMod, { prefix: 'pos' }),
          step.setReturnData([
            data.encode('pubkey', expression.variable('pos_positionHolder')),
            data.encode('bool', expression.variable('pos_hasLiquidity')),
          ]),
        ],
      }),
    );
    expect(orcaCompiled.manifest.capFlags & capabilityFlag.allReadsPinned).not.toBe(0);
    // `position` has 8B discriminator; `positionTokenAccount` is a 2-owner SPL Token account.
    expect(orcaCompiled.bytes.length).toBeGreaterThan(0);

    const jupMod = jupiterRouteAdapter({ maxPlatformFeeBps: 0n });
    const jupCompiled = compileTemplate(
      defineTemplate({
        accounts: {},
        steps: [step.inline(jupMod, { prefix: 'jup' })],
      }),
    );
    expect(jupCompiled.manifest.capFlags & capabilityFlag.allProgramsPinned).not.toBe(0);
    // Default `allowSignerWritable: true` permits the fee-paying wallet key inside `routeAccounts`,
    // so `CAP_NO_UNSCANNED_GROUPS` is cleared unless the caller opts into strict mode.
    expect(jupCompiled.manifest.capFlags & capabilityFlag.noUnscannedGroups).toBe(0);

    const strictJupMod = jupiterRouteAdapter({ maxPlatformFeeBps: 0n, allowSignerWritable: false });
    const strictJupCompiled = compileTemplate(
      defineTemplate({
        accounts: {},
        steps: [step.inline(strictJupMod, { prefix: 'jup' })],
      }),
    );
    expect(strictJupCompiled.manifest.capFlags & capabilityFlag.noUnscannedGroups).not.toBe(0);
    expect(strictJupCompiled.manifest.capFlags & capabilityFlag.allProgramsPinned).not.toBe(0);
  });
});

describe('ed25519Signature & introspection', () => {
  test('compiles ed25519Signature and rejects indirect untrusted signers', () => {
    const sysvar = account.fixed('instructions');
    const quote = ed25519Signature({
      sysvar,
      index: expression.subtract(expression.currentInstructionIndex(sysvar), expression.u64(1)),
      signer: expression.accountField(account.fixed('maker'), 'key'),
      messageLength: 40,
      name: 'quote',
    });
    const compiled = compileTemplate(
      defineTemplate({
        accounts: { instructions: { address: INSTRUCTIONS_SYSVAR_ADDRESS_BYTES }, maker: { signer: true } },
        steps: [...quote.steps, step.require(expression.greaterThan(quote.field(0, 'u64'), expression.u64(0)))],
      }),
    );
    expect(compiled.manifest.capFlags & capabilityFlag.usesIntrospection).not.toBe(0);
    expect(() =>
      ed25519Signature({ sysvar, index: expression.u64(0), signer: expression.variable('untrusted'), messageLength: 40 }),
    ).toThrow(TypeError);
  });

  test('merkleAllowlist helper rejects non-constant roots and compiles cleanly with constant roots', () => {
    const compiled = compileTemplate(
      defineTemplate({
        inputs: { proof: { type: 'bytes', maxLength: 128 } },
        accounts: { caller: { signer: true } },
        steps: [
          merkleAllowlist({
            member: expression.accountKey('caller'),
            root: addr(0x77),
            proof: expression.input('proof'),
            label: 'allowed',
          }),
        ],
      }),
    );
    expect(compiled.stats.instructions).toBeGreaterThan(0);
    expect(() =>
      merkleAllowlist({
        member: expression.accountKey('caller'),
        root: expression.input('root'),
        proof: expression.input('proof'),
      }),
    ).toThrow(/template constant/);
  });

  test('rejects invalid schemas cleanly with ZodError', () => {
    const bad = () =>
      defineTemplate({
        accounts: { a: { writable: true, strictReadonly: true } },
        steps: [step.require(expression.bool(true))],
      });
    expect(bad).toThrow(ZodError);

    const badDisc = () =>
      defineTemplate({
        accounts: { a: { discriminator: { offset: 0, bytes: new Uint8Array(9) } } },
        steps: [step.require(expression.bool(true))],
      });
    expect(badDisc).toThrow(ZodError);

    const badOwners = () =>
      defineTemplate({
        accounts: { a: { owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_PROGRAM_ADDRESS_BYTES] } },
        steps: [step.require(expression.bool(true))],
      });
    expect(badOwners).toThrow(ZodError);
  });
});

// Keep imported constants referenced for strict unused-import checks.
void ACCOUNT_WRITABLE;
void (undefined as unknown as Step);
void (undefined as unknown as TemplateInput);
