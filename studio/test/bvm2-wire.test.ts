import { describe, expect, it } from 'vitest';

import {
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  BALLISTA_PROGRAM_ID,
  BPF_LOADER_UPGRADEABLE_ADDRESS,
  CAP_ALL_PROGRAMS_PINNED,
  CAP_IMMUTABLE,
  CAP_NO_CLOCK,
  CAP_NO_CLOCK_BRANCH,
  CAP_NO_SELF_REENTRY,
  CAP_USES_CLOCK,
  CAP_USES_GRANT_STATE,
  CAP_USES_VAULT_SIGNING,
  CAP_VAULT_ELIGIBLE,
  CAP_ZERO_CPI,
  CAPABILITY_BITS,
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  EMPTY_BOUND_PARAMS_HASH,
  FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
  FEE_CONFIG_ACCOUNT_LENGTH,
  FEE_CONFIG_ACCOUNT_VERSION,
  FEE_CONFIG_FLAGS_MASK,
  FEE_CONFIG_SEED,
  FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
  GRANT_ACCOUNT_HEADER_LEN,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  INSTRUCTIONS_SYSVAR_ID,
  IX_INIT_FEE_CONFIG,
  IX_UPDATE_FEE_CONFIG,
  JUPITER_V6_PROGRAM_ADDRESS,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_TEMPLATE_FEE_LAMPORTS,
  NO_INDEX,
  OP_IF,
  OP_INVOKE_VAULT_SIGNED,
  OP_READ_GRANT_STATE,
  OP_WRITE_GRANT_STATE,
  OPCODE_NAMES,
  PROGRAM_HEADER_LEN,
  RUNTIME_ERROR_NAMES,
  runtimeErrorCode,
  SINGLE_TX_CREATE_BYTES,
  SYSTEM_PROGRAM_ADDRESS,
  TEMPLATE_ACCOUNT_HEADER_LEN,
  TEMPLATE_FLAG_IMMUTABLE,
  TOKEN_PROGRAM_ADDRESS,
  VERIFIER_ERROR_NAMES,
} from '../src/bvm2/constants.js';
import {
  anchorAccountDiscriminator,
  anchorDiscriminator,
  base64Decode,
  base64Encode,
  compareBytes,
  concatBytes,
  decodeAddress,
  decodeBase58,
  encodeBase58,
  hexDecode,
  hexEncode,
  Sha256,
  sha256,
  sha256v,
  utf8Encode,
} from '../src/bvm2/crypto.js';
import { disassembleTemplate } from '../src/bvm2/disassemble.js';
import { decodePostConditionTrailer, encodePostConditionTrailer, type PostCondition } from '../src/bvm2/trailer.js';
import { computeCalleeSetHash, staticInstructionCu, verifyProgram } from '../src/bvm2/verify.js';
import {
  type AccountConstraint,
  type CapabilityManifest,
  decodeCapabilityManifest,
  decodeFeeConfigAccount,
  decodeGrantAccount,
  detectTemplatePayload,
  encodeCapabilityManifest,
  encodeFeeConfigAccount,
  encodeGrantAccount,
  encodeProgram,
  encodeTemplateAccountHeader,
  instructionWordLen,
  looksLikeFeeConfigAccount,
  packB4,
  packR3,
  packU16Pair,
  parseProgram,
  parseTemplateAccountHeader,
  type ProgramDef,
  unpackB4,
  unpackR3,
} from '../src/bvm2/wire.js';

// --- helpers -------------------------------------------------------------------------------------

const acct = (flags: number, extra: Partial<AccountConstraint> = {}): AccountConstraint => ({
  flags,
  addressIndex: NO_INDEX,
  ownerAIndex: NO_INDEX,
  ownerBIndex: NO_INDEX,
  minDataLen: 0,
  discOffset: 0,
  discBlobOffset: 0,
  discLen: 0,
  ...extra,
});

function program(def: Partial<ProgramDef>): Uint8Array {
  const accounts = def.accounts ?? [];
  const inputs = def.inputs ?? [];
  return encodeProgram({
    flags: 0,
    fixedAccountCount: accounts.length - (def.batchStride ?? 0),
    batchStride: 0,
    batchMinIterations: 0,
    batchMaxIterations: 0,
    fixedInputCount: inputs.length,
    rowInputCount: 0,
    accountGroupCount: 0,
    regsW64: 8,
    regsW128: 0,
    regsPk: 0,
    regsBytes: 0,
    carryLimitW64: 0,
    carryLimitW128: 0,
    carryLimitPk: 0,
    carryLimitBytes: 0,
    accounts,
    inputs,
    constsU64: [],
    code: [],
    cpis: [],
    cpiAccounts: [],
    segments: [],
    pubkeys: [],
    blob: new Uint8Array(0),
    ...def,
  });
}

const CONST_TRUE = (r: number) => packB4(2, 0, r, 1);
const REQUIRE = (r: number) => packB4(13, r, 0, 0);

// --- crypto --------------------------------------------------------------------------------------

describe('pure-TS crypto & encodings', () => {
  it('SHA-256 matches FIPS 180-4 test vectors', () => {
    expect(hexEncode(sha256(new Uint8Array(0)))).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
    expect(hexEncode(sha256(utf8Encode('abc')))).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    expect(hexEncode(sha256(utf8Encode('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq')))).toBe(
      '248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1',
    );
    const million = new Uint8Array(1_000_000).fill(0x61);
    expect(hexEncode(sha256(million))).toBe('cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0');
  });

  it('incremental hashing and sha256v equal one-shot hashing at every block boundary', () => {
    const data = Uint8Array.from({ length: 300 }, (_, i) => (i * 31 + 7) & 0xff);
    for (const split of [0, 1, 55, 56, 63, 64, 65, 128, 299]) {
      const h = new Sha256().update(data.subarray(0, split)).update(data.subarray(split)).digest();
      expect(hexEncode(h)).toBe(hexEncode(sha256(data)));
      expect(hexEncode(sha256v([data.subarray(0, split), data.subarray(split)]))).toBe(hexEncode(sha256(data)));
    }
  });

  it('Base58 round-trips well-known Solana addresses', () => {
    expect(encodeBase58(new Uint8Array(32))).toBe(SYSTEM_PROGRAM_ADDRESS);
    for (const addr of [TOKEN_PROGRAM_ADDRESS, JUPITER_V6_PROGRAM_ADDRESS, INSTRUCTIONS_SYSVAR_ID, BALLISTA_PROGRAM_ID]) {
      const bytes = decodeAddress(addr);
      expect(bytes.length).toBe(32);
      expect(encodeBase58(bytes)).toBe(addr);
    }
    expect(hexEncode(decodeAddress(TOKEN_PROGRAM_ADDRESS))).toBe('06ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9');
    expect(encodeBase58(Uint8Array.of(0, 0, 1))).toBe('112');
    expect(hexEncode(decodeBase58('112'))).toBe('000001');
    expect(() => decodeBase58('0OIl')).toThrow();
    expect(() => decodeAddress('abc')).toThrow();
  });

  it('hex and base64 codecs round-trip', () => {
    const bytes = Uint8Array.from({ length: 97 }, (_, i) => (i * 37) & 0xff);
    expect(hexDecode(hexEncode(bytes))).toEqual(bytes);
    expect(hexDecode('0xDE AD be:ef')).toEqual(Uint8Array.of(0xde, 0xad, 0xbe, 0xef));
    expect(base64Encode(utf8Encode('foobar'))).toBe('Zm9vYmFy');
    expect(base64Encode(utf8Encode('fo'))).toBe('Zm8=');
    for (let n = 0; n < 8; n += 1) expect(base64Decode(base64Encode(bytes.subarray(0, n * 11)))).toEqual(bytes.subarray(0, n * 11));
    expect(() => hexDecode('abc')).toThrow();
  });

  it('Anchor discriminators are sha256("global:"|"account:" + name)[0..8]', () => {
    expect(hexEncode(anchorDiscriminator('route'))).toBe('e517cb977ae3ad2a');
    expect(hexEncode(anchorAccountDiscriminator('PriceUpdateV2'))).toBe('22f123639d7ef4cd');
    expect(anchorDiscriminator('buy')).toEqual(sha256(utf8Encode('global:buy')).slice(0, 8));
    expect(anchorAccountDiscriminator('Position')).toEqual(sha256(utf8Encode('account:Position')).slice(0, 8));
  });
});

// --- constants -----------------------------------------------------------------------------------

describe('constants', () => {
  it('defines 42 opcodes, 58 runtime and 39 verifier error names, capability bits 0..=12 & 16..=26, and FeeConfig constants', () => {
    expect(Object.keys(OPCODE_NAMES).map(Number)).toEqual(Array.from({ length: 42 }, (_, i) => i + 1));
    expect(RUNTIME_ERROR_NAMES).toHaveLength(58);
    expect(RUNTIME_ERROR_NAMES[33]).toBe('AccountNotWritable');
    expect(RUNTIME_ERROR_NAMES[51]).toBe('GrantTemplateMismatch');
    expect(RUNTIME_ERROR_NAMES[52]).toBe('InvalidFeeConfig');
    expect(RUNTIME_ERROR_NAMES[53]).toBe('FeeConfigAlreadyInitialized');
    expect(RUNTIME_ERROR_NAMES[54]).toBe('InvalidFeeAuthority');
    expect(RUNTIME_ERROR_NAMES[55]).toBe('FeeConfigFrozen');
    expect(RUNTIME_ERROR_NAMES[56]).toBe('FeeExceedsCap');
    expect(RUNTIME_ERROR_NAMES[57]).toBe('InvalidFeeTreasury');
    expect(runtimeErrorCode('InvalidFeeConfig')).toBe(6052);
    expect(runtimeErrorCode('InvalidFeeTreasury')).toBe(6057);
    expect(VERIFIER_ERROR_NAMES).toHaveLength(39);
    expect(VERIFIER_ERROR_NAMES[37]).toBe('InvalidAccountGroup');
    expect(VERIFIER_ERROR_NAMES[38]).toBe('VaultPolicyNotEligible');
    expect(CAPABILITY_BITS.map((b) => b.bit)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26]);
    expect(SINGLE_TX_CREATE_BYTES).toBe(891);
    expect(FEE_CONFIG_SEED).toBe('fee_config');
    expect(FEE_CONFIG_ACCOUNT_DISCRIMINATOR).toBe(3);
    expect(FEE_CONFIG_ACCOUNT_VERSION).toBe(1);
    expect(FEE_CONFIG_ACCOUNT_LENGTH).toBe(88);
    expect(FEE_CONFIG_FLAGS_MASK).toBe(0);
    expect(FEE_UPDATE_FLAG_FREEZE_AUTHORITY).toBe(1);
    expect(DEFAULT_TEMPLATE_FEE_LAMPORTS).toBe(10_000_000n);
    expect(DEFAULT_GRANT_FEE_LAMPORTS).toBe(2_000_000n);
    expect(MAX_TEMPLATE_FEE_LAMPORTS).toBe(100_000_000n);
    expect(MAX_GRANT_FEE_LAMPORTS).toBe(20_000_000n);
    expect(IX_INIT_FEE_CONFIG).toBe(14);
    expect(IX_UPDATE_FEE_CONFIG).toBe(15);
    expect(hexEncode(decodeAddress(BPF_LOADER_UPGRADEABLE_ADDRESS))).toBe(
      '02a8f6914e88a1b0e210153ef763ae2b00c2b93d16c124d2c0537a1004800000',
    );
  });
});

// --- wire format ----------------------------------------------------------------------------------

describe('BVM2 wire format', () => {
  it('B4 / R3 packing and pure-match word lengths', () => {
    const w = packB4(21, 0x85, 3, 0x81);
    expect(unpackB4(w)).toEqual([21, 0x85, 3, 0x81]);
    const r = packR3(4, 63, 2, 5, 0x21);
    expect(unpackR3(r)).toEqual({ op: 4, dst: 63, a: 2, b: 5, sub: 0x21 });
    expect(() => packR3(4, 64, 0, 0, 0)).toThrow();
    expect(instructionWordLen(packR3(4, 0, 0, 0, 0))).toBe(1);
    expect(instructionWordLen(packR3(4, 0, 0, 0, 0x20))).toBe(2);
    expect(instructionWordLen(packB4(2, 4, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(35, 0, 0, 0))).toBe(3);
    expect(instructionWordLen(packB4(38, 0, 0, 0))).toBe(1);
    expect(instructionWordLen(packB4(39, 0, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(40, 0, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(41, 0, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(42, 0, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(0, 0, 0, 0))).toBeUndefined();
    expect(instructionWordLen(packB4(43, 0, 0, 0))).toBeUndefined();
  });

  it('encodes the 48-byte header with exact precomputed u16 section offsets', () => {
    const bytes = program({
      accounts: [acct(ACCOUNT_SIGNER), acct(ACCOUNT_EXECUTABLE, { addressIndex: 0 })],
      inputs: [{ inputType: 6, maxLen: 0 }],
      constsU64: [0x10n],
      code: [packB4(2, 1, 0, 0), REQUIRE(1)],
      pubkeys: [decodeAddress(TOKEN_PROGRAM_ADDRESS)],
      blob: Uint8Array.of(1, 2, 3),
    });
    const view = new DataView(bytes.buffer);
    expect([...bytes.subarray(0, 4)]).toEqual([0x42, 0x56, 0x4d, 0x32]);
    expect(bytes[4]).toBe(2);
    const offInputs = PROGRAM_HEADER_LEN + 2 * 16;
    expect(view.getUint16(32, true)).toBe(offInputs);
    expect(view.getUint16(34, true)).toBe(offInputs + 4);
    expect(view.getUint16(36, true)).toBe(offInputs + 4 + 8);
    expect(view.getUint16(38, true)).toBe(offInputs + 12 + 8);
    expect(view.getUint16(44, true)).toBe(offInputs + 12 + 8);
    expect(view.getUint16(46, true)).toBe(offInputs + 12 + 8 + 32);
    expect(bytes.length).toBe(offInputs + 12 + 8 + 32 + 3);
    const p = parseProgram(bytes);
    expect(p.header.codeWordCount).toBe(2);
    expect(p.constsU64).toEqual([0x10n]);
    expect(p.blob).toEqual(Uint8Array.of(1, 2, 3));
    expect(encodePrograms(p)).toEqual(bytes);
  });

  it('lays out the 16-byte AccountConstraint v2 exactly', () => {
    const bytes = program({
      accounts: [acct(ACCOUNT_STRICT_READONLY, { ownerAIndex: 0, minDataLen: 0x01020304, discOffset: 0x0506, discBlobOffset: 0, discLen: 8 })],
      code: [CONST_TRUE(0), REQUIRE(0)],
      pubkeys: [decodeAddress(TOKEN_PROGRAM_ADDRESS)],
      blob: new Uint8Array(8),
    });
    expect([...bytes.subarray(48, 64)]).toEqual([0x10, 0xff, 0x00, 0xff, 0x04, 0x03, 0x02, 0x01, 0x06, 0x05, 0x00, 0x00, 8, 0, 0, 0]);
  });

  it('rejects malformed payloads with the exact verifier error names', () => {
    const good = program({ code: [CONST_TRUE(0), REQUIRE(0)] });
    expect(verifyProgram(good).ok).toBe(true);
    expect(verifyProgram(good.subarray(0, 20)).error?.name).toBe('Truncated');
    expect(verifyProgram(concatBytes([good, Uint8Array.of(0)])).error?.name).toBe('SectionLengthMismatch');
    const badMagic = good.slice();
    badMagic[3] = 0x31;
    expect(verifyProgram(badMagic).error?.name).toBe('InvalidMagic');
    const badVersion = good.slice();
    badVersion[4] = 1;
    expect(verifyProgram(badVersion).error?.name).toBe('UnsupportedVersion');
    expect(verifyProgram(program({ code: [CONST_TRUE(0), packB4(13, 0, 1, 0)] })).error).toMatchObject({ name: 'InvalidInstruction', pc: 1 });
    expect(verifyProgram(program({ code: [REQUIRE(0)] })).error?.name).toBe('RegisterNotInitialized');
    expect(verifyProgram(program({ code: [packB4(2, 1, 0, 0), REQUIRE(0)], constsU64: [1n] })).error?.name).toBe('TypeMismatch');
  });

  it('verify_references rejects every dead record (const, pubkey, segment)', () => {
    const base = { code: [CONST_TRUE(0), REQUIRE(0)] };
    expect(verifyProgram(program({ ...base, constsU64: [7n] })).error).toMatchObject({ name: 'InvalidConst', context: 0 });
    expect(verifyProgram(program({ ...base, pubkeys: [new Uint8Array(32)] })).error).toMatchObject({ name: 'InvalidPubkey', context: 0 });
    expect(verifyProgram(program({ ...base, segments: [{ kind: 0, register: NO_INDEX, offset: 0, len: 1 }], blob: Uint8Array.of(9) })).error?.name).toBe('InvalidDataSegment');
  });

  it('encodes / parses the 48-byte CapabilityManifest and the 128-byte TemplateAccountHeader v3', () => {
    const m: CapabilityManifest = {
      capFlags: 0x00820a7f,
      worstCaseVmCu: 8070,
      maxExpandedCpis: 1,
      maxCpiAccounts: 64,
      maxSignerSlots: 1,
      maxWritableSlots: 2,
      pinnedCalleeCount: 1,
      reserved: 0,
      maxCpiDataLen: 539,
      calleeSetHash: Uint8Array.from({ length: 32 }, (_, i) => i),
    };
    const mb = encodeCapabilityManifest(m);
    expect(mb.length).toBe(48);
    expect([...mb.subarray(0, 16)]).toEqual([0x7f, 0x0a, 0x82, 0, 0x86, 0x1f, 0, 0, 1, 64, 1, 2, 1, 0, 0x1b, 0x02]);
    expect(decodeCapabilityManifest(mb)).toEqual(m);

    const payload = program({ code: [CONST_TRUE(0), REQUIRE(0)] });
    const creator = decodeAddress(JUPITER_V6_PROGRAM_ADDRESS);
    const header = encodeTemplateAccountHeader({ flags: 1, bump: 254, templateId: 0x0102, creator, payloadLen: payload.length, payloadHash: sha256(payload), manifest: m });
    expect(header.length).toBe(TEMPLATE_ACCOUNT_HEADER_LEN);
    expect([...header.subarray(0, 8)]).toEqual([1, 3, 1, 254, 1, 0, 2, 1]);
    expect(header.subarray(80, 128)).toEqual(mb);
    const parsed = parseTemplateAccountHeader(header);
    expect(parsed).toMatchObject({ discriminator: 1, version: 3, state: 1, flags: 1, templateId: 0x0102, payloadLen: payload.length, writtenLen: payload.length });
    expect(parsed.creator).toEqual(creator);
    expect(parsed.manifest).toEqual(m);

    const det = detectTemplatePayload(concatBytes([header, payload]));
    expect(det.kind).toBe('templateAccount');
    expect(det.program).toEqual(payload);
    expect(det.headerIssues).toEqual([]);
    expect(detectTemplatePayload(payload).kind).toBe('program');
    const tampered = concatBytes([header, payload]);
    tampered[60] = tampered[60]! ^ 1;
    expect(detectTemplatePayload(tampered).headerIssues).toContain('HashMismatch');
  });
});

function encodePrograms(p: ReturnType<typeof parseProgram>): Uint8Array {
  return encodeProgram({
    flags: p.header.flags,
    fixedAccountCount: p.header.fixedAccountCount,
    batchStride: p.header.batchStride,
    batchMinIterations: p.header.batchMinIterations,
    batchMaxIterations: p.header.batchMaxIterations,
    fixedInputCount: p.header.fixedInputCount,
    rowInputCount: p.header.rowInputCount,
    accountGroupCount: p.header.accountGroupCount,
    regsW64: p.header.regsW64,
    regsW128: p.header.regsW128,
    regsPk: p.header.regsPk,
    regsBytes: p.header.regsBytes,
    carryLimitW64: p.header.carryLimitW64,
    carryLimitW128: p.header.carryLimitW128,
    carryLimitPk: p.header.carryLimitPk,
    carryLimitBytes: p.header.carryLimitBytes,
    accounts: p.accounts,
    inputs: p.inputs,
    constsU64: p.constsU64,
    code: [...p.code],
    cpis: p.cpis,
    cpiAccounts: p.cpiAccounts,
    segments: p.segments,
    pubkeys: p.pubkeys,
    blob: p.blob,
  });
}

// --- §13 clarifications ---------------------------------------------------------------------------

describe('§13 Stage-2A clarifications', () => {
  it('§13.1 OP_IF / OP_ELSE require skip >= 3 (non-empty bodies)', () => {
    const bad = program({ code: [CONST_TRUE(0), packB4(14, 0, 2, 0), packB4(16, 0, 0, 0)] });
    expect(verifyProgram(bad).error).toMatchObject({ name: 'InvalidBranch', pc: 1 });
    const good = program({ code: [CONST_TRUE(0), packB4(14, 0, 3, 0), REQUIRE(0), packB4(16, 0, 0, 0)] });
    expect(verifyProgram(good).ok).toBe(true);
    const badElse = program({ code: [CONST_TRUE(0), packB4(14, 0, 3, 0), REQUIRE(0), packB4(15, 0, 2, 0), packB4(16, 0, 0, 0)] });
    expect(verifyProgram(badElse).error?.name).toBe('InvalidBranch');
  });

  it('§13.2 IF/ELSE contributes 30 + max(then_cu, else_cu) to the static worst-case CU', () => {
    // CONST_BOOL w0 (30) | IF w0 [CONST_BOOL w1; REQUIRE w1] (60) ELSE [CLOCK_SLOT w2] (80) ENDIF
    const bytes = program({
      code: [CONST_TRUE(0), packB4(14, 0, 4, 0), CONST_TRUE(1), REQUIRE(1), packB4(15, 0, 3, 0), packB4(31, 0, 2, 0), packB4(16, 0, 0, 0)],
    });
    const r = verifyProgram(bytes);
    expect(r.ok).toBe(true);
    expect(r.manifest!.worstCaseVmCu).toBe(600 + 30 + 30 + Math.max(60, 80));
    expect(r.manifest!.capFlags & CAP_USES_CLOCK).toBeTruthy();
    expect(r.manifest!.capFlags & CAP_NO_CLOCK).toBe(0);
    expect(staticInstructionCu(packB4(35, 0, 0, 0), 0)).toBe(5270);
    expect(staticInstructionCu(packB4(28, 0, 0, 0), 320)).toBe(150 + 280 * 10);
  });

  it('§13.3 static READ_ACCOUNT(BYTES) enforces off + len <= min_data_len', () => {
    // READ_ACCOUNT_BYTES b0, a0, off=8, len — then BYTES_LEN w0, b0 ; CMP w0 == w0 ; REQUIRE w0
    const build = (len: number) =>
      program({
        accounts: [acct(ACCOUNT_STRICT_READONLY, { minDataLen: 16 })],
        regsBytes: 1,
        code: [packB4(21, 10, 0, 0), packB4(8, 0, len, 0), packB4(25, 0, 0, 0), packR3(9, 1, 0, 0, 0), REQUIRE(1)],
      });
    expect(verifyProgram(build(8)).ok).toBe(true);
    expect(verifyProgram(build(9)).error).toMatchObject({ name: 'ReadOutOfBounds', pc: 0 });
  });

  it('§13.5 CAP_NO_SELF_REENTRY: set with 0 CPIs, cleared for unpinned or self-pinned callees', () => {
    const zero = verifyProgram(program({ code: [CONST_TRUE(0), REQUIRE(0)] })).manifest!;
    expect(zero.capFlags & CAP_NO_SELF_REENTRY).toBeTruthy();
    expect(zero.capFlags & CAP_ZERO_CPI).toBeTruthy();
    expect(zero.calleeSetHash).toEqual(new Uint8Array(32));
    const withCpi = (pin: string | undefined) =>
      verifyProgram(
        program({
          accounts: [acct(ACCOUNT_EXECUTABLE, pin ? { addressIndex: 0 } : {})],
          pubkeys: pin ? [decodeAddress(pin)] : [],
          code: [packB4(34, 0, NO_INDEX, 0)],
          cpis: [{ programAccount: 0, accountGroup: NO_INDEX, accountStart: 0, accountLen: 0, segmentLen: 0, segmentStart: 0, maxDataLen: 0 }],
        }),
      ).manifest!;
    const pinned = withCpi(TOKEN_PROGRAM_ADDRESS);
    expect(pinned.capFlags & CAP_NO_SELF_REENTRY).toBeTruthy();
    expect(pinned.capFlags & CAP_ALL_PROGRAMS_PINNED).toBeTruthy();
    const unpinned = withCpi(undefined);
    expect(unpinned.capFlags & CAP_NO_SELF_REENTRY).toBe(0);
    expect(unpinned.calleeSetHash).toEqual(new Uint8Array(32).fill(0xff));
    expect(withCpi(BALLISTA_PROGRAM_ID).capFlags & CAP_NO_SELF_REENTRY).toBe(0);
  });

  it('callee_set_hash = SHA-256("BVM2_CALLEES" ‖ sorted unique callees)', () => {
    const a = decodeAddress(TOKEN_PROGRAM_ADDRESS);
    const b = decodeAddress(JUPITER_V6_PROGRAM_ADDRESS);
    const cpi = (programAccount: number) => ({ programAccount, accountGroup: NO_INDEX, accountStart: 0, accountLen: 0, segmentLen: 0, segmentStart: 0, maxDataLen: 0 });
    const bytes = program({
      accounts: [acct(ACCOUNT_EXECUTABLE, { addressIndex: 0 }), acct(ACCOUNT_EXECUTABLE, { addressIndex: 1 })],
      pubkeys: [a, b],
      code: [packB4(34, 0, NO_INDEX, 0), packB4(34, 1, NO_INDEX, 0), packB4(34, 2, NO_INDEX, 0)],
      cpis: [cpi(0), cpi(1), cpi(0)],
    });
    const r = verifyProgram(bytes);
    expect(r.ok).toBe(true);
    const sorted = [a, b].sort(compareBytes);
    expect(r.manifest!.pinnedCalleeCount).toBe(2);
    expect(r.manifest!.maxExpandedCpis).toBe(3);
    expect(hexEncode(r.manifest!.calleeSetHash)).toBe(hexEncode(sha256(concatBytes([utf8Encode('BVM2_CALLEES'), ...sorted]))));
    expect(computeCalleeSetHash(parseProgram(bytes), false).calleeSetHash).toEqual(new Uint8Array(32));
  });

  it('§13.6 canonical disassembler: six headers, pipe flags, unpadded consts, typed registers, trailing newline', () => {
    const bytes = program({
      accounts: [acct(ACCOUNT_SIGNER | ACCOUNT_WRITABLE)],
      regsW64: 2,
      constsU64: [0x10n],
      code: [packB4(2, 1, 0, 0), packR3(9, 1, 0, 0, 0x20 | 5), 16, REQUIRE(1)],
    });
    const text = disassembleTemplate(bytes, verifyProgram(bytes).manifest);
    expect(text.endsWith('\n')).toBe(true);
    for (const h of ['ACCOUNTS:', 'INPUTS:', 'CONSTS:', 'PUBKEYS:', 'CODE:', 'CPIS:']) expect(text.split('\n')).toContain(h);
    expect(text).toContain('  a0: flags=S|W');
    expect(text).toContain('  c0 = 0x10');
    expect(text).toContain('  0000: CONST_U64 w0, c0');
    expect(text).toContain('  0001: CMP_GTE_U64 w1, w0, 16');
    expect(text).toMatch(/^; BVM2 v2 flags=0x00 banks\(w64=2\/carry=0, w128=0\/carry=0, pk=0\/carry=0, bytes=0\/carry=0\) batch\(stride=0, min=0, max=0\) groups=0\n; MANIFEST caps=0x[0-9a-f]{8} wc_cu=\d+/);
  });
});

// --- Lighthouse trailer -----------------------------------------------------------------------------

describe('Lighthouse post-condition trailer', () => {
  const owner = decodeAddress(TOKEN_PROGRAM_ADDRESS);
  const all: PostCondition[] = [
    { kind: 'solMinDelta', account: 0, minDelta: -5n },
    { kind: 'solMaxDebit', account: 1, maxDebit: 1_000_000n },
    { kind: 'tokenMinDelta', account: 2, minDelta: 42n },
    { kind: 'tokenMaxDebit', account: 3, maxDebit: (1n << 64n) - 1n },
    { kind: 'tokenAuthorityUnchanged', account: 4 },
    { kind: 'accountOwnerIs', account: 5, expectedOwner: owner },
    { kind: 'accountDataEq', account: 6, offset: 0x0102, expected: Uint8Array.of(0xaa, 0xbb) },
  ];

  it('encodes all 7 kinds byte-exactly and decodes with exact EOF', () => {
    const t = encodePostConditionTrailer(all);
    expect(t[0]).toBe(7);
    expect([...t.subarray(1, 11)]).toEqual([1, 0, 0xfb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    expect([...t.subarray(11, 21)]).toEqual([2, 1, 0x40, 0x42, 0x0f, 0, 0, 0, 0, 0]);
    expect(t.length).toBe(1 + 10 * 4 + 2 + 34 + 7);
    expect([...t.subarray(t.length - 7)]).toEqual([7, 6, 0x02, 0x01, 2, 0xaa, 0xbb]);
    expect(decodePostConditionTrailer(t)).toEqual(all);
  });

  it('enforces 1..=16 records, <= 512 bytes, known kinds and exact EOF', () => {
    expect(() => encodePostConditionTrailer([])).toThrow();
    expect(() => encodePostConditionTrailer(Array.from({ length: 17 }, () => ({ kind: 'tokenAuthorityUnchanged' as const, account: 0 })))).toThrow();
    expect(() => encodePostConditionTrailer(Array.from({ length: 16 }, () => ({ kind: 'accountDataEq' as const, account: 0, offset: 0, expected: new Uint8Array(64) })))).toThrow(/512/);
    expect(() => encodePostConditionTrailer([{ kind: 'accountDataEq', account: 0, offset: 0, expected: new Uint8Array(0) }])).toThrow();
    expect(() => decodePostConditionTrailer(new Uint8Array(0))).toThrow();
    expect(() => decodePostConditionTrailer(Uint8Array.of(0))).toThrow();
    expect(() => decodePostConditionTrailer(Uint8Array.of(1, 9, 0))).toThrow(/unknown kind/);
    expect(() => decodePostConditionTrailer(Uint8Array.of(1, 5, 0, 0))).toThrow(/trailing/);
    expect(() => decodePostConditionTrailer(Uint8Array.of(1, 1, 0, 0))).toThrow(/truncated/);
    expect(() => decodePostConditionTrailer(Uint8Array.of(1, 5, 3), 2)).toThrow();
  });
});

// --- Phase 2: PolicyVault, GrantAccount & Strict Vault Gate -----------------------------------------

describe('Phase 2: PolicyVault, GrantAccount & Strict Vault Gate', () => {
  it('encodes / decodes 200-byte GrantAccountHeader + inline state and validates all 7 strict invariants', () => {
    const owner = decodeAddress(TOKEN_PROGRAM_ADDRESS);
    const tpl = decodeAddress(JUPITER_V6_PROGRAM_ADDRESS);
    const hash = sha256(utf8Encode('policy'));
    const delegate = new Uint8Array(32);
    const state = Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8);
    const bytes = encodeGrantAccount(
      {
        owner,
        policyTemplate: tpl,
        templatePayloadHash: hash,
        delegate,
        boundParamsHash: EMPTY_BOUND_PARAMS_HASH,
        salt: 7,
        grantId: 42,
        bump: 254,
        vaultBump: 253,
        flags: GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
        stateLen: 8,
        runsUsed: 0,
        maxRuns: 1,
        expiryTs: 1_800_000_000n,
        readySlot: 123_456n,
      },
      state,
    );
    expect(bytes.length).toBe(GRANT_ACCOUNT_HEADER_LEN + 8);
    const decoded = decodeGrantAccount(bytes);
    expect(decoded.issues).toEqual([]);
    expect(decoded.header).toMatchObject({ discriminator: 2, version: 1, salt: 7, grantId: 42, maxRuns: 1, stateLen: 8 });
    expect(decoded.state).toEqual(state);

    // Violate invariant 3: PUBLIC_DELEGATE with non-zero delegate (delegate occupies bytes 112..144).
    const badPub = bytes.slice();
    badPub[112] = 1;
    expect(decodeGrantAccount(badPub).issues).toContain('PublicDelegateMustBeZero');
    // Violate invariant 4: AUTO_CLOSE_ON_EXHAUST with max_runs = 0 (max_runs occupies bytes 176..180).
    const badAuto = bytes.slice();
    badAuto.fill(0, 176, 180);
    expect(decodeGrantAccount(badAuto).issues).toContain('AutoCloseRequiresMaxRuns');
    // Violate invariant 5: negative expiry_ts (expiry_ts occupies bytes 184..192).
    const badExp = bytes.slice();
    badExp.fill(0xff, 184, 192);
    expect(decodeGrantAccount(badExp).issues.some((x) => x.startsWith('NegativeExpiryTs'))).toBe(true);
  });

  it('enforces Strict Vault Gate (VaultPolicyNotEligible 6138), VS disassembly order, and grantStateClockTainted', () => {
    const vaultProg = program({
      accounts: [
        acct(ACCOUNT_EXECUTABLE | ACCOUNT_STRICT_READONLY, { addressIndex: 0 }),
        acct(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE),
      ],
      pubkeys: [decodeAddress(SYSTEM_PROGRAM_ADDRESS)],
      cpis: [{ programAccount: 0, accountGroup: NO_INDEX, accountStart: 0, accountLen: 1, segmentLen: 0, segmentStart: 0, maxDataLen: 0 }],
      cpiAccounts: [{ account: 1, flags: ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE }],
      code: [packB4(OP_INVOKE_VAULT_SIGNED, 0, NO_INDEX, 0)],
    });
    // Missing TEMPLATE_FLAG_IMMUTABLE triggers VaultPolicyNotEligible (6138) with context = CAP_IMMUTABLE.
    const fail = verifyProgram(vaultProg, { templateFlags: 0 });
    expect(fail.ok).toBe(false);
    expect(fail.error).toMatchObject({ name: 'VaultPolicyNotEligible', code: 6138, context: CAP_IMMUTABLE });

    // With TEMPLATE_FLAG_IMMUTABLE: passes and sets CAP_VAULT_ELIGIBLE | CAP_USES_VAULT_SIGNING.
    const ok = verifyProgram(vaultProg, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    expect(ok.ok).toBe(true);
    expect(ok.manifest!.capFlags & CAP_VAULT_ELIGIBLE).toBeTruthy();
    expect(ok.manifest!.capFlags & CAP_USES_VAULT_SIGNING).toBeTruthy();
    const dis = disassembleTemplate(vaultProg, ok.manifest);
    expect(dis).toContain('flags=VS|W');
    expect(dis).toContain('INVOKE_VAULT_SIGNED cpi0');

    // Clock taint laundering through grant.state: CLOCK -> WRITE_GRANT_STATE -> READ_GRANT_STATE -> IF clears CAP_NO_CLOCK_BRANCH -> fails Strict Vault Gate!
    const launder = program({
      regsW64: 4,
      code: [
        packB4(31, 0, 0, 0), // CLOCK_SLOT w0 (u64)
        packB4(OP_WRITE_GRANT_STATE, 5, 0, 0), // WRITE_GRANT_STATE(u64=5) w0, off=0
        packU16Pair(0, 0),
        packB4(OP_READ_GRANT_STATE, 5, 1, 0), // READ_GRANT_STATE(u64=5) w1, off=0
        packU16Pair(0, 0),
        packR3(9, 2, 1, 1, 0), // CMP_EQ_U64 w2, w1, w1
        packB4(OP_IF, 2, 3, 0), // IF w2 (clock-tainted!)
        REQUIRE(2),
        packB4(16, 0, 0, 0), // ENDIF
      ],
    });
    const launderRes = verifyProgram(launder, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    expect(launderRes.ok).toBe(false);
    expect(launderRes.error).toMatchObject({ name: 'VaultPolicyNotEligible', code: 6138 });
    expect((launderRes.error!.context ?? 0) & CAP_NO_CLOCK_BRANCH).toBeTruthy();
    void CAP_USES_GRANT_STATE;
  });
});

// --- FeeConfig account (88 B) --------------------------------------------------------------------

describe('FeeConfig account wire format', () => {
  const authority = decodeAddress(JUPITER_V6_PROGRAM_ADDRESS);
  const treasury = decodeAddress(TOKEN_PROGRAM_ADDRESS);

  it('encodes / decodes valid mutable and frozen 88-byte FeeConfig accounts with exact offsets', () => {
    const bytes = encodeFeeConfigAccount({
      bump: 254,
      authority,
      treasury,
      templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
      grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
    });
    expect(bytes.length).toBe(FEE_CONFIG_ACCOUNT_LENGTH);
    expect([...bytes.subarray(0, 8)]).toEqual([3, 1, 254, 0, 0, 0, 0, 0]);
    expect(bytes.subarray(8, 40)).toEqual(authority);
    expect(bytes.subarray(40, 72)).toEqual(treasury);
    const dv = new DataView(bytes.buffer);
    expect(dv.getBigUint64(72, true)).toBe(10_000_000n);
    expect(dv.getBigUint64(80, true)).toBe(2_000_000n);
    expect(looksLikeFeeConfigAccount(bytes)).toBe(true);

    const decoded = decodeFeeConfigAccount(bytes);
    expect(decoded.issues).toEqual([]);
    expect(decoded.frozen).toBe(false);
    expect(decoded.header).toMatchObject({
      discriminator: 3,
      version: 1,
      bump: 254,
      flags: 0,
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });
    expect(decoded.header.authority).toEqual(authority);
    expect(decoded.header.treasury).toEqual(treasury);

    // Frozen authority ([0; 32]) with exact hard-cap fees and 0-fee configurations are both valid.
    const frozenCap = encodeFeeConfigAccount({
      bump: 253,
      authority: new Uint8Array(32),
      treasury,
      templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS,
      grantFeeLamports: MAX_GRANT_FEE_LAMPORTS,
    });
    const decodedFrozen = decodeFeeConfigAccount(frozenCap);
    expect(decodedFrozen.issues).toEqual([]);
    expect(decodedFrozen.frozen).toBe(true);
    expect(decodedFrozen.header.templateFeeLamports).toBe(100_000_000n);
    expect(decodedFrozen.header.grantFeeLamports).toBe(20_000_000n);

    const zeroFees = decodeFeeConfigAccount(
      encodeFeeConfigAccount({ authority, treasury, templateFeeLamports: 0n, grantFeeLamports: 0n }),
    );
    expect(zeroFees.issues).toEqual([]);
    expect(zeroFees.header.templateFeeLamports).toBe(0n);
    expect(zeroFees.header.grantFeeLamports).toBe(0n);
  });

  it('enforces all 7 strict FeeConfigAccount::parse invariants', () => {
    const valid = encodeFeeConfigAccount({ bump: 254, authority, treasury });

    // 1. Exact 88-byte length (< 88 throws, > 88 flags AccountLengthMismatch).
    expect(looksLikeFeeConfigAccount(valid.subarray(0, 87))).toBe(false);
    expect(() => decodeFeeConfigAccount(valid.subarray(0, 87))).toThrow(/88 bytes/);
    const tooLong = concatBytes([valid, Uint8Array.of(0)]);
    expect(looksLikeFeeConfigAccount(tooLong)).toBe(false);
    expect(decodeFeeConfigAccount(tooLong).issues).toContain('AccountLengthMismatch(expected=88, actual=89)');

    // 2. Discriminator == 3.
    const badDisc = valid.slice();
    badDisc[0] = 2;
    expect(looksLikeFeeConfigAccount(badDisc)).toBe(false);
    expect(decodeFeeConfigAccount(badDisc).issues).toContain('InvalidDiscriminator(2)');

    // 3. Version == 1.
    const badVer = valid.slice();
    badVer[1] = 2;
    expect(looksLikeFeeConfigAccount(badVer)).toBe(false);
    expect(decodeFeeConfigAccount(badVer).issues).toContain('UnsupportedVersion(2)');

    // 4. Flags == 0 (FEE_CONFIG_FLAGS_MASK = 0).
    const badFlags = valid.slice();
    badFlags[3] = 1;
    expect(decodeFeeConfigAccount(badFlags).issues).toContain('InvalidFlags(0x1)');

    // 5. Reserved bytes [4..8] == [0; 4].
    const badRes = valid.slice();
    badRes[7] = 1;
    expect(decodeFeeConfigAccount(badRes).issues).toContain('InvalidReservedBytes');

    // 6. Treasury != [0; 32].
    const badTreasury = encodeFeeConfigAccount({ authority, treasury: new Uint8Array(32) });
    expect(decodeFeeConfigAccount(badTreasury).issues).toContain('InvalidTreasury');

    // 7. Template & grant fee hard caps.
    const overTemplate = encodeFeeConfigAccount({
      authority,
      treasury,
      templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS + 1n,
      grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
    });
    expect(decodeFeeConfigAccount(overTemplate).issues).toContain('TemplateFeeExceedsCap(100000001 > 100000000)');

    const overGrant = encodeFeeConfigAccount({
      authority,
      treasury,
      templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
      grantFeeLamports: MAX_GRANT_FEE_LAMPORTS + 1n,
    });
    expect(decodeFeeConfigAccount(overGrant).issues).toContain('GrantFeeExceedsCap(20000001 > 20000000)');
  });
});
