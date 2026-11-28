import { sha256 } from '@noble/hashes/sha2.js';

import { decodeBase58 } from './base58.js';
import { computeDutchBounty, encodeBoundParams, hashBoundParams } from './grant.js';
import {
  data,
  expression,
  readWidth,
  step,
  type AccountReference,
  type DataPart,
  type Expression,
  type ReadType,
  type Step,
} from './schema.js';
import { MAX_GRANT_STATE_LENGTH } from './wire.js';

/** `11111111111111111111111111111111` */
export const SYSTEM_PROGRAM_ADDRESS_BYTES = new Uint8Array(32);
/** `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` */
export const TOKEN_PROGRAM_ADDRESS_BYTES = Uint8Array.of(
  6, 221, 246, 225, 215, 101, 161, 147, 217, 203, 225, 70, 206, 235, 121, 172, 28, 180, 133, 237, 95, 91,
  55, 145, 58, 140, 245, 133, 126, 255, 0, 169,
);
/** `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb`, Token-2022. Its token accounts share the SPL Token layout's first 165 bytes. */
export const TOKEN_2022_PROGRAM_ADDRESS_BYTES = Uint8Array.of(
  6, 221, 246, 225, 238, 117, 143, 222, 24, 66, 93, 188, 228, 108, 205, 218, 182, 26, 252, 77, 131, 185, 13,
  39, 254, 189, 249, 40, 216, 161, 139, 252,
);
/** `ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL` */
export const ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES = Uint8Array.of(
  140, 151, 37, 143, 78, 36, 137, 241, 187, 61, 16, 41, 20, 142, 13, 131, 11, 90, 19, 153, 218, 255, 16,
  132, 4, 142, 123, 216, 219, 233, 248, 89,
);
/**
 * `Sysvar1nstructions1111111111111111111111111`. Declare an account pinned to this address to read
 * the transaction's instructions; every introspection expression names that account.
 */
export const INSTRUCTIONS_SYSVAR_ADDRESS_BYTES = Uint8Array.of(
  6, 167, 213, 23, 24, 123, 209, 102, 53, 218, 212, 4, 85, 253, 194, 192, 193, 36, 198, 143, 33, 86, 117,
  165, 219, 186, 203, 95, 8, 0, 0, 0,
);
/** `Ed25519SigVerify111111111111111111111111111`, the Ed25519 signature-verification precompile. */
export const ED25519_PROGRAM_ADDRESS_BYTES = Uint8Array.of(
  3, 125, 70, 214, 124, 147, 251, 190, 18, 249, 66, 143, 131, 141, 64, 255, 5, 112, 116, 73, 39, 244, 138,
  100, 252, 202, 112, 68, 128, 0, 0, 0,
);
/** `BPFLoaderUpgradeab1e11111111111111111111111`, BPF Loader Upgradeable v3. */
export const BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS_BYTES = Uint8Array.of(
  0x02, 0xa8, 0xf6, 0x91, 0x4e, 0x88, 0xa1, 0xb0, 0xe2, 0x10, 0x15, 0x3e, 0xf7, 0x63, 0xae, 0x2b,
  0x00, 0xc2, 0xb9, 0x3d, 0x16, 0xc1, 0x24, 0xd2, 0xc0, 0x53, 0x7a, 0x10, 0x04, 0x80, 0x00, 0x00,
);

/** Converts a base58 Solana address to its 32 raw bytes. */
export function addressBytes(address: string): Uint8Array<ArrayBuffer> {
  const bytes = decodeBase58(address);
  if (bytes.length !== 32) throw new TypeError(`${JSON.stringify(address)} is not a 32-byte address`);
  return bytes;
}

/** Anchor instruction discriminator: first 8 bytes of `sha256("global:<name>")`. */
export function anchorDiscriminator(name: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(sha256(new TextEncoder().encode(`global:${name}`)).slice(0, 8));
}

/** Anchor account discriminator: first 8 bytes of `sha256("account:<Name>")`. */
export function anchorAccountDiscriminator(name: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(sha256(new TextEncoder().encode(`account:${name}`)).slice(0, 8));
}

export function assertPda(input: {
  account: AccountReference;
  program: AccountReference;
  seeds: Expression[];
  bump?: Expression;
  label?: string;
}): Step {
  return step.require(
    expression.equal(
      expression.accountField(input.account, 'key'),
      expression.pda(input.program, input.seeds, input.bump),
    ),
    input.label,
  );
}

export function assertAta(input: {
  associatedTokenAccount: AccountReference;
  owner: AccountReference;
  mint: AccountReference;
  tokenProgram: AccountReference;
  associatedTokenProgram: AccountReference;
  bump?: Expression;
  label?: string;
}): Step {
  return assertPda({
    account: input.associatedTokenAccount,
    program: input.associatedTokenProgram,
    seeds: [
      expression.accountField(input.owner, 'key'),
      expression.accountField(input.tokenProgram, 'key'),
      expression.accountField(input.mint, 'key'),
    ],
    ...(input.bump ? { bump: input.bump } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

export const assertAssociatedTokenAccount = assertAta;

export function systemTransfer(input: {
  systemProgram: AccountReference;
  from: AccountReference;
  to: AccountReference;
  lamports: Expression;
  when?: Expression;
  label?: string;
}): Step {
  return step.invoke({
    program: input.systemProgram,
    programAddress: SYSTEM_PROGRAM_ADDRESS_BYTES,
    accounts: [
      { account: input.from, signer: true, writable: true, dynamicWritable: false },
      { account: input.to, signer: false, writable: true, dynamicWritable: false },
    ],
    data: [data.literal(Uint8Array.of(2, 0, 0, 0)), data.encode('u64', input.lamports)],
    ...(input.when ? { when: input.when } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

export function tokenTransfer(input: {
  tokenProgram: AccountReference;
  source: AccountReference;
  destination: AccountReference;
  authority: AccountReference;
  amount: Expression;
  when?: Expression;
  label?: string;
}): Step {
  return step.invoke({
    program: input.tokenProgram,
    programAddress: TOKEN_PROGRAM_ADDRESS_BYTES,
    accounts: [
      { account: input.source, signer: false, writable: true, dynamicWritable: false },
      { account: input.destination, signer: false, writable: true, dynamicWritable: false },
      { account: input.authority, signer: true, writable: false, dynamicWritable: false },
    ],
    data: [data.literal(Uint8Array.of(3)), data.encode('u64', input.amount)],
    ...(input.when ? { when: input.when } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

export function createAssociatedTokenAccount(input: {
  associatedTokenProgram: AccountReference;
  payer: AccountReference;
  associatedTokenAccount: AccountReference;
  owner: AccountReference;
  mint: AccountReference;
  systemProgram: AccountReference;
  tokenProgram: AccountReference;
  when?: Expression;
  label?: string;
}): Step {
  return step.invoke({
    program: input.associatedTokenProgram,
    programAddress: ASSOCIATED_TOKEN_PROGRAM_ADDRESS_BYTES,
    accounts: [
      { account: input.payer, signer: true, writable: true, dynamicWritable: false },
      { account: input.associatedTokenAccount, signer: false, writable: true, dynamicWritable: false },
      { account: input.owner, signer: false, writable: false, dynamicWritable: false },
      { account: input.mint, signer: false, writable: false, dynamicWritable: false },
      { account: input.systemProgram, signer: false, writable: false, dynamicWritable: false },
      { account: input.tokenProgram, signer: false, writable: false, dynamicWritable: false },
    ],
    data: [],
    ...(input.when ? { when: input.when } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

/** Uses ordinary ATA Create; Ballista's `isEmpty` guard provides the idempotent behavior. */
export function ensureAssociatedTokenAccount(input: {
  associatedTokenProgram: AccountReference;
  payer: AccountReference;
  associatedTokenAccount: AccountReference;
  owner: AccountReference;
  mint: AccountReference;
  systemProgram: AccountReference;
  tokenProgram: AccountReference;
  when?: Expression;
  label?: string;
}): Step {
  const isMissing = expression.accountField(input.associatedTokenAccount, 'isEmpty');
  const when = input.when ? expression.and(isMissing, input.when) : isMissing;
  return createAssociatedTokenAccount({ ...input, when });
}

/**
 * Strict allow-list provenance check for template-constant expressions (e.g., Merkle roots).
 * Refuses inputs, row inputs, variables, account reads, introspection, clock, loop index, and any
 * unknown future expression kinds.
 */
export function isTemplateConstant(value: unknown): boolean {
  if (Array.isArray(value)) return value.every(isTemplateConstant);
  if (value === null || typeof value !== 'object') return true;
  const record = value as Record<string, unknown>;
  if (typeof record.kind !== 'string') return true;
  switch (record.kind) {
    case 'literal':
      return true;
    case 'binary':
    case 'multiplyDivide':
    case 'powerOfTen':
    case 'signedDelta':
    case 'neg':
    case 'abs':
    case 'not':
    case 'select':
    case 'cast':
    case 'bytesLength':
    case 'readBytes':
    case 'sliceBytes':
    case 'sha256':
      return Object.values(record).every(isTemplateConstant);
    case 'encoded':
      return isTemplateConstant(record.value);
    default:
      return false;
  }
}

/**
 * Strict allow-list provenance check for `ed25519Signature`'s `signer` expression.
 *
 * Allows only template constants (`literal`, pure operations over constants), direct account keys
 * (`accountField(..., 'key')` — where the template constrains the account via `signer: true` or
 * `address`), or PDAs/hashes/selects derived exclusively from those trusted sources.
 *
 * Refuses `input`, `rowInput`, `variable` (whose origin cannot be traced here), `accountData`,
 * `accountDataBytes`, `returnData`, `instruction*` introspection reads, `clock`, `loopIndex`, and
 * any unknown expression kind.
 */
export function isTrustedSignerExpression(value: unknown): boolean {
  if (Array.isArray(value)) return value.every(isTrustedSignerExpression);
  if (value === null || typeof value !== 'object') return true;
  const record = value as Record<string, unknown>;
  if (typeof record.kind !== 'string') return true;
  switch (record.kind) {
    case 'literal':
      return true;
    case 'accountField':
      return record.field === 'key';
    case 'pda':
      return (
        Array.isArray(record.seeds) &&
        record.seeds.every(isTrustedSignerExpression) &&
        (record.bump === undefined || isTrustedSignerExpression(record.bump))
      );
    case 'sha256':
      return Array.isArray(record.parts) && record.parts.every(isTrustedSignerExpression);
    case 'encoded':
      return isTrustedSignerExpression(record.value);
    case 'binary':
    case 'multiplyDivide':
    case 'powerOfTen':
    case 'signedDelta':
    case 'neg':
    case 'abs':
    case 'not':
    case 'select':
    case 'cast':
    case 'bytesLength':
    case 'readBytes':
    case 'sliceBytes':
      return Object.values(record).every(isTrustedSignerExpression);
    default:
      return false;
  }
}

const ED25519_HEADER = {
  signatureCount: 0,
  signatureInstructionIndex: 4,
  publicKeyOffset: 6,
  publicKeyInstructionIndex: 8,
  messageDataOffset: 10,
  messageDataSize: 12,
  messageInstructionIndex: 14,
} as const;

const ED25519_THIS_INSTRUCTION = 0xffffn;

function headerMask(fields: readonly (readonly [offset: number, width: number, value: bigint])[]) {
  let mask = 0n;
  let expected = 0n;
  for (const [offset, width, value] of fields) {
    const shift = BigInt(offset * 8);
    mask |= ((1n << BigInt(width * 8)) - 1n) << shift;
    expected |= value << shift;
  }
  return { mask, expected };
}

export interface Ed25519Signature {
  steps: Step[];
  field(offset: number, type: ReadType): Expression;
}

/**
 * Binds an Ed25519 signature verified by the transaction's Ed25519 precompile instruction to this
 * template. `signer` must pass `isTrustedSignerExpression` (a pinned literal key, an account key,
 * or a derivation from trusted sources — never a caller-supplied input, variable, account read, or
 * introspected value).
 */
export function ed25519Signature(input: {
  sysvar: AccountReference;
  index: Expression;
  signer: Expression;
  messageLength: number;
  name?: string;
}): Ed25519Signature {
  const name = input.name ?? 'signature';
  if (!Number.isInteger(input.messageLength) || input.messageLength < 1 || input.messageLength > 0xffff) {
    throw new RangeError('messageLength must be from 1 to 65535 bytes');
  }
  if (!isTrustedSignerExpression(input.signer)) {
    throw new TypeError(
      `signer must be a key the transaction's builder cannot choose (a literal pubkey, an account key, or a trusted derivation), not a ${input.signer.kind} expression`,
    );
  }
  const instruction = expression.variable(`${name}Instruction`);
  const message = expression.variable(`${name}Message`);
  const offsetField = (offset: number) => expression.instructionData(input.sysvar, instruction, offset, 'u16');
  const header = headerMask([
    [ED25519_HEADER.signatureCount, 1, 1n],
    [ED25519_HEADER.signatureInstructionIndex, 2, ED25519_THIS_INSTRUCTION],
    [ED25519_HEADER.publicKeyInstructionIndex, 2, ED25519_THIS_INSTRUCTION],
    [ED25519_HEADER.messageDataSize, 2, BigInt(input.messageLength)],
    [ED25519_HEADER.messageInstructionIndex, 2, ED25519_THIS_INSTRUCTION],
  ]);
  return {
    steps: [
      step.let(`${name}Instruction`, input.index, `${name}InstructionIndex`),
      step.require(
        expression.equal(
          expression.instructionProgram(input.sysvar, instruction),
          expression.pubkey(ED25519_PROGRAM_ADDRESS_BYTES),
        ),
        `${name}IsEd25519`,
      ),
      step.require(
        expression.equal(
          expression.bitAnd(expression.instructionData(input.sysvar, instruction, 0, 'u128'), expression.u128(header.mask)),
          expression.u128(header.expected),
        ),
        `${name}IsOneSelfContainedSignature`,
      ),
      step.require(
        expression.equal(
          expression.instructionData(input.sysvar, instruction, offsetField(ED25519_HEADER.publicKeyOffset), 'pubkey'),
          input.signer,
        ),
        `${name}IsBySigner`,
      ),
      step.let(`${name}Message`, offsetField(ED25519_HEADER.messageDataOffset), `${name}MessageOffset`),
    ],
    field(offset, type) {
      if (!Number.isInteger(offset) || offset < 0 || offset + readWidth[type] > input.messageLength) {
        throw new RangeError(`${type} at ${offset} does not lie inside the ${input.messageLength}-byte signed message`);
      }
      const at = offset === 0 ? message : expression.add(message, expression.u64(offset));
      return expression.instructionData(input.sysvar, instruction, at, type);
    },
  };
}

// ------------------------------------------------ stateless Merkle allowlists (BVM2)

/** Default 8-byte domain tag separating Merkle allowlist leaves from internal 64-byte nodes. */
export const MERKLE_LEAF_DOMAIN = new TextEncoder().encode('BVM2LEAF');

/** Hashes a 32-byte key (or arbitrary byte slices) into a domain-separated 32-byte Merkle leaf. */
export function hashMerkleLeaf(
  dataBytes: Uint8Array,
  domain: Uint8Array = MERKLE_LEAF_DOMAIN,
): Uint8Array<ArrayBuffer> {
  const combined = new Uint8Array(domain.length + dataBytes.length);
  combined.set(domain, 0);
  combined.set(dataBytes, domain.length);
  return Uint8Array.from(sha256(combined));
}

function compareLex(a: Uint8Array, b: Uint8Array): number {
  for (let i = 0; i < 32; i += 1) {
    if (a[i] !== b[i]) return a[i]! - b[i]!;
  }
  return 0;
}

/** Hashes two 32-byte nodes using sorted-pair order (`min || max`), matching `OP_VERIFY_MERKLE(SORTED_PAIR)`. */
export function merkleHashSortedPair(left: Uint8Array, right: Uint8Array): Uint8Array<ArrayBuffer> {
  const [first, second] = compareLex(left, right) <= 0 ? [left, right] : [right, left];
  const combined = new Uint8Array(64);
  combined.set(first, 0);
  combined.set(second, 32);
  return Uint8Array.from(sha256(combined));
}

/** Hashes two 32-byte nodes in positional order (`left || right`), matching `OP_VERIFY_MERKLE(POSITIONAL)`. */
export function merkleHashPositional(left: Uint8Array, right: Uint8Array): Uint8Array<ArrayBuffer> {
  const combined = new Uint8Array(64);
  combined.set(left, 0);
  combined.set(right, 32);
  return Uint8Array.from(sha256(combined));
}

/** Builds a binary Merkle tree over `leaves` (`>= 1` 32-byte hashes) and returns its root and proofs. */
export function buildMerkleTree(
  leaves: readonly Uint8Array[],
  mode: 'sorted' | 'positional' = 'sorted',
): { root: Uint8Array<ArrayBuffer>; proofFor(index: number): Uint8Array<ArrayBuffer> } {
  if (leaves.length === 0) throw new RangeError('Merkle tree requires at least one leaf');
  for (const leaf of leaves) {
    if (leaf.length !== 32) throw new TypeError('Every Merkle leaf must be 32 bytes');
  }
  const levels: Uint8Array<ArrayBuffer>[][] = [leaves.map((leaf) => Uint8Array.from(leaf))];
  while (levels.at(-1)!.length > 1) {
    const prev = levels.at(-1)!;
    const next: Uint8Array<ArrayBuffer>[] = [];
    for (let i = 0; i < prev.length; i += 2) {
      const left = prev[i]!;
      const right = prev[i + 1] ?? left;
      next.push(mode === 'sorted' ? merkleHashSortedPair(left, right) : merkleHashPositional(left, right));
    }
    levels.push(next);
  }
  const root = levels.at(-1)![0]!;

  return {
    root,
    proofFor(index: number): Uint8Array<ArrayBuffer> {
      if (!Number.isInteger(index) || index < 0 || index >= leaves.length) {
        throw new RangeError(`Leaf index ${index} out of range`);
      }
      const chunks: Uint8Array[] = [];
      let cursor = index;
      for (let lvl = 0; lvl < levels.length - 1; lvl += 1) {
        const nodes = levels[lvl]!;
        const isRight = (cursor & 1) === 1;
        const sibIdx = isRight ? cursor - 1 : Math.min(cursor + 1, nodes.length - 1);
        const sibling = nodes[sibIdx]!;
        if (mode === 'sorted') {
          chunks.push(sibling);
        } else {
          // side=0 => sha256(sib || h) (current node is right), side=1 => sha256(h || sib) (current node is left).
          const entry = new Uint8Array(33);
          entry[0] = isRight ? 0 : 1;
          entry.set(sibling, 1);
          chunks.push(entry);
        }
        cursor >>>= 1;
      }
      const total = chunks.reduce((sum, c) => sum + c.length, 0);
      const proof = new Uint8Array(total);
      let off = 0;
      for (const c of chunks) {
        proof.set(c, off);
        off += c.length;
      }
      return proof;
    },
  };
}

/**
 * Zero-rent stateless Merkle allowlist assertion (`OP_SHA256` + `OP_VERIFY_MERKLE`).
 *
 * - `member`: a `pubkey` expression (hashed with `domain`, default `MERKLE_LEAF_DOMAIN`), OR
 *   `leafParts`: custom `DataPart[]` hashed via `OP_SHA256`, OR `leaf`: a pre-hashed 32-byte `pubkey` expression.
 * - `root`: a pinned 32-byte `Uint8Array` or a template-constant `pubkey` expression (caller inputs are refused).
 * - `proof`: a `bytes` expression holding the caller-supplied Merkle proof.
 */
export function merkleAllowlist(input: {
  member?: Expression;
  leaf?: Expression;
  leafParts?: DataPart[];
  domain?: Uint8Array;
  root: Uint8Array | Expression;
  proof: Expression;
  mode?: 'sorted' | 'positional';
  label?: string;
}): Step {
  const sources = [input.member !== undefined, input.leaf !== undefined, input.leafParts !== undefined].filter(Boolean).length;
  if (sources !== 1) {
    throw new TypeError('merkleAllowlist requires exactly one of member, leaf, or leafParts');
  }
  const rootExpr = input.root instanceof Uint8Array ? expression.pubkey(input.root) : input.root;
  if (!isTemplateConstant(rootExpr)) {
    throw new TypeError('merkleAllowlist root must be a pinned template constant, not a caller-supplied input or read');
  }
  let leafExpr: Expression;
  if (input.leaf !== undefined) {
    leafExpr = input.leaf;
  } else if (input.leafParts !== undefined) {
    leafExpr = expression.sha256(input.leafParts);
  } else {
    const domain = input.domain ?? MERKLE_LEAF_DOMAIN;
    leafExpr = expression.sha256([data.literal(domain), data.encode('pubkey', input.member!)]);
  }
  return step.require(
    expression.verifyMerkle(leafExpr, rootExpr, input.proof, input.mode ?? 'sorted'),
    input.label ?? 'inAllowlist',
  );
}

/** Vault-signed System::Transfer via `OP_INVOKE_VAULT_SIGNED` (`from` must declare `vaultSigner: true, writable: true`). */
export function vaultSystemTransfer(input: {
  systemProgram: AccountReference;
  from: AccountReference;
  to: AccountReference;
  lamports: Expression;
  when?: Expression;
  label?: string;
}): Step {
  return step.invokeVaultSigned({
    program: input.systemProgram,
    programAddress: SYSTEM_PROGRAM_ADDRESS_BYTES,
    accounts: [
      { account: input.from, vaultSigner: true, writable: true, dynamicWritable: false },
      { account: input.to, signer: false, writable: true, dynamicWritable: false },
    ],
    data: [data.literal(Uint8Array.of(2, 0, 0, 0)), data.encode('u64', input.lamports)],
    ...(input.when ? { when: input.when } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

/** Vault-signed SPL Token Transfer via `OP_INVOKE_VAULT_SIGNED` (`authority` must declare `vaultSigner: true`). */
export function vaultTokenTransfer(input: {
  tokenProgram: AccountReference;
  source: AccountReference;
  destination: AccountReference;
  authority: AccountReference;
  amount: Expression;
  when?: Expression;
  label?: string;
}): Step {
  return step.invokeVaultSigned({
    program: input.tokenProgram,
    programAddress: TOKEN_PROGRAM_ADDRESS_BYTES,
    accounts: [
      { account: input.source, signer: false, writable: true, dynamicWritable: false },
      { account: input.destination, signer: false, writable: true, dynamicWritable: false },
      { account: input.authority, vaultSigner: true, writable: false, dynamicWritable: false },
    ],
    data: [data.literal(Uint8Array.of(3)), data.encode('u64', input.amount)],
    ...(input.when ? { when: input.when } : {}),
    ...(input.label ? { label: input.label } : {}),
  });
}

/**
 * Branchless rolling-window spend limit stored in 16 bytes of `grant.state`:
 * `[window_start_ts: i64 (off..off+8), spent_in_window: u64 (off+8..off+16)]`.
 *
 * Uses `OP_CLOCK(UNIX_TIMESTAMP)` + `OP_SELECT` + `OP_REQUIRE` + `OP_READ/WRITE_GRANT_STATE`
 * with zero clock-tainted control flow (`CAP_NO_CLOCK_BRANCH` & `CAP_VAULT_ELIGIBLE` preserved).
 */
export function grantDailyLimit(input: {
  spendAmount: Expression;
  dailyLimit: Expression;
  /** Rolling window length in seconds (default `86_400n` = 24 hours). */
  windowSeconds?: bigint | number | Expression;
  /** Byte offset in `grant.state` for the 16-byte `(windowStart: i64, spent: u64)` record (default `0`). */
  stateOffset?: number;
  /** Variable and step-label prefix (default `'dailyLimit'`). */
  name?: string;
}): Step[] {
  const offset = input.stateOffset ?? 0;
  if (!Number.isInteger(offset) || offset < 0 || offset + 16 > MAX_GRANT_STATE_LENGTH) {
    throw new RangeError(`grantDailyLimit stateOffset ${offset} must leave 16 bytes within ${MAX_GRANT_STATE_LENGTH}`);
  }
  const prefix = input.name ?? 'dailyLimit';
  const windowExpr: Expression =
    input.windowSeconds === undefined
      ? expression.i64(86_400n)
      : typeof input.windowSeconds === 'bigint' || typeof input.windowSeconds === 'number'
        ? expression.i64(input.windowSeconds)
        : input.windowSeconds;

  const nowVar = `${prefix}Now`;
  const startVar = `${prefix}WindowStart`;
  const spentVar = `${prefix}Spent`;
  const newWindowVar = `${prefix}IsNewWindow`;
  const nextSpentVar = `${prefix}NextSpent`;
  const nextWindowVar = `${prefix}NextWindow`;

  return [
    step.let(nowVar, expression.clockUnixTimestamp(), `${prefix}ReadClock`),
    step.let(startVar, expression.readGrantState(offset, 'i64'), `${prefix}ReadWindowStart`),
    step.let(spentVar, expression.readGrantState(offset + 8, 'u64'), `${prefix}ReadSpent`),
    step.let(
      newWindowVar,
      expression.greaterThanOrEqual(
        expression.subtract(expression.variable(nowVar), expression.variable(startVar)),
        windowExpr,
      ),
      `${prefix}CheckWindowRollover`,
    ),
    step.let(
      nextSpentVar,
      expression.add(
        expression.select(expression.variable(newWindowVar), expression.u64(0), expression.variable(spentVar)),
        input.spendAmount,
      ),
      `${prefix}ComputeNextSpent`,
    ),
    step.let(
      nextWindowVar,
      expression.select(
        expression.variable(newWindowVar),
        expression.variable(nowVar),
        expression.variable(startVar),
      ),
      `${prefix}ComputeNextWindow`,
    ),
    step.require(expression.lessThanOrEqual(expression.variable(nextSpentVar), input.dailyLimit), `${prefix}WithinCap`),
    step.writeGrantState(offset, 'i64', expression.variable(nextWindowVar), `${prefix}WriteWindowStart`),
    step.writeGrantState(offset + 8, 'u64', expression.variable(nextSpentVar), `${prefix}WriteSpent`),
  ];
}

/** Namespace alias for standard Ballista helpers. */
export const helpers = {
  addressBytes,
  anchorDiscriminator,
  anchorAccountDiscriminator,
  assertPda,
  assertAta,
  assertAssociatedTokenAccount,
  systemTransfer,
  tokenTransfer,
  vaultSystemTransfer,
  vaultTokenTransfer,
  createAssociatedTokenAccount,
  ensureAssociatedTokenAccount,
  ed25519Signature,
  merkleAllowlist,
  hashMerkleLeaf,
  buildMerkleTree,
  encodeBoundParams,
  hashBoundParams,
  computeDutchBounty,
  grantDailyLimit,
};
