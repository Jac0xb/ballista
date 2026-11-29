import { address, getAddressEncoder } from '@solana/kit';
import { describe, expect, test } from 'vitest';

import {
  BALLISTA_PROGRAM_ADDRESS,
  BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES,
  INSTRUCTIONS_SYSVAR_ADDRESS_BYTES,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  addressBytes,
  anchorAccountDiscriminator,
  anchorDiscriminator,
  buildMerkleTree,
  compileTemplate,
  defineTemplate,
  ed25519Signature,
  expression,
  hashMerkleLeaf,
  merkleAllowlist,
  step,
} from './index.js';

describe('addressBytes', () => {
  test('the token and loader program constants are the bytes of their addresses', () => {
    expect(TOKEN_PROGRAM_ADDRESS_BYTES).toEqual(addressBytes('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA'));
    expect(TOKEN_2022_PROGRAM_ADDRESS_BYTES).toEqual(addressBytes('TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb'));
    expect(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES).toEqual(
      addressBytes('BPFLoaderUpgradeab1e11111111111111111111111'),
    );
  });

  test('gives the 32 bytes Kit encodes, as a Uint8Array a template accepts', () => {
    const encoded = getAddressEncoder().encode(address(BALLISTA_PROGRAM_ADDRESS));
    const bytes = addressBytes(address(BALLISTA_PROGRAM_ADDRESS));
    expect(bytes).toEqual(Uint8Array.from(encoded));
    expect(addressBytes('11111111111111111111111111111111')).toEqual(new Uint8Array(32));
    const template = defineTemplate({
      accounts: { ballista: { executable: true, address: bytes } },
      steps: [step.require(expression.equal(expression.accountKey('ballista'), expression.pubkey(bytes)))],
    });
    expect(compileTemplate(template).stats.instructions).toBeGreaterThan(0);
  });

  test('refuses text that is not 32 bytes of base58', () => {
    expect(() => addressBytes('not base58: 0OIl')).toThrow(TypeError);
    expect(() => addressBytes('1111')).toThrow(/32-byte/);
    expect(() => addressBytes(`${BALLISTA_PROGRAM_ADDRESS}z`)).toThrow(/32-byte/);
  });
});

describe('Anchor discriminators', () => {
  test('anchorDiscriminator is sha256("global:<name>")[0..8]', () => {
    expect(Buffer.from(anchorDiscriminator('route')).toString('hex')).toBe('e517cb977ae3ad2a');
    expect(anchorDiscriminator('collect_fees')).toHaveLength(8);
  });

  test('anchorAccountDiscriminator is sha256("account:<Name>")[0..8]', () => {
    expect(Buffer.from(anchorAccountDiscriminator('PriceUpdateV2')).toString('hex')).toBe('22f123639d7ef4cd');
    expect(Buffer.from(anchorAccountDiscriminator('Position')).toString('hex')).toBe('aabc8fe47a40f7d0');
    expect(Buffer.from(anchorAccountDiscriminator('BondingCurve')).toString('hex')).toBe('17b7f83760d8ac60');
  });
});

describe('ed25519Signature provenance check', () => {
  const sysvar = account.fixed('instructions');
  const messageLength = 32;
  const index = expression.u64(0);

  test('accepts pinned pubkey literals, account keys, and PDAs derived from trusted seeds', () => {
    expect(() =>
      ed25519Signature({ sysvar, index, signer: expression.pubkey(new Uint8Array(32).fill(5)), messageLength }),
    ).not.toThrow();
    expect(() =>
      ed25519Signature({ sysvar, index, signer: expression.accountKey('maker'), messageLength }),
    ).not.toThrow();
    expect(() =>
      ed25519Signature({
        sysvar,
        index,
        signer: expression.pda(account.fixed('prog'), [expression.bytes(Uint8Array.of(1)), expression.accountKey('maker')]),
        messageLength,
      }),
    ).not.toThrow();
  });

  test('rejects caller-controlled and indirect untrusted signer expressions', () => {
    // Direct input / rowInput
    expect(() => ed25519Signature({ sysvar, index, signer: expression.input('signer'), messageLength })).toThrow(TypeError);
    expect(() => ed25519Signature({ sysvar, index, signer: expression.rowInput('signer'), messageLength })).toThrow(TypeError);
    // Variable indirection (previously bypassed the BVM1 2-case deny-list!)
    expect(() => ed25519Signature({ sysvar, index, signer: expression.variable('signerVar'), messageLength })).toThrow(TypeError);
    // Select over tainted branch
    expect(() =>
      ed25519Signature({
        sysvar,
        index,
        signer: expression.select(
          expression.bool(true),
          expression.pubkey(new Uint8Array(32).fill(1)),
          expression.input('evilSigner'),
        ),
        messageLength,
      }),
    ).toThrow(TypeError);
    // Account data read / introspection
    expect(() =>
      ed25519Signature({ sysvar, index, signer: expression.accountData(account.fixed('cfg'), 0, 'pubkey'), messageLength }),
    ).toThrow(TypeError);
    expect(() =>
      ed25519Signature({ sysvar, index, signer: expression.instructionAccount(sysvar, index, expression.u64(0)), messageLength }),
    ).toThrow(TypeError);
    // PDA with tainted seed
    expect(() =>
      ed25519Signature({
        sysvar,
        index,
        signer: expression.pda(account.fixed('prog'), [expression.input('seed')]),
        messageLength,
      }),
    ).toThrow(TypeError);
  });
});

describe('merkleAllowlist & buildMerkleTree', () => {
  test('builds deterministic sorted and positional trees and compiles zero-rent allowlist templates', () => {
    const members = [1, 2, 3, 4, 5].map((n) => new Uint8Array(32).fill(n));
    const leaves = members.map((m) => hashMerkleLeaf(m));
    const sorted = buildMerkleTree(leaves, 'sorted');
    expect(sorted.root).toHaveLength(32);
    expect(sorted.proofFor(2).length % 32).toBe(0);
    expect(sorted.proofFor(2).length).toBeGreaterThan(0);

    const positional = buildMerkleTree(leaves, 'positional');
    expect(positional.root).toHaveLength(32);
    expect(positional.proofFor(2).length % 33).toBe(0);

    const template = defineTemplate({
      inputs: { proof: { type: 'bytes', maxLength: 256 } },
      accounts: {
        caller: { signer: true },
        instructions: { address: INSTRUCTIONS_SYSVAR_ADDRESS_BYTES },
        systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
      },
      steps: [
        merkleAllowlist({
          member: expression.accountKey('caller'),
          root: sorted.root,
          proof: expression.input('proof'),
          label: 'allowlisted',
        }),
      ],
    });
    const compiled = compileTemplate(template);
    expect(compiled.stats.instructions).toBeGreaterThan(0);

    // Rejects non-constant Merkle root expression.
    expect(() =>
      merkleAllowlist({
        member: expression.accountKey('caller'),
        root: expression.input('root'),
        proof: expression.input('proof'),
      }),
    ).toThrow(/template constant/);
  });
});
