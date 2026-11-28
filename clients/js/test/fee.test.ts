import {
  AccountRole,
  address,
  appendTransactionMessageInstruction,
  blockhash,
  compileTransaction,
  createNoopSigner,
  createTransactionMessage,
  getAddressDecoder,
  getAddressEncoder,
  getProgramDerivedAddress,
  getTransactionEncoder,
  pipe,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
  type Address,
  type Instruction,
} from '@solana/kit';
import { describe, expect, test } from 'vitest';

import {
  BALLISTA_PROGRAM_ADDRESS,
  BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES,
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  FEE_CONFIG_ACCOUNT_DISCRIMINATOR,
  FEE_CONFIG_ACCOUNT_LENGTH,
  FEE_CONFIG_ACCOUNT_VERSION,
  FEE_CONFIG_FLAGS_MASK,
  FEE_CONFIG_SEED,
  FEE_UPDATE_FLAGS_MASK,
  FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
  INSTRUCTION_CREATE_GRANT,
  INSTRUCTION_CREATE_TEMPLATE,
  INSTRUCTION_FINALIZE_TEMPLATE,
  INSTRUCTION_INIT_FEE_CONFIG,
  INSTRUCTION_UPDATE_FEE_CONFIG,
  MAX_GRANT_FEE_LAMPORTS,
  MAX_TEMPLATE_FEE_LAMPORTS,
  RUNTIME_ERROR_NAMES,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_ACCOUNT_VERSION,
  TEMPLATE_STATE_UPLOADING,
  account,
  addressBytes,
  buildCreateGrantInstruction,
  buildCreateTemplateInstruction,
  buildFinalizeTemplateInstruction,
  buildInitFeeConfigInstruction,
  buildUpdateFeeConfigInstruction,
  compileTemplate,
  decodeBallistaError,
  decodeFeeConfigAccount,
  defineTemplate,
  encodeInitFeeConfig,
  encodeUpdateFeeConfig,
  explainRunError,
  expression,
  parseFeeConfigAccount,
  step,
  systemTransfer,
  type CompiledTemplate,
} from '@jac0xb/ballista';
import {
  BALLISTA_ADDRESS,
  BPF_LOADER_UPGRADEABLE_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  buildKitCreateGrantInstruction,
  buildKitCreateTemplateInstruction,
  buildKitFinalizeTemplateInstruction,
  buildKitInitFeeConfigInstruction,
  buildKitResumeTemplateUploadPlan,
  buildKitTemplateUploadPlan,
  buildKitUpdateFeeConfigInstruction,
  fetchFeeConfigAccount,
  findFeeConfigAddress,
  findProgramDataAddress,
  getFeeConfigAddress,
  getProgramDataAddress,
  getTemplateAddress,
} from '@jac0xb/ballista/kit';
import { jupiterOracleCheckedSwap } from '../examples/protocols/jupiter-oracle-checked-swap.js';
import { compiled as gettingStartedSweep } from '../examples/start/sweep.js';
import { encodeBase58 } from '../src/base58.js';

const encoder = getAddressEncoder();
const decoder = getAddressDecoder();
const addrBytes = (byte: number) => new Uint8Array(32).fill(byte);
const kitAddr = (byte: number): Address => decoder.decode(addrBytes(byte));
const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64');

const ZERO_32 = new Uint8Array(32);
const LATEST_BLOCKHASH = {
  blockhash: blockhash('11111111111111111111111111111111'),
  lastValidBlockHeight: 1n,
};

function buildMockFeeConfigBytes(
  overrides: {
    disc?: number;
    version?: number;
    bump?: number;
    flags?: number;
    reservedOffset?: number;
    reservedValue?: number;
    authority?: Uint8Array;
    treasury?: Uint8Array;
    templateFeeLamports?: bigint;
    grantFeeLamports?: bigint;
    length?: number;
  } = {},
): Uint8Array {
  const length = overrides.length ?? FEE_CONFIG_ACCOUNT_LENGTH;
  const buf = new Uint8Array(length);
  if (length < FEE_CONFIG_ACCOUNT_LENGTH) return buf;
  const view = new DataView(buf.buffer);
  buf[0] = overrides.disc ?? FEE_CONFIG_ACCOUNT_DISCRIMINATOR;
  buf[1] = overrides.version ?? FEE_CONFIG_ACCOUNT_VERSION;
  buf[2] = overrides.bump ?? 254;
  buf[3] = overrides.flags ?? 0;
  if (overrides.reservedOffset !== undefined) {
    buf[overrides.reservedOffset] = overrides.reservedValue ?? 1;
  }
  buf.set(overrides.authority ?? addrBytes(1), 8);
  buf.set(overrides.treasury ?? addrBytes(2), 40);
  view.setBigUint64(72, overrides.templateFeeLamports ?? DEFAULT_TEMPLATE_FEE_LAMPORTS, true);
  view.setBigUint64(80, overrides.grantFeeLamports ?? DEFAULT_GRANT_FEE_LAMPORTS, true);
  return buf;
}

function minimalCompiledTemplate(): CompiledTemplate {
  return compileTemplate(
    defineTemplate({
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
    }),
  );
}

/** Synthesizes a `CompiledTemplate` wrapper with an exact payload byte length for tx-sizing checks. */
function syntheticCompiledWithPayloadLength(length: number): CompiledTemplate {
  const base = minimalCompiledTemplate();
  const bytes = new Uint8Array(length);
  bytes.set(base.bytes.subarray(0, Math.min(length, base.bytes.length)));
  return { ...base, bytes };
}

function baseTxMessage(version: 'legacy' | 0, feePayer: Address) {
  return pipe(
    createTransactionMessage({ version }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(LATEST_BLOCKHASH, m),
  );
}

function compiledTxByteLength(version: 'legacy' | 0, feePayer: Address, instruction: Instruction): number {
  const msg = appendTransactionMessageInstruction(instruction, baseTxMessage(version, feePayer));
  return getTransactionEncoder().encode(compileTransaction(msg)).length;
}

describe('FeeConfig constants, BPF Loader bytes, and error table', () => {
  test('exports exact protocol fee constants and BPF Loader Upgradeable v3 bytes', () => {
    expect(new TextDecoder().decode(FEE_CONFIG_SEED)).toBe('fee_config');
    expect(FEE_CONFIG_ACCOUNT_DISCRIMINATOR).toBe(3);
    expect(FEE_CONFIG_ACCOUNT_VERSION).toBe(1);
    expect(FEE_CONFIG_ACCOUNT_LENGTH).toBe(88);
    expect(FEE_CONFIG_FLAGS_MASK).toBe(0);
    expect(FEE_UPDATE_FLAG_FREEZE_AUTHORITY).toBe(1);
    expect(FEE_UPDATE_FLAGS_MASK).toBe(1);
    expect(DEFAULT_TEMPLATE_FEE_LAMPORTS).toBe(10_000_000n);
    expect(DEFAULT_GRANT_FEE_LAMPORTS).toBe(2_000_000n);
    expect(MAX_TEMPLATE_FEE_LAMPORTS).toBe(100_000_000n);
    expect(MAX_GRANT_FEE_LAMPORTS).toBe(20_000_000n);
    expect(INSTRUCTION_INIT_FEE_CONFIG).toBe(14);
    expect(INSTRUCTION_UPDATE_FEE_CONFIG).toBe(15);

    const expectedBase58 = 'BPFLoaderUpgradeab1e11111111111111111111111';
    expect(BPF_LOADER_UPGRADEABLE_ADDRESS).toBe(address(expectedBase58));
    expect(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES).toEqual(addressBytes(expectedBase58));
    expect(encodeBase58(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES)).toBe(expectedBase58);
    expect(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES).toEqual(
      Uint8Array.from(encoder.encode(BPF_LOADER_UPGRADEABLE_ADDRESS)),
    );
  });

  test('appends all 6 fee runtime errors (6052..=6057) as non-PC errors and confirms Getting Started error code', () => {
    expect(RUNTIME_ERROR_NAMES).toHaveLength(58);
    const feeErrors = [
      [6052, 'InvalidFeeConfig'],
      [6053, 'FeeConfigAlreadyInitialized'],
      [6054, 'InvalidFeeAuthority'],
      [6055, 'FeeConfigFrozen'],
      [6056, 'FeeExceedsCap'],
      [6057, 'InvalidFeeTreasury'],
    ] as const;
    const compiled = minimalCompiledTemplate();
    for (const [code, name] of feeErrors) {
      expect(decodeBallistaError(code)).toEqual({
        code,
        kind: code,
        name,
        context: 0,
        source: 'runtime',
      });
      const explained = explainRunError(code, compiled);
      expect(explained?.message).toBe(name);
      expect(explained?.step).toBeUndefined();
    }
    expect(decodeBallistaError(6058)).toBeUndefined();

    // Verify Getting Started sweep failure code matches `examples/start/getting-started.ts`.
    const aboveReservePc = gettingStartedSweep.sourceMap.findLast((e) => e.label === 'aboveReserve')!.pc;
    const expectedCode = (aboveReservePc << 16) | 6018;
    expect(expectedCode).toBe(202626);
    expect(explainRunError(expectedCode, gettingStartedSweep)?.message).toBe(
      'RequirementFailed at steps[1] (aboveReserve)',
    );
  });
});

describe('decodeFeeConfigAccount (all 7 invariants)', () => {
  test('decodes valid live, frozen, zero-fee, and max-cap 88-byte FeeConfig accounts', () => {
    const live = decodeFeeConfigAccount(buildMockFeeConfigBytes());
    expect(live).toEqual({
      version: 1,
      bump: 254,
      flags: 0,
      authority: addrBytes(1),
      frozen: false,
      treasury: addrBytes(2),
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });
    expect(parseFeeConfigAccount).toBe(decodeFeeConfigAccount);

    const frozenMax = decodeFeeConfigAccount(
      buildMockFeeConfigBytes({
        bump: 255,
        authority: ZERO_32,
        treasury: addrBytes(9),
        templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS,
        grantFeeLamports: MAX_GRANT_FEE_LAMPORTS,
      }),
    );
    expect(frozenMax.frozen).toBe(true);
    expect(frozenMax.authority).toEqual(ZERO_32);
    expect(frozenMax.templateFeeLamports).toBe(MAX_TEMPLATE_FEE_LAMPORTS);
    expect(frozenMax.grantFeeLamports).toBe(MAX_GRANT_FEE_LAMPORTS);

    const zeroFees = decodeFeeConfigAccount(
      buildMockFeeConfigBytes({ templateFeeLamports: 0n, grantFeeLamports: 0n }),
    );
    expect(zeroFees.templateFeeLamports).toBe(0n);
    expect(zeroFees.grantFeeLamports).toBe(0n);
  });

  test('rejects every single violation of the 7 invariants', () => {
    // 1. Exact length 88
    expect(() => decodeFeeConfigAccount(new Uint8Array(87))).toThrow(/truncated/);
    expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ length: 89 }))).toThrow(/length 89/);
    // 2. Discriminator == 3
    expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ disc: 2 }))).toThrow(/discriminator/);
    // 3. Version == 1
    expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ version: 2 }))).toThrow(/version/);
    // 4. Flags == 0
    expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ flags: 1 }))).toThrow(/flags/);
    // 5. reserved0[0..4] all zero
    for (const offset of [4, 5, 6, 7]) {
      expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ reservedOffset: offset }))).toThrow(/reserved/);
    }
    // 6. Non-zero treasury
    expect(() => decodeFeeConfigAccount(buildMockFeeConfigBytes({ treasury: ZERO_32 }))).toThrow(/zero address/);
    // 7. Hard protocol caps
    expect(() =>
      decodeFeeConfigAccount(buildMockFeeConfigBytes({ templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS + 1n })),
    ).toThrow(/exceeds maximum/);
    expect(() =>
      decodeFeeConfigAccount(buildMockFeeConfigBytes({ grantFeeLamports: MAX_GRANT_FEE_LAMPORTS + 1n })),
    ).toThrow(/exceeds maximum/);
  });
});

describe('InitFeeConfig (14) and UpdateFeeConfig (15) codecs and builders', () => {
  const program = Uint8Array.from(encoder.encode(BALLISTA_ADDRESS));
  const upgradeAuthority = addrBytes(10);
  const payer = addrBytes(11);
  const programData = addrBytes(12);
  const feeConfig = addrBytes(13);
  const authority = addrBytes(14);
  const treasury = addrBytes(15);

  test('encodes exact 82-byte InitFeeConfig and UpdateFeeConfig wire layouts', () => {
    const initDefault = encodeInitFeeConfig({ authority, treasury });
    expect(initDefault).toHaveLength(82);
    expect(initDefault[0]).toBe(INSTRUCTION_INIT_FEE_CONFIG);
    expect(initDefault[1]).toBe(0);
    expect(initDefault.slice(2, 34)).toEqual(authority);
    expect(initDefault.slice(34, 66)).toEqual(treasury);
    const initView = new DataView(initDefault.buffer, initDefault.byteOffset, initDefault.byteLength);
    expect(initView.getBigUint64(66, true)).toBe(DEFAULT_TEMPLATE_FEE_LAMPORTS);
    expect(initView.getBigUint64(74, true)).toBe(DEFAULT_GRANT_FEE_LAMPORTS);

    const updateFrozen = encodeUpdateFeeConfig({
      freezeAuthority: true,
      newTreasury: treasury,
      templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS,
      grantFeeLamports: MAX_GRANT_FEE_LAMPORTS,
    });
    expect(updateFrozen).toHaveLength(82);
    expect(updateFrozen[0]).toBe(INSTRUCTION_UPDATE_FEE_CONFIG);
    expect(updateFrozen[1]).toBe(FEE_UPDATE_FLAG_FREEZE_AUTHORITY);
    expect(updateFrozen.slice(2, 34)).toEqual(ZERO_32);
    expect(updateFrozen.slice(34, 66)).toEqual(treasury);
    const updView = new DataView(updateFrozen.buffer, updateFrozen.byteOffset, updateFrozen.byteLength);
    expect(updView.getBigUint64(66, true)).toBe(MAX_TEMPLATE_FEE_LAMPORTS);
    expect(updView.getBigUint64(74, true)).toBe(MAX_GRANT_FEE_LAMPORTS);
  });

  test('builds InitFeeConfig (5 accounts) and UpdateFeeConfig (2 accounts) with kernel-matching validation', () => {
    // Separate upgradeAuthority vs payer (Squads-style readonly upgradeAuthority)
    const initSplit = buildInitFeeConfigInstruction({
      programAddress: program,
      upgradeAuthorityAddress: upgradeAuthority,
      payerAddress: payer,
      programDataAddress: programData,
      feeConfigAddress: feeConfig,
      authority,
      treasury,
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });
    expect(initSplit.accounts).toEqual([
      { address: upgradeAuthority, signer: true, writable: false },
      { address: payer, signer: true, writable: true },
      { address: programData, signer: false, writable: false },
      { address: feeConfig, signer: false, writable: true },
      { address: SYSTEM_PROGRAM_ADDRESS_BYTES, signer: false, writable: false },
    ]);

    // Single-wallet UX: payer defaults to upgradeAuthority, which becomes writable
    const initSingle = buildInitFeeConfigInstruction({
      programAddress: program,
      upgradeAuthorityAddress: upgradeAuthority,
      programDataAddress: programData,
      feeConfigAddress: feeConfig,
      authority,
      treasury,
    });
    expect(initSingle.accounts[0]).toEqual({ address: upgradeAuthority, signer: true, writable: true });
    expect(initSingle.accounts[1]).toEqual({ address: upgradeAuthority, signer: true, writable: true });

    // UpdateFeeConfig: exact 2 accounts
    const updateIx = buildUpdateFeeConfigInstruction({
      programAddress: program,
      authorityAddress: authority,
      feeConfigAddress: feeConfig,
      newAuthority: addrBytes(20),
      newTreasury: addrBytes(21),
      templateFeeLamports: 0n,
      grantFeeLamports: 0n,
    });
    expect(updateIx.accounts).toEqual([
      { address: authority, signer: true, writable: false },
      { address: feeConfig, signer: false, writable: true },
    ]);
    expect(updateIx.data[0]).toBe(INSTRUCTION_UPDATE_FEE_CONFIG);

    // Rejects unknown flags, freeze biconditional mismatches, zero/aliased treasury, aliased authority, caps, payer == feeConfig
    expect(() => encodeInitFeeConfig({ flags: 0x02, authority, treasury })).toThrow(/flags/);
    expect(() => encodeInitFeeConfig({ authority: ZERO_32, treasury })).toThrow(/FEE_UPDATE_FLAG_FREEZE_AUTHORITY/);
    expect(() => encodeInitFeeConfig({ freezeAuthority: true, authority, treasury })).toThrow(
      /FEE_UPDATE_FLAG_FREEZE_AUTHORITY/,
    );
    expect(() => encodeInitFeeConfig({ authority, treasury: ZERO_32 })).toThrow(/zero address/);
    expect(() =>
      encodeInitFeeConfig({ authority, treasury, templateFeeLamports: MAX_TEMPLATE_FEE_LAMPORTS + 1n }),
    ).toThrow(/lamports/);
    expect(() =>
      encodeUpdateFeeConfig({
        newAuthority: authority,
        newTreasury: treasury,
        templateFeeLamports: 0n,
        grantFeeLamports: MAX_GRANT_FEE_LAMPORTS + 1n,
      }),
    ).toThrow(/lamports/);
    expect(() =>
      encodeUpdateFeeConfig({
        newAuthority: authority,
        newTreasury: treasury,
        templateFeeLamports: -1n,
        grantFeeLamports: 0n,
      }),
    ).toThrow(/lamports/);
    expect(() =>
      buildInitFeeConfigInstruction({
        programAddress: program,
        upgradeAuthorityAddress: upgradeAuthority,
        payerAddress: feeConfig,
        programDataAddress: programData,
        feeConfigAddress: feeConfig,
        authority,
        treasury,
      }),
    ).toThrow(/payerAddress/);
    expect(() =>
      buildInitFeeConfigInstruction({
        programAddress: program,
        upgradeAuthorityAddress: upgradeAuthority,
        programDataAddress: programData,
        feeConfigAddress: feeConfig,
        authority,
        treasury: feeConfig,
      }),
    ).toThrow(/treasury/);
    expect(() =>
      buildInitFeeConfigInstruction({
        programAddress: program,
        upgradeAuthorityAddress: upgradeAuthority,
        programDataAddress: programData,
        feeConfigAddress: feeConfig,
        authority,
        treasury: program,
      }),
    ).toThrow(/treasury/);
    expect(() =>
      buildUpdateFeeConfigInstruction({
        programAddress: program,
        authorityAddress: authority,
        feeConfigAddress: feeConfig,
        newAuthority: feeConfig,
        newTreasury: treasury,
        templateFeeLamports: 0n,
        grantFeeLamports: 0n,
      }),
    ).toThrow(/authority/);
    expect(() =>
      buildUpdateFeeConfigInstruction({
        programAddress: program,
        authorityAddress: authority,
        feeConfigAddress: feeConfig,
        newAuthority: program,
        newTreasury: treasury,
        templateFeeLamports: 0n,
        grantFeeLamports: 0n,
      }),
    ).toThrow(/authority/);
  });
});

describe('Updated creation builders (CreateTemplate, FinalizeTemplate, CreateGrant)', () => {
  const compiled = minimalCompiledTemplate();
  const program = Uint8Array.from(encoder.encode(BALLISTA_ADDRESS));
  const creator = addrBytes(1);
  const template = addrBytes(2);
  const feeConfig = addrBytes(3);
  const feeTreasury = addrBytes(4);
  const grant = addrBytes(5);
  const delegate = addrBytes(6);

  test('CreateTemplate and FinalizeTemplate share identical 4- or 5-account layouts', () => {
    const createNoFee = buildCreateTemplateInstruction({
      compiled,
      programAddress: program,
      creatorAddress: creator,
      templateAddress: template,
      feeConfigAddress: feeConfig,
      templateId: 1,
    });
    expect(createNoFee.data[0]).toBe(INSTRUCTION_CREATE_TEMPLATE);
    expect(createNoFee.accounts).toEqual([
      { address: creator, signer: true, writable: true },
      { address: template, signer: false, writable: true },
      { address: SYSTEM_PROGRAM_ADDRESS_BYTES, signer: false, writable: false },
      { address: feeConfig, signer: false, writable: false },
    ]);

    const createWithFee = buildCreateTemplateInstruction({
      compiled,
      programAddress: program,
      creatorAddress: creator,
      templateAddress: template,
      feeConfigAddress: feeConfig,
      feeTreasuryAddress: feeTreasury,
      templateId: 1,
    });
    expect(createWithFee.accounts).toEqual([
      ...createNoFee.accounts,
      { address: feeTreasury, signer: false, writable: true },
    ]);

    const finalizeNoFee = buildFinalizeTemplateInstruction({
      programAddress: program,
      creatorAddress: creator,
      templateAddress: template,
      feeConfigAddress: feeConfig,
    });
    expect(finalizeNoFee.data).toEqual(Uint8Array.of(INSTRUCTION_FINALIZE_TEMPLATE));
    expect(finalizeNoFee.accounts).toEqual(createNoFee.accounts);

    const finalizeWithFee = buildFinalizeTemplateInstruction({
      programAddress: program,
      creatorAddress: creator,
      templateAddress: template,
      feeConfigAddress: feeConfig,
      feeTreasuryAddress: feeTreasury,
    });
    expect(finalizeWithFee.accounts).toEqual(createWithFee.accounts);
  });

  test('CreateGrant appends feeConfig at index 5 and optional writable feeTreasury at index 6', () => {
    const grantNoFee = buildCreateGrantInstruction({
      programAddress: program,
      ownerAddress: creator,
      templateAddress: template,
      grantAddress: grant,
      feeConfigAddress: feeConfig,
      salt: 0,
      grantId: 0,
      delegate,
    });
    expect(grantNoFee.data[0]).toBe(INSTRUCTION_CREATE_GRANT);
    expect(grantNoFee.accounts).toHaveLength(6);
    expect(grantNoFee.accounts[4]).toEqual({ address: SYSTEM_PROGRAM_ADDRESS_BYTES, signer: false, writable: false });
    expect(grantNoFee.accounts[5]).toEqual({ address: feeConfig, signer: false, writable: false });

    const grantWithFee = buildCreateGrantInstruction({
      programAddress: program,
      ownerAddress: creator,
      templateAddress: template,
      grantAddress: grant,
      feeConfigAddress: feeConfig,
      feeTreasuryAddress: feeTreasury,
      salt: 0,
      grantId: 0,
      delegate,
    });
    expect(grantWithFee.accounts).toHaveLength(7);
    expect(grantWithFee.accounts[6]).toEqual({ address: feeTreasury, signer: false, writable: true });
  });
});

describe('Kit PDA helpers, fetchFeeConfigAccount, builders, and exact upload-plan thresholds', () => {
  test('derives canonical FeeConfig and ProgramData PDAs and aliases', async () => {
    expect(getFeeConfigAddress).toBe(findFeeConfigAddress);
    expect(getProgramDataAddress).toBe(findProgramDataAddress);

    const [feeConfigAddr, feeBump] = await findFeeConfigAddress();
    const [expectedFeeConfig, expectedFeeBump] = await getProgramDerivedAddress({
      programAddress: BALLISTA_ADDRESS,
      seeds: [FEE_CONFIG_SEED],
    });
    expect(feeConfigAddr).toBe(expectedFeeConfig);
    expect(feeBump).toBe(expectedFeeBump);

    const [programDataAddr, pdBump] = await findProgramDataAddress();
    const [expectedPd, expectedPdBump] = await getProgramDerivedAddress({
      programAddress: BPF_LOADER_UPGRADEABLE_ADDRESS,
      seeds: [encoder.encode(BALLISTA_ADDRESS)],
    });
    expect(programDataAddr).toBe(expectedPd);
    expect(pdBump).toBe(expectedPdBump);
  });

  test('fetchFeeConfigAccount decodes initialized accounts and returns null for absent or dusted uninitialized PDAs', async () => {
    const [feeConfigAddr] = await findFeeConfigAddress();
    const customAddr = kitAddr(99);
    const authority = kitAddr(1);
    const treasury = kitAddr(2);
    const raw = buildMockFeeConfigBytes({
      authority: addrBytes(1),
      treasury: addrBytes(2),
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });

    const rpc = {
      getAccountInfo: (requested: Address) => ({
        send: async () => {
          if (requested === feeConfigAddr) {
            return { value: { data: [base64(raw), 'base64'] as const, lamports: 1_500_000n, owner: BALLISTA_ADDRESS } };
          }
          if (requested === customAddr) {
            return {
              value: { data: new Uint8Array(0), lamports: 1n, owner: SYSTEM_PROGRAM_ADDRESS },
            };
          }
          return { value: null };
        },
      }),
    };

    const fetched = await fetchFeeConfigAccount(rpc);
    expect(fetched).toMatchObject({
      address: feeConfigAddr,
      authorityAddress: authority,
      treasuryAddress: treasury,
      frozen: false,
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
      lamports: 1_500_000n,
    });
    // Dusted 0-byte System-owned PDA is uninitialized -> null.
    expect(await fetchFeeConfigAccount(rpc, customAddr)).toBeNull();
    // Absent PDA -> null.
    expect(await fetchFeeConfigAccount(rpc, kitAddr(100))).toBeNull();
  });

  test('Kit InitFeeConfig, UpdateFeeConfig, CreateTemplate, FinalizeTemplate, and CreateGrant match raw layouts', async () => {
    const upgradeAuthority = kitAddr(10);
    const upgradeAuthoritySigner = createNoopSigner(upgradeAuthority);
    const payer = kitAddr(11);
    const payerSigner = createNoopSigner(payer);
    const authority = kitAddr(12);
    const authoritySigner = createNoopSigner(authority);
    const treasury = kitAddr(13);
    const [feeConfigAddr] = await findFeeConfigAddress();
    const [programDataAddr] = await findProgramDataAddress();

    const initIx = await buildKitInitFeeConfigInstruction({
      upgradeAuthority,
      upgradeAuthoritySigner,
      payer,
      payerSigner,
      authority,
      treasury,
      templateFeeLamports: 10_000_000n,
      grantFeeLamports: 2_000_000n,
    });
    expect(initIx.data).toHaveLength(82);
    expect(initIx.data?.[0]).toBe(INSTRUCTION_INIT_FEE_CONFIG);
    expect(initIx.accounts).toEqual([
      { address: upgradeAuthority, role: AccountRole.READONLY_SIGNER, signer: upgradeAuthoritySigner },
      { address: payer, role: AccountRole.WRITABLE_SIGNER, signer: payerSigner },
      { address: programDataAddr, role: AccountRole.READONLY },
      { address: feeConfigAddr, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ]);

    const updateIx = await buildKitUpdateFeeConfigInstruction({
      authority,
      authoritySigner,
      freezeAuthority: true,
      newTreasury: treasury,
      templateFeeLamports: 5_000_000n,
      grantFeeLamports: 1_000_000n,
    });
    expect(updateIx.data).toHaveLength(82);
    expect(updateIx.data?.[0]).toBe(INSTRUCTION_UPDATE_FEE_CONFIG);
    expect(updateIx.data?.[1]).toBe(FEE_UPDATE_FLAG_FREEZE_AUTHORITY);
    expect(updateIx.accounts).toEqual([
      { address: authority, role: AccountRole.READONLY_SIGNER, signer: authoritySigner },
      { address: feeConfigAddr, role: AccountRole.WRITABLE },
    ]);

    const creator = kitAddr(14);
    const [templateAddr] = await getTemplateAddress(creator, 7);
    const createTpl = await buildKitCreateTemplateInstruction({
      compiled: minimalCompiledTemplate(),
      creator,
      templateId: 7,
      feeTreasury: treasury,
    });
    expect(createTpl.accounts).toEqual([
      { address: creator, role: AccountRole.WRITABLE_SIGNER },
      { address: templateAddr, role: AccountRole.WRITABLE },
      { address: SYSTEM_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: feeConfigAddr, role: AccountRole.READONLY },
      { address: treasury, role: AccountRole.WRITABLE },
    ]);

    const finalizeTpl = await buildKitFinalizeTemplateInstruction({
      creator,
      templateId: 7,
      feeTreasury: treasury,
    });
    expect(finalizeTpl.accounts).toEqual(createTpl.accounts);

    const createGrant = await buildKitCreateGrantInstruction({
      owner: creator,
      templateAddress: templateAddr,
      salt: 0,
      grantId: 0,
      publicDelegate: true,
      feeTreasury: treasury,
    });
    expect(createGrant.accounts).toHaveLength(7);
    expect(createGrant.accounts?.[5]).toEqual({ address: feeConfigAddr, role: AccountRole.READONLY });
    expect(createGrant.accounts?.[6]).toEqual({ address: treasury, role: AccountRole.WRITABLE });
  });

  test('enforces exact legacy (926 B / 893 B) and v0 (924 B / 891 B) upload thresholds and FinalizeTemplate sizes', async () => {
    const creator = kitAddr(30);
    const treasury = kitAddr(31);
    const [feeConfigAddr] = await findFeeConfigAddress();

    // Legacy without treasury: 926 B fits (1_232 B), 927 B chunks (1_233 B > 1_232 B); FinalizeTemplate = 270 B.
    const legacyNoFee926 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(926),
      creator,
      templateId: 1,
      transactionMessage: baseTxMessage('legacy', creator),
    });
    expect(legacyNoFee926.mode).toBe('oneShot');
    expect(compiledTxByteLength('legacy', creator, legacyNoFee926.instructions[0]!.instruction)).toBe(1_232);

    const legacyNoFee927 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(927),
      creator,
      templateId: 1,
      transactionMessage: baseTxMessage('legacy', creator),
    });
    expect(legacyNoFee927.mode).toBe('chunked');
    for (const { instruction } of legacyNoFee927.instructions) {
      expect(compiledTxByteLength('legacy', creator, instruction)).toBeLessThanOrEqual(1_232);
    }
    const finalizeNoFee = legacyNoFee927.instructions.at(-1)!;
    expect(finalizeNoFee.kind).toBe('finalize');
    expect(compiledTxByteLength('legacy', creator, finalizeNoFee.instruction)).toBe(270);
    expect(finalizeNoFee.instruction.accounts).toHaveLength(4);
    expect(finalizeNoFee.instruction.accounts?.[2]).toEqual({
      address: SYSTEM_PROGRAM_ADDRESS,
      role: AccountRole.READONLY,
    });
    expect(finalizeNoFee.instruction.accounts?.[3]).toEqual({
      address: feeConfigAddr,
      role: AccountRole.READONLY,
    });

    // Legacy with treasury: 893 B fits (1_232 B), 894 B chunks; FinalizeTemplate = 303 B.
    const legacyFee893 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(893),
      creator,
      templateId: 2,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage('legacy', creator),
    });
    expect(legacyFee893.mode).toBe('oneShot');
    expect(compiledTxByteLength('legacy', creator, legacyFee893.instructions[0]!.instruction)).toBe(1_232);

    const legacyFee894 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(894),
      creator,
      templateId: 2,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage('legacy', creator),
    });
    expect(legacyFee894.mode).toBe('chunked');
    for (const { instruction } of legacyFee894.instructions) {
      expect(compiledTxByteLength('legacy', creator, instruction)).toBeLessThanOrEqual(1_232);
    }
    const finalizeWithFee = legacyFee894.instructions.at(-1)!;
    expect(finalizeWithFee.kind).toBe('finalize');
    expect(compiledTxByteLength('legacy', creator, finalizeWithFee.instruction)).toBe(303);
    expect(finalizeWithFee.instruction.accounts).toHaveLength(5);
    expect(finalizeWithFee.instruction.accounts?.[4]).toEqual({
      address: treasury,
      role: AccountRole.WRITABLE,
    });

    // v0 without treasury: 924 B fits (1_232 B), 925 B chunks.
    const v0NoFee924 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(924),
      creator,
      templateId: 3,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(v0NoFee924.mode).toBe('oneShot');
    expect(compiledTxByteLength(0, creator, v0NoFee924.instructions[0]!.instruction)).toBe(1_232);

    const v0NoFee925 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(925),
      creator,
      templateId: 3,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(v0NoFee925.mode).toBe('chunked');
    for (const { instruction } of v0NoFee925.instructions) {
      expect(compiledTxByteLength(0, creator, instruction)).toBeLessThanOrEqual(1_232);
    }

    // v0 with treasury: 891 B fits (1_232 B), 892 B chunks.
    const v0Fee891 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(891),
      creator,
      templateId: 4,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(v0Fee891.mode).toBe('oneShot');
    expect(compiledTxByteLength(0, creator, v0Fee891.instructions[0]!.instruction)).toBe(1_232);

    const v0Fee892 = await buildKitTemplateUploadPlan({
      compiled: syntheticCompiledWithPayloadLength(892),
      creator,
      templateId: 4,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(v0Fee892.mode).toBe('chunked');
    for (const { instruction } of v0Fee892.instructions) {
      expect(compiledTxByteLength(0, creator, instruction)).toBeLessThanOrEqual(1_232);
    }

    // Real 920 B jupiterOracleCheckedSwap: oneShot without treasury on v0, auto-chunks WITH treasury.
    const jup = compileTemplate(jupiterOracleCheckedSwap);
    expect(jup.bytes.length).toBeLessThanOrEqual(924);
    const jupNoFee = await buildKitTemplateUploadPlan({
      compiled: jup,
      creator,
      templateId: 5,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(jupNoFee.mode).toBe('oneShot');
    expect(compiledTxByteLength(0, creator, jupNoFee.instructions[0]!.instruction)).toBeLessThanOrEqual(1_232);

    const jupWithFee = await buildKitTemplateUploadPlan({
      compiled: jup,
      creator,
      templateId: 5,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage(0, creator),
    });
    expect(jupWithFee.mode).toBe('chunked');
    for (const { instruction } of jupWithFee.instructions) {
      expect(compiledTxByteLength(0, creator, instruction)).toBeLessThanOrEqual(1_232);
    }
    expect(jupWithFee.instructions.at(-1)?.instruction.accounts?.[4]).toEqual({
      address: treasury,
      role: AccountRole.WRITABLE,
    });

    // Resume upload plan forwards feeConfig + feeTreasury onto FinalizeTemplate.
    const writtenLength = 100;
    const partial = new Uint8Array(jup.bytes.length);
    partial.set(jup.bytes.subarray(0, writtenLength));
    const resumed = await buildKitResumeTemplateUploadPlan({
      compiled: jup,
      account: {
        version: TEMPLATE_ACCOUNT_VERSION,
        state: TEMPLATE_STATE_UPLOADING,
        bump: 255,
        flags: 0,
        immutable: false,
        creator: addrBytes(30),
        templateId: 6,
        payloadLength: jup.bytes.length,
        writtenLength,
        payloadHash: jup.hash,
        manifest: {
          capFlags: 0,
          worstCaseVmCu: 0,
          maxExpandedCpis: 0,
          maxCpiAccounts: 0,
          maxSignerSlots: 0,
          maxWritableSlots: 0,
          pinnedCalleeCount: 0,
          maxCpiDataLen: 0,
          calleeSetHash: ZERO_32,
        },
        payload: partial,
      },
      creator,
      templateId: 6,
      feeTreasury: treasury,
      transactionMessage: baseTxMessage(0, creator),
    });
    const resumedFinalize = resumed.instructions.at(-1)!;
    expect(resumedFinalize.kind).toBe('finalize');
    expect(resumedFinalize.instruction.accounts).toHaveLength(5);
    expect(resumedFinalize.instruction.accounts?.[2]?.address).toBe(SYSTEM_PROGRAM_ADDRESS);
    expect(resumedFinalize.instruction.accounts?.[3]?.address).toBe(feeConfigAddr);
    expect(resumedFinalize.instruction.accounts?.[4]).toEqual({ address: treasury, role: AccountRole.WRITABLE });
    for (const { instruction } of resumed.instructions) {
      expect(compiledTxByteLength(0, creator, instruction)).toBeLessThanOrEqual(1_232);
    }

    expect(BALLISTA_PROGRAM_ADDRESS).toBe(String(BALLISTA_ADDRESS));
  });
});
