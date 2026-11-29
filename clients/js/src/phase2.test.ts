import {
  AccountRole,
  address,
  createNoopSigner,
  getAddressDecoder,
  getAddressEncoder,
} from '@solana/kit';
import { describe, expect, test } from 'vitest';

import {
  AI_AGENT_GRANT_STATE_LENGTH,
  aiAgentPaymentVault,
  compiledAiAgentPaymentVault,
  encodeAiAgentBoundParams,
} from '../examples/ai-agent-payment-vault.js';
import {
  compiledDeferredSquadsSwap,
  deferredSquadsSwap,
  encodeDeferredSquadsSwapBoundParams,
} from '../examples/deferred-squads-swap.js';
import {
  compiledPythStopLossIntent,
  encodePythStopLossBoundParams,
  pythStopLossIntent,
} from '../examples/pyth-stop-loss-intent.js';
import { encodeBase58 } from './base58.js';
import {
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  BALLISTA_PROGRAM_ADDRESS,
  CAP_VAULT_ELIGIBLE_REQUIREMENTS,
  EMPTY_BOUND_PARAMS_HASH,
  GRANT_ACCOUNT_DISCRIMINATOR,
  GRANT_ACCOUNT_HEADER_LENGTH,
  GRANT_ACCOUNT_VERSION,
  GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST,
  GRANT_FLAG_PUBLIC_DELEGATE,
  GRANT_FLAG_REVOKED,
  INSTRUCTION_CLOSE_GRANT,
  INSTRUCTION_CREATE_GRANT,
  INSTRUCTION_REVOKE_GRANT,
  INSTRUCTION_RUN_AS_GRANT,
  INSTRUCTION_VAULT_OWNER_INVOKE,
  MAX_BOUND_PARAMS_BYTES,
  MAX_GRANT_STATE_LENGTH,
  RUN_EVENT_LENGTH,
  RUN_EVENT_ORIGIN_GRANT,
  RUN_FLAG_HAS_TRAILER,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS,
  account,
  buildCloseGrantInstruction,
  buildCreateGrantInstruction,
  buildRevokeGrantInstruction,
  buildRunAsGrantInstruction,
  buildVaultOwnerInvokeInstruction,
  capabilityFlag,
  checkStrictVaultGate,
  compileTemplate,
  computeCapabilityManifest,
  computeDutchBounty,
  data,
  decodeBallistaError,
  decodeBallistaProgramData,
  decodeEmitEvent,
  decodeGrantAccount,
  decodeMissingVaultCapabilities,
  decodeRunEvent,
  defineModule,
  defineTemplate,
  disassembleTemplate,
  encodeBoundParams,
  explainRunError,
  expression,
  formatCapabilityFlags,
  grantDailyLimit,
  hashBoundParams,
  helpers,
  inlineModule,
  instructionWordLen,
  isVaultEligible,
  missingVaultEligibilityCaps,
  opcode,
  packB4,
  parseProgram,
  parseProgramData,
  postConditions,
  step,
  vaultSystemTransfer,
} from './index.js';
import {
  BALLISTA_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  buildKitCloseGrantInstruction,
  buildKitCreateGrantInstruction,
  buildKitRevokeGrantInstruction,
  buildKitRunAsGrantInstruction,
  buildKitVaultOwnerInvokeInstruction,
  fetchGrantAccount,
  findFeeConfigAddress,
  findGrantAddress,
  findPolicyVaultAddress,
} from './kit.js';

const addr = (byte: number) => new Uint8Array(32).fill(byte);
const decoder = getAddressDecoder();
const encoder = getAddressEncoder();
const kitAddr = (byte: number) => decoder.decode(addr(byte));
const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64');

function buildMockGrantBytes(overrides: {
  disc?: number;
  version?: number;
  bump?: number;
  vaultBump?: number;
  flags?: number;
  stateLen?: number;
  salt?: number;
  grantId?: number;
  reservedByte?: number;
  owner?: Uint8Array;
  policyTemplate?: Uint8Array;
  templatePayloadHash?: Uint8Array;
  delegate?: Uint8Array;
  boundParamsHash?: Uint8Array;
  maxRuns?: number;
  runsUsed?: number;
  expiryTs?: bigint;
  readySlot?: bigint;
  state?: Uint8Array;
  extraTrailingBytes?: number;
} = {}): Uint8Array {
  const state = overrides.state ?? new Uint8Array(overrides.stateLen ?? 0);
  const stateLen = overrides.stateLen ?? state.length;
  const totalLen = GRANT_ACCOUNT_HEADER_LENGTH + state.length + (overrides.extraTrailingBytes ?? 0);
  const buf = new Uint8Array(totalLen);
  const view = new DataView(buf.buffer);
  buf[0] = overrides.disc ?? GRANT_ACCOUNT_DISCRIMINATOR;
  buf[1] = overrides.version ?? GRANT_ACCOUNT_VERSION;
  buf[2] = overrides.bump ?? 254;
  buf[3] = overrides.vaultBump ?? 253;
  buf[4] = overrides.flags ?? 0;
  buf[5] = stateLen;
  view.setUint16(6, overrides.salt ?? 7, true);
  view.setUint16(8, overrides.grantId ?? 42, true);
  if (overrides.reservedByte !== undefined) buf[10] = overrides.reservedByte;
  buf.set(overrides.owner ?? addr(1), 16);
  buf.set(overrides.policyTemplate ?? addr(2), 48);
  buf.set(overrides.templatePayloadHash ?? addr(3), 80);
  buf.set(overrides.delegate ?? addr(4), 112);
  buf.set(overrides.boundParamsHash ?? EMPTY_BOUND_PARAMS_HASH, 144);
  view.setUint32(176, overrides.maxRuns ?? 10, true);
  view.setUint32(180, overrides.runsUsed ?? 2, true);
  view.setBigInt64(184, overrides.expiryTs ?? 1_800_000_000n, true);
  view.setBigUint64(192, overrides.readySlot ?? 100_000n, true);
  buf.set(state, GRANT_ACCOUNT_HEADER_LENGTH);
  return buf;
}

describe('Phase 2: GrantAccountHeader parser, bound params, and Dutch bounty math', () => {
  test('parses valid 200B and 328B GrantAccount buffers and enforces all strict invariants', () => {
    const state = new Uint8Array(16);
    new DataView(state.buffer).setBigInt64(0, 1_700_000_000n, true);
    new DataView(state.buffer).setBigUint64(8, 500_000n, true);

    const decoded = decodeGrantAccount(buildMockGrantBytes({ state }));
    expect(decoded).toMatchObject({
      version: 1,
      bump: 254,
      vaultBump: 253,
      flags: 0,
      autoCloseOnExhaust: false,
      publicDelegate: false,
      revoked: false,
      stateLength: 16,
      salt: 7,
      grantId: 42,
      maxRuns: 10,
      runsUsed: 2,
      expiryTs: 1_800_000_000n,
      readySlot: 100_000n,
    });
    expect(decoded.owner).toEqual(addr(1));
    expect(decoded.policyTemplate).toEqual(addr(2));
    expect(decoded.templatePayloadHash).toEqual(addr(3));
    expect(decoded.delegate).toEqual(addr(4));
    expect(decoded.boundParamsHash).toEqual(EMPTY_BOUND_PARAMS_HASH);
    expect(decoded.state).toEqual(state);

    // Public delegate + autoClose + max 128B state + revoked.
    const maxState = new Uint8Array(MAX_GRANT_STATE_LENGTH).fill(0x5a);
    const pubGrant = decodeGrantAccount(
      buildMockGrantBytes({
        flags: GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST | GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_REVOKED,
        delegate: new Uint8Array(32),
        maxRuns: 1,
        runsUsed: 1,
        state: maxState,
      }),
    );
    expect(pubGrant.autoCloseOnExhaust).toBe(true);
    expect(pubGrant.publicDelegate).toBe(true);
    expect(pubGrant.revoked).toBe(true);
    expect(pubGrant.stateLength).toBe(128);

    // Rejects every malformed / invariant-violating GrantAccount.
    expect(() => decodeGrantAccount(new Uint8Array(199))).toThrow(/truncated/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ disc: 1 }))).toThrow(/discriminator/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ version: 2 }))).toThrow(/version/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ flags: 0x08 }))).toThrow(/flags/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ stateLen: 129, state: new Uint8Array(129) }))).toThrow(/exceeds maximum/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ extraTrailingBytes: 1 }))).toThrow(/does not match/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ reservedByte: 1 }))).toThrow(/reserved/);
    expect(() => decodeGrantAccount(buildMockGrantBytes({ expiryTs: -1n }))).toThrow(/negative/);
    expect(() =>
      decodeGrantAccount(buildMockGrantBytes({ flags: GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, maxRuns: 0, runsUsed: 0 })),
    ).toThrow(/AUTO_CLOSE_ON_EXHAUST/);
    expect(() =>
      decodeGrantAccount(buildMockGrantBytes({ flags: GRANT_FLAG_PUBLIC_DELEGATE, delegate: addr(9) })),
    ).toThrow(/PUBLIC_DELEGATE/);
    expect(() =>
      decodeGrantAccount(buildMockGrantBytes({ flags: 0, delegate: new Uint8Array(32) })),
    ).toThrow(/PUBLIC_DELEGATE/);
    expect(() =>
      decodeGrantAccount(buildMockGrantBytes({ maxRuns: 2, runsUsed: 3 })),
    ).toThrow(/exceeds maxRuns/);
  });

  test('encodes and hashes bound params matching SHA-256 and EMPTY_BOUND_PARAMS_HASH', () => {
    expect(hashBoundParams(new Uint8Array(0))).toEqual(EMPTY_BOUND_PARAMS_HASH);
    expect(encodeBoundParams([])).toEqual(new Uint8Array(0));

    const encoded = encodeBoundParams([
      { type: 'bool', value: true },
      { type: 'u8', value: 0xfe },
      { type: 'u16', value: 0x1234 },
      { type: 'u32', value: 0xdead_beef },
      { type: 'i32', value: -42 },
      { type: 'u64', value: 1_000_000_000n },
      { type: 'i64', value: -86_400n },
      { type: 'u128', value: (1n << 96n) + 7n },
      { type: 'i128', value: -(1n << 90n) },
      { type: 'pubkey', value: addr(0xab) },
      { type: 'bytes', value: Uint8Array.of(1, 2, 3, 4) },
    ]);
    expect(encoded.length).toBe(1 + 1 + 2 + 4 + 4 + 8 + 8 + 16 + 16 + 32 + 4);
    expect(hashBoundParams(encoded)).toHaveLength(32);
    expect(hashBoundParams(encoded)).not.toEqual(EMPTY_BOUND_PARAMS_HASH);
    expect(helpers.encodeBoundParams).toBe(encodeBoundParams);
    expect(helpers.hashBoundParams).toBe(hashBoundParams);

    expect(() => encodeBoundParams([{ type: 'bytes', value: new Uint8Array(MAX_BOUND_PARAMS_BYTES + 1) }])).toThrow(
      /exceed maximum/,
    );
    expect(() => hashBoundParams(new Uint8Array(MAX_BOUND_PARAMS_BYTES + 1))).toThrow(/exceed maximum/);
  });

  test('computeDutchBounty is exact, bounded, and monotonic across all edge cases', () => {
    expect(computeDutchBounty(200n, 100n, 10n, 50n, 20n)).toBeUndefined();
    expect(computeDutchBounty(100n, 500n, 10n, 0n, 0n)).toBe(500n);
    expect(computeDutchBounty(100n, 500n, 100n, 400n, 50n)).toBe(100n);
    expect(computeDutchBounty(100n, 500n, 100n, 400n, 100n)).toBe(100n);
    expect(computeDutchBounty(100n, 500n, 100n, 400n, 200n)).toBe(200n);
    expect(computeDutchBounty(100n, 500n, 100n, 400n, 500n)).toBe(500n);
    expect(computeDutchBounty(100n, 500n, 100n, 400n, 999n)).toBe(500n);
    // High-bit 64-bit precision (no overflow when max - min is large).
    const big = (1n << 62n) + 123n;
    expect(computeDutchBounty(0n, big, 10n, 2n, 11n)).toBe(big / 2n);
  });
});

describe('Phase 2: ISA compilation, Strict Vault Gate, clock-taint laundering, and disassembly', () => {
  test('compiles all opcodes 38..=42, META_GRANT_* 8..=14, and ACCOUNT_VAULT_SIGNER with exact disassembly', () => {
    const tpl = defineTemplate({
      inputs: { dynOff: { type: 'u64' }, dynLen: { type: 'u64' }, readySlot: { type: 'u64' } },
      accounts: {
        systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        vault: { vaultSigner: true, writable: true },
        recipient: { writable: true },
      },
      steps: [
        step.let('gOwner', expression.grantOwner()),
        step.let('gDelegate', expression.grantDelegate()),
        step.let('gCaller', expression.grantCaller()),
        step.let('gReady', expression.grantReadySlot()),
        step.let('gExpiry', expression.grantExpiryTs()),
        step.let('gRuns', expression.grantRunsUsed()),
        step.let('gMax', expression.grantMaxRuns()),
        step.require(expression.notEqual(expression.variable('gOwner'), expression.variable('gDelegate'))),
        step.require(expression.notEqual(expression.variable('gCaller'), expression.pubkey(new Uint8Array(32)))),
        step.require(expression.lessThanOrEqual(expression.variable('gRuns'), expression.variable('gMax'))),
        step.require(expression.greaterThanOrEqual(expression.variable('gExpiry'), expression.i64(0))),
        step.require(expression.greaterThanOrEqual(expression.variable('gReady'), expression.u64(0))),
        step.let('bpU64', expression.readBoundParam(0, 'u64')),
        step.let('bpDyn', expression.readBoundParam(expression.input('dynOff'), 'u32')),
        step.let('bpBytesStatic', expression.readBoundParam(8, 'bytes', 16)),
        step.let('bpBytesDyn', expression.readBoundParamBytes(expression.input('dynOff'), expression.input('dynLen'))),
        step.require(expression.greaterThan(expression.bytesLength(expression.variable('bpBytesStatic')), expression.u64(0))),
        step.require(expression.greaterThan(expression.bytesLength(expression.variable('bpBytesDyn')), expression.u64(0))),
        step.let('gsPrev', expression.readGrantState(0, 'u64')),
        step.writeGrantState(0, 'u64', expression.add(expression.variable('gsPrev'), expression.variable('bpU64'))),
        step.writeGrantState({ offset: 8, type: 'u32', value: expression.variable('bpDyn') }),
        step.let(
          'bountyGrant',
          expression.dutchBounty({ min: expression.u64(100), max: expression.u64(1000), duration: expression.u64(50) }),
        ),
        step.let(
          'bountyExplicit',
          expression.dutchBounty(
            expression.u64(100),
            expression.u64(1000),
            expression.u64(50),
            expression.input('readySlot'),
          ),
        ),
        vaultSystemTransfer({
          systemProgram: account.fixed('systemProgram'),
          from: account.fixed('vault'),
          to: account.fixed('recipient'),
          lamports: expression.min(expression.variable('bountyGrant'), expression.variable('bountyExplicit')),
          when: expression.greaterThan(expression.variable('bpU64'), expression.u64(0)),
        }),
      ],
    });

    const compiled = compileTemplate(tpl, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
    const parsed = parseProgram(compiled.bytes);
    expect(parsed.accounts[1]!.flags).toBe(ACCOUNT_VAULT_SIGNER | ACCOUNT_WRITABLE);
    expect(instructionWordLen(packB4(opcode.invokeVaultSigned, 0, 0xff, 0))).toBe(1);
    expect(instructionWordLen(packB4(opcode.readBoundParam, 5, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(opcode.readGrantState, 5, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(opcode.writeGrantState, 5, 0, 0))).toBe(2);
    expect(instructionWordLen(packB4(opcode.dutchBounty, 0, 0, 0))).toBe(2);

    // Manifest bits + Strict Vault Gate pass when immutable.
    expect(isVaultEligible(compiled.manifest.capFlags)).toBe(true);
    expect(checkStrictVaultGate(compiled.manifest.capFlags)).toEqual({ ok: true });
    expect(compiled.manifest.capFlags & capabilityFlag.usesVaultSigning).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.usesGrantState).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.usesDutchBounty).not.toBe(0);
    expect(compiled.manifest.capFlags & capabilityFlag.noClockBranch).not.toBe(0);
    expect(compiled.manifest.maxSignerSlots).toBe(0); // Vault PDA is not an external tx signer!
    expect(formatCapabilityFlags(compiled.manifest.capFlags)).toEqual(
      expect.arrayContaining([
        'CAP_VAULT_ELIGIBLE',
        'CAP_USES_VAULT_SIGNING',
        'CAP_USES_GRANT_STATE',
        'CAP_USES_DUTCH_BOUNTY',
      ]),
    );

    // Without TEMPLATE_FLAG_IMMUTABLE, Strict Vault Gate reports missing CAP_IMMUTABLE.
    const mutableManifest = computeCapabilityManifest(parsed, { templateFlags: 0 });
    expect(isVaultEligible(mutableManifest.capFlags)).toBe(false);
    expect(checkStrictVaultGate(mutableManifest.capFlags)).toEqual({
      ok: false,
      missingMask: capabilityFlag.immutable,
    });

    // Disassembly format matches Rust `disassemble.rs` & spec §4.7.
    const disasm = disassembleTemplate(compiled.bytes, compiled.manifest);
    expect(disasm).toContain('flags=VS|W');
    expect(disasm).toContain('GRANT_OWNER k');
    expect(disasm).toContain('GRANT_DELEGATE k');
    expect(disasm).toContain('GRANT_CALLER k');
    expect(disasm).toContain('GRANT_READY_SLOT w');
    expect(disasm).toContain('GRANT_EXPIRY_TS w');
    expect(disasm).toContain('GRANT_RUNS_USED w');
    expect(disasm).toContain('GRANT_MAX_RUNS w');
    expect(disasm).toContain('READ_BOUND_PARAM_U64 w');
    expect(disasm).toContain('READ_BOUND_PARAM_U32 w');
    expect(disasm).toContain('READ_BOUND_PARAM_BYTES b');
    expect(disasm).toContain('READ_GRANT_STATE_U64 w');
    expect(disasm).toContain('WRITE_GRANT_STATE_U64 off=0, w');
    expect(disasm).toContain('WRITE_GRANT_STATE_U32 off=8, w');
    expect(disasm).toContain('ready=grant');
    expect(disasm).toMatch(/DUTCH_BOUNTY w\d+, min=w\d+, max=w\d+, dur=w\d+, ready=w\d+/);
    expect(disasm).toMatch(/INVOKE_VAULT_SIGNED cpi0, when=w\d+/);
    expect(disasm).toContain('a1(VS|W)');
  });

  test('detects clock-taint laundering through grant.state (straight-line, if/else, and loops)', () => {
    const laundered = compileTemplate(
      defineTemplate({
        accounts: {
          systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
          vault: { vaultSigner: true, writable: true },
          recipient: { writable: true },
        },
        steps: [
          step.writeGrantState(0, 'i64', expression.clockUnixTimestamp()),
          step.let('laundered', expression.readGrantState(0, 'i64')),
          step.if(expression.greaterThan(expression.variable('laundered'), expression.i64(0)), [
            vaultSystemTransfer({
              systemProgram: account.fixed('systemProgram'),
              from: account.fixed('vault'),
              to: account.fixed('recipient'),
              lamports: expression.u64(1),
            }),
          ]),
        ],
      }),
      { templateFlags: TEMPLATE_FLAG_IMMUTABLE },
    );
    expect(laundered.manifest.capFlags & capabilityFlag.noClockBranch).toBe(0);
    expect(isVaultEligible(laundered.manifest.capFlags)).toBe(false);
    expect(checkStrictVaultGate(laundered.manifest.capFlags)).toEqual({
      ok: false,
      missingMask: capabilityFlag.noClockBranch,
    });

    // Loop fixpoint: pass 1 writes clock-tainted state after read, pass 2 taints the read!
    const loopLaundered = compileTemplate(
      defineTemplate({
        accounts: {},
        steps: [
          step.repeat(
            expression.u64(2),
            [
              step.let('v', expression.readGrantState(0, 'i64')),
              step.breakIf(expression.greaterThan(expression.variable('v'), expression.i64(0))),
              step.writeGrantState(0, 'i64', expression.clockUnixTimestamp()),
            ],
            { max: 2 },
          ),
        ],
      }),
      { templateFlags: TEMPLATE_FLAG_IMMUTABLE },
    );
    expect(loopLaundered.manifest.capFlags & capabilityFlag.noClockBranch).toBe(0);
    expect(checkStrictVaultGate(loopLaundered.manifest.capFlags)).toEqual({
      ok: false,
      missingMask: capabilityFlag.noClockBranch,
    });

    // Branching on OP_DUTCH_BOUNTY also clears CAP_NO_CLOCK_BRANCH.
    const bountyBranch = compileTemplate(
      defineTemplate({
        inputs: { ready: { type: 'u64' } },
        accounts: {},
        steps: [
          step.let(
            'b',
            expression.dutchBounty(expression.u64(1), expression.u64(10), expression.u64(5), expression.input('ready')),
          ),
          step.if(expression.greaterThan(expression.variable('b'), expression.u64(5)), [
            step.require(expression.bool(true)),
          ]),
        ],
      }),
      { templateFlags: TEMPLATE_FLAG_IMMUTABLE },
    );
    expect(bountyBranch.manifest.capFlags & capabilityFlag.usesDutchBounty).not.toBe(0);
    expect(bountyBranch.manifest.capFlags & capabilityFlag.usesGrantState).toBe(0); // explicit readySlot!
    expect(bountyBranch.manifest.capFlags & capabilityFlag.noClockBranch).toBe(0);
    expect(missingVaultEligibilityCaps(bountyBranch.manifest.capFlags)).toBe(capabilityFlag.noClockBranch);
  });

  test('enforces static compiler rules for vaultSigner, invokeVaultSigned, and grant bounds', () => {
    // vaultSigner mutually exclusive with signer and executable, forbidden in batch rows.
    expect(() =>
      defineTemplate({
        accounts: { v: { vaultSigner: true, signer: true } },
        steps: [step.require(expression.bool(true))],
      }),
    ).toThrow(/mutually exclusive/);
    expect(() =>
      defineTemplate({
        accounts: { v: { vaultSigner: true, executable: true } },
        steps: [step.require(expression.bool(true))],
      }),
    ).toThrow(/mutually exclusive/);
    expect(() =>
      defineTemplate({
        accounts: {},
        batch: { maxIterations: 2, row: { v: { vaultSigner: true } } },
        steps: [step.forEach([step.require(expression.bool(true))])],
      }),
    ).toThrow(/fixed accounts/);

    // OP_INVOKE forbids vaultSigner CPI accounts; OP_INVOKE_VAULT_SIGNED requires >= 1 vaultSigner.
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {
            systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
            vault: { vaultSigner: true, writable: true },
            dest: { writable: true },
          },
          steps: [
            step.invoke({
              program: account.fixed('systemProgram'),
              accounts: [
                { account: account.fixed('vault'), vaultSigner: true, writable: true },
                { account: account.fixed('dest'), writable: true },
              ],
              data: [data.literal(Uint8Array.of(2, 0, 0, 0)), data.encode('u64', expression.u64(1))],
            }),
          ],
        }),
      ),
    ).toThrow(/invokeVaultSigned/);

    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {
            systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
            source: { signer: true, writable: true },
            dest: { writable: true },
          },
          steps: [
            step.invokeVaultSigned({
              program: account.fixed('systemProgram'),
              accounts: [
                { account: account.fixed('source'), signer: true, writable: true },
                { account: account.fixed('dest'), writable: true },
              ],
              data: [data.literal(Uint8Array.of(2, 0, 0, 0)), data.encode('u64', expression.u64(1))],
            }),
          ],
        }),
      ),
    ).toThrow(/at least one account with vaultSigner/);

    // Out-of-bounds grant state & bound params rejected at compile time.
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {},
          steps: [step.require(expression.equal(expression.readGrantState(124, 'u64'), expression.u64(0)))],
        }),
      ),
    ).toThrow(/exceeds 128 bytes/);
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {},
          steps: [step.writeGrantState(120, 'pubkey', expression.pubkey(new Uint8Array(32)))],
        }),
      ),
    ).toThrow(/exceeds 128 bytes/);
    expect(() =>
      compileTemplate(
        defineTemplate({
          accounts: {},
          steps: [step.require(expression.equal(expression.readBoundParam(1020, 'u64'), expression.u64(0)))],
        }),
      ),
    ).toThrow(/exceeds 1024 bytes/);
  });

  test('grantDailyLimit and TemplateModule inlining work cleanly with Phase 2 steps/expressions', () => {
    const dailyMod = defineModule({
      inputs: { spend: { type: 'u64' } },
      accounts: {
        systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        vault: { vaultSigner: true, writable: true },
        dest: { writable: true },
      },
      steps: [
        ...grantDailyLimit({
          spendAmount: expression.input('spend'),
          dailyLimit: expression.readBoundParam(0, 'u64'),
          windowSeconds: 86_400n,
          stateOffset: 0,
        }),
        vaultSystemTransfer({
          systemProgram: account.fixed('systemProgram'),
          from: account.fixed('vault'),
          to: account.fixed('dest'),
          lamports: expression.input('spend'),
        }),
      ],
    });
    const frag = inlineModule(dailyMod, { prefix: 'agent' });
    expect(frag.steps.length).toBeGreaterThan(5);
    const compiled = compileTemplate(
      defineTemplate({
        inputs: { amount: { type: 'u64' } },
        accounts: {},
        steps: [step.inline(dailyMod, { bindInputs: { spend: 'amount' } })],
      }),
      { templateFlags: TEMPLATE_FLAG_IMMUTABLE },
    );
    expect(isVaultEligible(compiled.manifest.capFlags)).toBe(true);
  });
});

describe('Phase 2: PDAs, instructions 9..=13, Kit adapters, events, and errors', () => {
  test('derives deterministic PolicyVault and Grant PDAs and builds instructions 9..=13', async () => {
    const owner = kitAddr(1);
    const payer = kitAddr(2);
    const template = kitAddr(3);
    const delegate = kitAddr(4);
    const recipient = kitAddr(5);

    const [vaultPda, vaultBump] = await findPolicyVaultAddress(owner, template, 0);
    const [vaultPdaSalt1] = await findPolicyVaultAddress(owner, template, 1);
    expect(vaultPda).not.toBe(vaultPdaSalt1);
    expect(vaultBump).toBeGreaterThanOrEqual(0);
    expect(vaultBump).toBeLessThanOrEqual(255);

    const [grantPda, grantBump] = await findGrantAddress(vaultPda, 0);
    const [grantPda1] = await findGrantAddress(vaultPda, 1);
    expect(grantPda).not.toBe(grantPda1);
    expect(grantBump).toBeGreaterThanOrEqual(0);

    // 9: CreateGrant (owner != payer Squads UX + boundParams + initialState)
    const boundParams = encodeAiAgentBoundParams({
      perTxCapLamports: 1_000_000n,
      dailyCapLamports: 5_000_000n,
      windowSeconds: 86_400n,
      allowedRecipient: addr(5),
    });
    const [feeConfigPda] = await findFeeConfigAddress();
    const createIx = buildCreateGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(BALLISTA_ADDRESS)),
      ownerAddress: addr(1),
      payerAddress: addr(2),
      templateAddress: addr(3),
      grantAddress: Uint8Array.from(encoder.encode(grantPda)),
      feeConfigAddress: Uint8Array.from(encoder.encode(feeConfigPda)),
      salt: 0,
      grantId: 0,
      stateLength: AI_AGENT_GRANT_STATE_LENGTH,
      maxRuns: 0,
      expiryTs: 1_900_000_000n,
      readySlot: 0n,
      delegate: addr(4),
      boundParams,
    });
    expect(createIx.accounts).toHaveLength(6);
    expect(createIx.accounts[0]).toMatchObject({ signer: true, writable: false });
    expect(createIx.accounts[1]).toMatchObject({ signer: true, writable: true });
    expect(createIx.accounts[2]).toMatchObject({ signer: false, writable: false });
    expect(createIx.accounts[3]).toMatchObject({ signer: false, writable: true });
    expect(createIx.accounts[4]).toMatchObject({ address: SYSTEM_PROGRAM_ADDRESS_BYTES, signer: false, writable: false });
    expect(createIx.accounts[5]).toMatchObject({
      address: Uint8Array.from(encoder.encode(feeConfigPda)),
      signer: false,
      writable: false,
    });
    expect(createIx.data.length).toBe(91); // 1B disc + 90B header, 0B zero-init initialState
    expect(createIx.data[0]).toBe(INSTRUCTION_CREATE_GRANT);
    expect(createIx.data[6]).toBe(16); // state_len
    expect(createIx.data.slice(59, 91)).toEqual(hashBoundParams(boundParams));

    // Kit CreateGrant matches raw builder byte-for-byte and attaches signers.
    const ownerSigner = createNoopSigner(owner);
    const payerSigner = createNoopSigner(payer);
    const kitCreateIx = await buildKitCreateGrantInstruction({
      owner,
      ownerSigner,
      payer,
      payerSigner,
      templateAddress: template,
      salt: 0,
      grantId: 0,
      stateLength: 16,
      expiryTs: 1_900_000_000n,
      delegate,
      boundParams,
    });
    expect(kitCreateIx.data).toEqual(createIx.data);
    expect(kitCreateIx.accounts?.[0]).toMatchObject({ address: owner, role: AccountRole.READONLY_SIGNER, signer: ownerSigner });
    expect(kitCreateIx.accounts?.[1]).toMatchObject({ address: payer, role: AccountRole.WRITABLE_SIGNER, signer: payerSigner });
    expect(kitCreateIx.accounts?.[3]).toMatchObject({ address: grantPda, role: AccountRole.WRITABLE });

    // 10: RevokeGrant & 11: CloseGrant
    const revokeIx = buildRevokeGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(BALLISTA_ADDRESS)),
      ownerAddress: addr(1),
      grantAddress: Uint8Array.from(encoder.encode(grantPda)),
    });
    expect(revokeIx.data).toEqual(Uint8Array.of(INSTRUCTION_REVOKE_GRANT));
    expect(revokeIx.accounts).toHaveLength(2);
    const kitRevokeIx = buildKitRevokeGrantInstruction({ owner, ownerSigner, grantAddress: grantPda });
    expect(kitRevokeIx.data).toEqual(revokeIx.data);

    const closeIx = buildCloseGrantInstruction({
      programAddress: Uint8Array.from(encoder.encode(BALLISTA_ADDRESS)),
      authorityAddress: addr(4),
      grantAddress: Uint8Array.from(encoder.encode(grantPda)),
      rentRecipientAddress: addr(1),
    });
    expect(closeIx.data).toEqual(Uint8Array.of(INSTRUCTION_CLOSE_GRANT));
    expect(closeIx.accounts).toHaveLength(3);
    const kitCloseIx = buildKitCloseGrantInstruction({ authority: delegate, grantAddress: grantPda, rentRecipient: owner });
    expect(kitCloseIx.data).toEqual(closeIx.data);

    // 12: RunAsGrant (private grant without AUTO_CLOSE: 4 prefix + 3 runtime = 7 accounts)
    const runPrivate = buildRunAsGrantInstruction({
      compiled: compiledAiAgentPaymentVault,
      programAddress: Uint8Array.from(encoder.encode(BALLISTA_ADDRESS)),
      templateAddress: addr(3),
      grantAddress: Uint8Array.from(encoder.encode(grantPda)),
      vaultAddress: Uint8Array.from(encoder.encode(vaultPda)),
      callerAddress: addr(4),
      boundParams,
      inputs: { amount: 250_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS_BYTES },
        vault: { address: Uint8Array.from(encoder.encode(vaultPda)) },
        recipient: { address: addr(5) },
      },
      postConditions: [postConditions.solMaxDebit('vault', 250_000n)],
    });
    expect(runPrivate.accounts).toHaveLength(7);
    expect(runPrivate.accounts[2]!.writable).toBe(true); // auto-inferred from runtime vault slot!
    expect(runPrivate.accounts[3]!.signer).toBe(true); // private delegate signs
    expect(runPrivate.data[0]).toBe(INSTRUCTION_RUN_AS_GRANT);
    expect(runPrivate.data[1]).toBe(RUN_FLAG_HAS_TRAILER);
    expect(new DataView(runPrivate.data.buffer).getUint16(2, true)).toBe(boundParams.length);
    expect(runPrivate.data.slice(4, 4 + boundParams.length)).toEqual(boundParams);

    // 12: Kit RunAsGrant with AUTO_CLOSE_ON_EXHAUST + PUBLIC_DELEGATE (5 prefix accounts)
    const runAutoClose = buildKitRunAsGrantInstruction({
      compiled: compiledAiAgentPaymentVault,
      templateAddress: template,
      grantAddress: grantPda,
      vaultAddress: vaultPda,
      caller: delegate,
      publicDelegate: true,
      rentRecipient: owner,
      boundParams,
      inputs: { amount: 250_000n },
      accounts: {
        systemProgram: { address: SYSTEM_PROGRAM_ADDRESS },
        vault: { address: vaultPda },
        recipient: { address: recipient },
      },
    });
    expect(runAutoClose.accounts).toHaveLength(8); // 5 prefix + 3 runtime
    expect(runAutoClose.accounts?.[3]).toMatchObject({ address: delegate, role: AccountRole.READONLY });
    expect(runAutoClose.accounts?.[4]).toMatchObject({ address: owner, role: AccountRole.WRITABLE });

    // 13: VaultOwnerInvoke (passthrough and explicit masks)
    const transferData = Uint8Array.of(2, 0, 0, 0, 0xe8, 0x03, 0, 0, 0, 0, 0, 0);
    const rescuePassthrough = buildVaultOwnerInvokeInstruction({
      programAddress: Uint8Array.from(encoder.encode(BALLISTA_ADDRESS)),
      ownerAddress: addr(1),
      vaultAddress: Uint8Array.from(encoder.encode(vaultPda)),
      targetProgramAddress: SYSTEM_PROGRAM_ADDRESS_BYTES,
      policyTemplate: addr(3),
      salt: 0,
      vaultBump,
      cpiData: transferData,
      cpiAccounts: [
        { address: Uint8Array.from(encoder.encode(vaultPda)), signer: false, writable: true },
        { address: addr(1), signer: false, writable: true },
      ],
    });
    expect(rescuePassthrough.accounts).toHaveLength(5);
    expect(rescuePassthrough.accounts[1]!.writable).toBe(true);
    expect(rescuePassthrough.data[0]).toBe(INSTRUCTION_VAULT_OWNER_INVOKE);
    expect(rescuePassthrough.data[36]).toBe(0);
    expect(rescuePassthrough.data.length).toBe(37 + transferData.length);

    const kitRescueExplicit = await buildKitVaultOwnerInvokeInstruction({
      owner,
      ownerSigner,
      policyTemplate: template,
      salt: 0,
      targetProgram: SYSTEM_PROGRAM_ADDRESS,
      writableMask: 0b11n,
      signerMask: 0b01n,
      cpiData: transferData,
      cpiAccounts: [
        { address: vaultPda, writable: true },
        { address: owner, writable: true },
      ],
    });
    expect(kitRescueExplicit.data?.[0]).toBe(INSTRUCTION_VAULT_OWNER_INVOKE);
    expect(kitRescueExplicit.data?.[36]).toBe(VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS);
    expect(kitRescueExplicit.data?.length).toBe(53 + transferData.length);
    expect(kitRescueExplicit.accounts?.[0]).toMatchObject({ address: owner, signer: ownerSigner });

    // fetchGrantAccount via mock Kit RPC
    const grantBytes = buildMockGrantBytes({ owner: addr(1), policyTemplate: addr(3), delegate: addr(4) });
    const mockRpc = {
      getAccountInfo: (requested: typeof grantPda) => ({
        send: async () => ({
          value: requested === grantPda ? { data: [base64(grantBytes), 'base64'] as const, lamports: 2_345_678n } : null,
        }),
      }),
    };
    const fetched = await fetchGrantAccount(mockRpc, grantPda);
    expect(fetched).toMatchObject({
      address: grantPda,
      ownerAddress: owner,
      policyTemplateAddress: template,
      delegateAddress: delegate,
      lamports: 2_345_678n,
    });
    expect(await fetchGrantAccount(mockRpc, grantPda1)).toBeNull();
  });

  test('decodes Phase 2 BEV2 grant run events (origin=2) and 64B OP_EMIT grant logs', () => {
    const templateBytes = addr(7);
    const grantBytes = addr(9);
    const bev2 = new Uint8Array(RUN_EVENT_LENGTH);
    bev2.set(new TextEncoder().encode('BEV2'));
    bev2[4] = 2;
    bev2[5] = RUN_EVENT_ORIGIN_GRANT;
    bev2[6] = 0;
    bev2[7] = 1;
    new DataView(bev2.buffer).setBigUint64(8, 1n, true);
    bev2.set(grantBytes, 16);

    const decodedEvent = decodeRunEvent(bev2);
    expect(decodedEvent).toEqual({
      version: 2,
      origin: 'grant',
      iterations: 0,
      expanded: 1,
      executed: 1n,
      originId: grantBytes,
      grantAddress: encodeBase58(grantBytes),
    });

    const emitOrigin64 = new Uint8Array(64);
    emitOrigin64.set(templateBytes, 0);
    emitOrigin64.set(grantBytes, 32);
    const payload = new TextEncoder().encode('PAID_GRANT');
    const decodedEmit = decodeEmitEvent([emitOrigin64, payload]);
    expect(decodedEmit).toEqual({
      origin: 'grant',
      templateAddress: encodeBase58(templateBytes),
      grantAddress: encodeBase58(grantBytes),
      data: payload,
    });

    const logs = [
      `Program ${BALLISTA_PROGRAM_ADDRESS} invoke [1]`,
      `Program data: ${base64(emitOrigin64)} ${base64(payload)}`,
      `Program data: ${base64(bev2)}`,
      `Program ${BALLISTA_PROGRAM_ADDRESS} success`,
    ];
    const parsedLogs = parseProgramData(logs).map((l) => decodeBallistaProgramData(l.fields));
    expect(parsedLogs[0]).toEqual({ kind: 'emit', emit: decodedEmit });
    expect(parsedLogs[1]).toEqual({ kind: 'runEvent', event: decodedEvent });
  });

  test('decodes errors 6034..=6051 and VaultPolicyNotEligible (6138) missing_mask human-readably', () => {
    const missing = capabilityFlag.immutable | capabilityFlag.noClockBranch | capabilityFlag.noUnscannedGroups;
    expect(decodeMissingVaultCapabilities(missing)).toEqual([
      'CAP_NO_CLOCK_BRANCH',
      'CAP_NO_UNSCANNED_GROUPS',
      'CAP_IMMUTABLE',
    ]);
    expect(decodeMissingVaultCapabilities(CAP_VAULT_ELIGIBLE_REQUIREMENTS)).toHaveLength(6);

    const explained = explainRunError((missing << 16) | 6138, compiledAiAgentPaymentVault);
    expect(explained?.missingCapabilities).toEqual([
      'CAP_NO_CLOCK_BRANCH',
      'CAP_NO_UNSCANNED_GROUPS',
      'CAP_IMMUTABLE',
    ]);
    expect(explained?.message).toContain('VaultPolicyNotEligible: missing CAP_NO_CLOCK_BRANCH, CAP_NO_UNSCANNED_GROUPS, CAP_IMMUTABLE');

    expect(explainRunError(6045, compiledAiAgentPaymentVault)?.message).toContain('GrantRequired');
    expect(explainRunError(6043, compiledAiAgentPaymentVault)?.message).toBe('BoundParamsHashMismatch');
    expect(explainRunError(6047, compiledAiAgentPaymentVault)?.message).toBe('SelfReentryForbidden');

    const bountyPc = compiledPythStopLossIntent.sourceMap.find((e) => e.label === 'computeDutchBounty')!.pc;
    expect(explainRunError((bountyPc << 16) | 6050, compiledPythStopLossIntent)).toMatchObject({
      error: { name: 'InvalidDutchBounty', context: bountyPc },
      step: { label: 'computeDutchBounty' },
      message: expect.stringContaining('InvalidDutchBounty'),
    });
    expect(decodeBallistaError(6051)?.name).toBe('GrantTemplateMismatch');
    expect(decodeBallistaError(6052)?.name).toBe('InvalidFeeConfig');
    expect(decodeBallistaError(6057)?.name).toBe('InvalidFeeTreasury');
    expect(decodeBallistaError(6058)).toBeUndefined();
  });

  test('flagship Phase 2 examples fit < 958 B, satisfy CAP_VAULT_ELIGIBLE, and encode bound params cleanly', () => {
    expect(compiledAiAgentPaymentVault.bytes.length).toBeLessThan(958);
    expect(compiledDeferredSquadsSwap.bytes.length).toBeLessThan(958);
    expect(compiledPythStopLossIntent.bytes.length).toBeLessThan(958);

    expect(isVaultEligible(compiledAiAgentPaymentVault.manifest.capFlags)).toBe(true);
    expect(isVaultEligible(compiledDeferredSquadsSwap.manifest.capFlags)).toBe(true);
    expect(isVaultEligible(compiledPythStopLossIntent.manifest.capFlags)).toBe(true);

    // Verify Squads swap keeps CAP_NO_UNSCANNED_GROUPS set (strict guardSignerGroup on vault!).
    expect(compiledDeferredSquadsSwap.manifest.capFlags & capabilityFlag.noUnscannedGroups).not.toBe(0);
    expect(compiledDeferredSquadsSwap.manifest.capFlags & capabilityFlag.hasGroups).not.toBe(0);

    // Bound param encoders produce exact expected lengths.
    expect(
      encodeAiAgentBoundParams({
        perTxCapLamports: 1_000_000n,
        dailyCapLamports: 5_000_000n,
        windowSeconds: 86_400n,
        allowedRecipient: addr(1),
      }).length,
    ).toBe(56);
    expect(
      encodeDeferredSquadsSwapBoundParams({
        inAmount: 10_000_000_000n,
        minBps: 9_900n,
        maxOracleAgeSeconds: 60n,
        pythFeedId: addr(2),
        daoDestAta: addr(3),
      }).length,
    ).toBe(88);
    expect(
      encodePythStopLossBoundParams({
        pythFeedId: addr(2),
        triggerPrice: 120_00000000n,
        maxOracleAgeSeconds: 60n,
        minOutputAmount: 1_200_000_000n,
        minBountyLamports: 50_000n,
        maxBountyLamports: 500_000n,
        bountyDurationSlots: 100n,
        sellAmount: 10_000_000_000n,
      }).length,
    ).toBe(88);

    // Recompiling without templateFlags verifies exact byte equality with fixture compilation.
    expect(compileTemplate(aiAgentPaymentVault).bytes).toEqual(compiledAiAgentPaymentVault.bytes);
    expect(compileTemplate(deferredSquadsSwap).bytes).toEqual(compiledDeferredSquadsSwap.bytes);
    expect(compileTemplate(pythStopLossIntent).bytes).toEqual(compiledPythStopLossIntent.bytes);

    // Sanity check address encoding roundtrip for Token program in stop-loss template.
    expect(parseProgram(compiledPythStopLossIntent.bytes).pubkeys.some((pk) => pk.every((b, i) => b === TOKEN_PROGRAM_ADDRESS_BYTES[i]))).toBe(
      true,
    );
    expect(address(BALLISTA_PROGRAM_ADDRESS)).toBe(BALLISTA_ADDRESS);
  });
});
