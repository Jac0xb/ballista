/**
 * Ballista Studio template library: 13 interactive templates in three sections. Every template
 * compiles to valid `BVM2`, passes the static verifier and round-trips through the decompiler.
 *
 * Trivial numbers (`0`, `1`, `19`, `23`, `50`, `60`, …) are inline right-hand values on compare /
 * math blocks (`rhsValue`, compiled to `IMM_RHS`); only meaningful constants get their own titled
 * card with a human `displayValue`.
 */

import {
  ED25519_PROGRAM_ADDRESS,
  INSTRUCTIONS_SYSVAR_ID,
  JUPITER_V6_PROGRAM_ADDRESS,
  KAMINO_LENDING_PROGRAM_ADDRESS,
  ORCA_WHIRLPOOL_PROGRAM_ADDRESS,
  PUMP_FUN_PROGRAM_ADDRESS,
  PYTH_RECEIVER_PROGRAM_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  TOKEN_2022_PROGRAM_ADDRESS,
  TOKEN_PROGRAM_ADDRESS,
} from '../bvm2/constants.js';
import { anchorDiscriminator, compareBytes, concatBytes, encodeBase58, hexDecode, hexEncode, sha256, utf8Encode } from '../bvm2/crypto.js';
import { type AccountSpec, GraphBuilder } from '../graph/builder.js';
import type { StudioGraph } from '../graph/types.js';
import { ANCHOR_ACCOUNTS } from '../nl/registry.js';

export type LibraryBadge = 'SAFE' | 'TRAILER' | 'INLINE' | 'VAULT' | 'RED FLAG';
export type LibrarySection = 'Starter Examples' | 'Policy Vaults & Intents' | 'Advanced DeFi' | 'Security Demo';
export const LIBRARY_SECTIONS: readonly LibrarySection[] = ['Starter Examples', 'Policy Vaults & Intents', 'Advanced DeFi', 'Security Demo'];

export interface LibraryTemplate {
  id: string;
  title: string;
  summary: string;
  badge: LibraryBadge;
  section: LibrarySection;
  protocols: string[];
  build: () => StudioGraph;
}

/** Template loaded when Studio first opens. */
export const DEFAULT_TEMPLATE_ID = 'starter-top-up';

// --- shared account specs ---------------------------------------------------------------------------

const program = (address: string, description?: string): AccountSpec => ({ executable: true, strictReadonly: true, address, description });
const tokenAccount = (description?: string): AccountSpec => ({
  writable: true,
  ownerA: TOKEN_PROGRAM_ADDRESS,
  ownerB: TOKEN_2022_PROGRAM_ADDRESS,
  minDataLen: 165,
  description,
  preset: 'tokenAccount',
});
const readonlyTokenAccount = (description?: string): AccountSpec => ({ ...tokenAccount(description), writable: false, strictReadonly: true, preset: 'tokenAccountRo' });
const signer = (description?: string, writable = false): AccountSpec =>
  writable ? { signer: true, writable: true, description, preset: 'signerWritable' } : { signer: true, strictReadonly: true, description, preset: 'signer' };
const vaultSigner = (description?: string, writable = false): AccountSpec =>
  writable ? { vaultSigner: true, writable: true, description, preset: 'vaultSignerWritable' } : { vaultSigner: true, strictReadonly: true, description, preset: 'vaultSigner' };

/** System Program `Transfer` tag (`u32` LE `2`). */
export const SYSTEM_TRANSFER_TAG = Uint8Array.of(2, 0, 0, 0);
/** Pyth SOL/USD price feed id. */
export const PYTH_SOL_USD_FEED_ID = 'ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d';
export const JUPITER_ROUTE_MAX_ARGS = 531;

function systemTransfer(b: GraphBuilder, from: string, to: string, lamports: string, label: string): void {
  b.invoke({
    program: 'systemProgram',
    instruction: 'transfer',
    accounts: [
      { account: from, signer: true, writable: true },
      { account: to, writable: true },
    ],
    data: [{ lit: SYSTEM_TRANSFER_TAG, label: 'Transfer (2)' }, { enc: 'u64', value: lamports, label: 'lamports' }],
    label,
  });
}

function splTransfer(b: GraphBuilder, from: string, to: string, authority: string, amount: string, label: string): void {
  b.invoke({
    program: 'tokenProgram',
    instruction: 'transfer',
    accounts: [
      { account: from, writable: true },
      { account: to, writable: true },
      { account: authority, signer: true },
    ],
    data: [{ lit: Uint8Array.of(3), label: 'Transfer (3)' }, { enc: 'u64', value: amount, label: 'amount' }],
    label,
  });
}

/** Guarded Jupiter v6 `route`: fee cap read from the whole `routeArgs`, plus the anti-drain guard. */
function jupiterRoute(
  b: GraphBuilder,
  opts: { signer: string; maxFeeBps: number; allowSignerWritable: boolean; inAmountEquals?: string; inAmountMax?: string },
): void {
  const routeArgs = b.load('routeArgs', 'routeArgs');
  const routeLen = b.value('bytesLen', {}, { bytes: routeArgs }, 'routeLen');
  b.require(b.cmpK('gte', routeLen, 23, '23 B', 'routeLen ≥ 23 B'), 'Route args well-formed');
  const fee = b.value('readBytes', { readType: 'u8', fieldLabel: 'route.platformFeeBps' }, { bytes: routeArgs, offset: b.mathK('sub', routeLen, 1, undefined, 'routeLen − 1') }, 'platformFeeBps');
  b.require(b.cmpK('lte', fee, opts.maxFeeBps, `${opts.maxFeeBps} bps`, `fee ≤ ${opts.maxFeeBps} bps`), `Platform fee ≤ ${opts.maxFeeBps} bps`);
  if (opts.inAmountEquals || opts.inAmountMax) {
    const inAmount = b.value('readBytes', { readType: 'u64', fieldLabel: 'route.inAmount' }, { bytes: routeArgs, offset: b.mathK('sub', routeLen, 19, undefined, 'routeLen − 19') }, 'inAmount');
    if (opts.inAmountEquals) b.require(b.cmp('eq', inAmount, opts.inAmountEquals, 'inAmount = total'), 'Swap exactly the swept total');
    if (opts.inAmountMax) b.require(b.cmp('lte', inAmount, opts.inAmountMax, 'inAmount ≤ cap'), 'Swap size within cap');
  }
  b.guard('routeAccounts', opts.signer, ['sourceAta', 'destinationAta'], 'Guard route accounts', opts.allowSignerWritable ? { allowSignerWritable: true } : {});
  b.invoke({
    program: 'jupiter',
    instruction: 'route',
    accounts: [
      { account: 'tokenProgram' },
      { account: opts.signer, signer: true },
      { account: 'sourceAta', writable: true },
      { account: 'destinationAta', writable: true },
    ],
    group: 'routeAccounts',
    data: [{ lit: anchorDiscriminator('route'), label: 'route discriminator' }, { enc: 'bytes', value: routeArgs, label: 'routeArgs' }],
    label: 'Jupiter v6 · route',
  });
}

// --- Starter 1. Simple SOL Transfer ------------------------------------------------------------------

function starterSolTransfer(): StudioGraph {
  const b = new GraphBuilder({
    id: 'starter-sol-transfer',
    name: 'Simple SOL Transfer',
    description: 'Sends `lamports` from the payer to the recipient through the pinned System Program. The smallest useful template — ships inline.',
    immutable: true,
  });
  b.fixed('payer', signer('Pays the SOL', true));
  b.fixed('recipient', { writable: true, description: 'Receives the SOL' });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.input('lamports', 'u64', { description: 'Amount to send' });
  systemTransfer(b, 'payer', 'recipient', b.load('lamports', 'lamports'), 'System · transfer');
  return b.build();
}

// --- Starter 2. Top Up Account to Target (default) -----------------------------------------------------

function starterTopUp(): StudioGraph {
  const b = new GraphBuilder({
    id: 'starter-top-up',
    name: 'Top Up Account to Target',
    description: 'Reads the recipient’s SOL balance; if it is below 0.5 SOL, the payer sends exactly the difference.',
    immutable: true,
  });
  b.fixed('payer', signer('Pays the top-up', true));
  b.fixed('recipient', { writable: true, description: 'Account kept topped up' });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  const balance = b.meta('recipient', 'lamports', 'balance');
  const target = b.c('u64', 500_000_000, 'Target Balance', '0.5 SOL');
  b.ifElse(
    b.cmp('lt', balance, target, 'balance < target'),
    () => {
      const deficit = b.math('sub', target, balance, 'deficit');
      systemTransfer(b, 'payer', 'recipient', deficit, 'Transfer deficit');
    },
    undefined,
    'If balance < 0.5 SOL',
  );
  return b.build();
}

// --- Starter 3. Checked Token Transfer (min received) ----------------------------------------------------

function starterCheckedTransfer(): StudioGraph {
  const b = new GraphBuilder({
    id: 'starter-checked-transfer',
    name: 'Checked Token Transfer (Min Received)',
    description: 'Snapshots the recipient’s token balance, transfers, then measures what actually arrived with SIGNED_DELTA and requires at least `minReceived` (catches transfer fees and hooks).',
    immutable: true,
  });
  b.fixed('owner', signer('Authority of the source account'));
  b.fixed('sourceAta', tokenAccount('Debited'));
  b.fixed('destinationAta', tokenAccount('Credited'));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.input('amount', 'u64', { description: 'Amount to send' });
  b.input('minReceived', 'i64', { description: 'Minimum the recipient must gain' });
  const before = b.readSnap('destinationAta', 64, 'u64', 'balance before', { fieldLabel: 'TokenAccount.amount' });
  splTransfer(b, 'sourceAta', 'destinationAta', 'owner', b.load('amount', 'amount'), 'Token transfer');
  const after = b.readSnap('destinationAta', 64, 'u64', 'balance after', { fieldLabel: 'TokenAccount.amount' });
  const received = b.math('signedDelta', after, before, 'received', { deltaTarget: 'i64' });
  b.require(b.cmp('gte', received, b.load('minReceived', 'minReceived'), 'received ≥ min'), 'Min received met');
  return b.build();
}

// --- Starter 4. Pay Multiple Wallets (Batch) -----------------------------------------------------------

function starterBatchPayout(): StudioGraph {
  const b = new GraphBuilder({
    id: 'starter-batch-payout',
    name: 'Pay Multiple Wallets (Batch)',
    description: 'One signature pays up to 16 recipients: FOREACH walks the caller-supplied rows and sends each row’s `amount`.',
    immutable: true,
  });
  b.fixed('payer', signer('Pays every row', true));
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.row('recipient', { writable: true, description: 'This row’s recipient' });
  b.batch(1, 16);
  b.input('amount', 'u64', { row: true, description: 'Lamports for this row' });
  b.forEach(() => {
    systemTransfer(b, 'payer', 'recipient', b.load('amount', 'amount (per row)'), 'System · transfer');
  }, 'For each recipient');
  return b.build();
}

// --- Starter 5. Zero-Rent Merkle Allowlist ---------------------------------------------------------------

/**
 * Leaf = sha256(0x02000000 ‖ amount_le ‖ caller). The 4-byte prefix is the System `Transfer` tag:
 * it domain-separates leaves from 64-byte internal nodes AND lets the CPI data reuse the same data
 * segments (`[tag, amount]` is a prefix of the hashed `[tag, amount, caller]` run).
 */
export function merkleAllowlistLeaf(caller: Uint8Array, amount: bigint): Uint8Array {
  const amt = new Uint8Array(8);
  let x = amount;
  for (let i = 0; i < 8; i += 1) {
    amt[i] = Number(x & 0xffn);
    x >>= 8n;
  }
  return sha256(concatBytes([SYSTEM_TRANSFER_TAG, amt, caller]));
}

function sortedPair(a: Uint8Array, b: Uint8Array): Uint8Array {
  return compareBytes(a, b) <= 0 ? sha256(concatBytes([a, b])) : sha256(concatBytes([b, a]));
}

/** Example allowlist members (deterministic addresses) with their allotments. */
export const MERKLE_EXAMPLE_MEMBERS: readonly { caller: Uint8Array; amount: bigint }[] = [
  { caller: Uint8Array.from({ length: 32 }, (_, i) => (i * 7 + 1) & 0xff), amount: 1_000_000n },
  { caller: Uint8Array.from({ length: 32 }, (_, i) => (i * 11 + 3) & 0xff), amount: 2_500_000n },
  { caller: Uint8Array.from({ length: 32 }, (_, i) => (i * 13 + 5) & 0xff), amount: 5_000_000n },
  { caller: Uint8Array.from({ length: 32 }, (_, i) => (i * 17 + 9) & 0xff), amount: 750_000n },
];

/** Builds the sorted-pair Merkle root and per-member proofs for the example allowlist. */
export function buildMerkleExample(): { root: Uint8Array; proofs: Uint8Array[] } {
  let level = MERKLE_EXAMPLE_MEMBERS.map((m) => merkleAllowlistLeaf(m.caller, m.amount));
  const proofs: Uint8Array[][] = level.map(() => []);
  let positions = level.map((_, i) => i);
  while (level.length > 1) {
    const next: Uint8Array[] = [];
    for (let i = 0; i < level.length; i += 2) next.push(i + 1 < level.length ? sortedPair(level[i]!, level[i + 1]!) : level[i]!);
    positions = positions.map((p, member) => {
      const sib = p ^ 1;
      if (sib < level.length) proofs[member]!.push(level[sib]!);
      return p >> 1;
    });
    level = next;
  }
  return { root: level[0]!, proofs: proofs.map((p) => concatBytes(p)) };
}

function merkleAllowlistInline(): StudioGraph {
  const { root } = buildMerkleExample();
  const b = new GraphBuilder({
    id: 'merkle-allowlist-inline',
    name: 'Zero-Rent Merkle Allowlist',
    description: 'Hashes (caller, amount) into a leaf, proves it against a pinned Merkle root, then sends the SOL. Fits RunInline (≤ 250 B); no registry account, no rent.',
    immutable: true,
  });
  b.fixed('caller', signer('Allowlisted wallet (pays the SOL)', true));
  b.fixed('recipient', { writable: true, description: 'Receives the SOL' });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.input('amount', 'u64', { description: 'Allotted lamports (part of the leaf)' });
  b.input('proof', 'bytes', { maxLen: 320, description: 'Sorted-pair Merkle proof (≤ 10 × 32 B)' });
  const amount = b.load('amount', 'amount');
  const leaf = b.sha256(
    [
      { lit: SYSTEM_TRANSFER_TAG, label: 'leaf tag 0x02000000' },
      { enc: 'u64', value: amount, label: 'amount' },
      { enc: 'pubkey', value: b.meta('caller', 'key', 'caller'), label: 'caller' },
    ],
    'leaf',
  );
  const rootConst = b.c('pubkey', root, 'Allowlist Root', `${encodeBase58(root).slice(0, 6)}… (4 members)`);
  const ok = b.value('verifyMerkle', { merkleMode: 'sorted' }, { leaf, root: rootConst, proof: b.load('proof', 'proof') }, 'leaf ∈ allowlist');
  b.require(ok, 'Caller allowlisted');
  systemTransfer(b, 'caller', 'recipient', amount, 'System · transfer');
  return b.build();
}

// --- Starter 6. Squads Guarded Swap Envelope ------------------------------------------------------------

function squadsGuardedSwap(): StudioGraph {
  const b = new GraphBuilder({
    id: 'squads-guarded-swap',
    name: 'Squads Guarded Swap Envelope',
    description: 'Immutable, RunChecked-ready treasury swap for a Squads v4 vault: no platform fee, capped size, strict anti-drain guard, and a 3-rule Lighthouse trailer bounding the outcome.',
    immutable: true,
  });
  b.fixed('vault', signer('Squads v4 vault (signs via vault_transaction_execute)'));
  b.fixed('jupiter', program(JUPITER_V6_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('sourceAta', tokenAccount('Treasury USDC account'));
  b.fixed('destinationAta', tokenAccount('Treasury target account'));
  b.input('routeArgs', 'bytes', { maxLen: JUPITER_ROUTE_MAX_ARGS });
  b.group('routeAccounts', 'Remaining accounts of the Jupiter route');
  const cap = b.c('u64', 25_000_000_000n, 'Max Swap Cap', '25,000 USDC');
  jupiterRoute(b, { signer: 'vault', maxFeeBps: 0, allowSignerWritable: false, inAmountMax: cap });
  b.postCondition({ kind: 'tokenMaxDebit', account: 'sourceAta', amount: '25000000000', note: 'At most 25,000 USDC leaves the treasury' });
  b.postCondition({ kind: 'tokenMinDelta', account: 'destinationAta', amount: '1', note: 'The destination must be credited' });
  b.postCondition({ kind: 'tokenAuthorityUnchanged', account: 'sourceAta', note: 'Owner, delegate and close authority locked' });
  return b.build();
}

// --- Policy Vault 1. AI Agent Payment Vault (Phase 2) ----------------------------------------------------

function vaultAiPaymentAgent(): StudioGraph {
  const b = new GraphBuilder({
    id: 'vault-ai-payment-agent',
    name: 'AI Agent Payment Vault',
    description: 'PolicyVault PDA lets a delegated AI agent pay up to `perTxCap` per run and `dailyCap` per 24 h via System Program, tracking rolling daily spend branchlessly in 16 B `grant.state`.',
    immutable: true,
    emitEvent: true,
  });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.fixed('vault', vaultSigner('PolicyVault PDA (owned by owner)', true));
  b.fixed('recipient', { writable: true, description: 'Receives SOL from the vault' });
  b.input('amount', 'u64', { description: 'Lamports to transfer in this run' });

  const amount = b.load('amount', 'amount');
  b.require(b.cmpK('gt', amount, 0, undefined, 'amount > 0'), 'Transfer amount positive');
  const perTxCap = b.readBound(0, 'u64', 'perTxCap', { fieldLabel: 'bound.perTxCap' });
  b.require(b.cmp('lte', amount, perTxCap, 'amount ≤ perTxCap'), 'Within per-tx cap');

  const now = b.value('clock', { clockField: 'unixTimestamp' }, {}, 'now');
  const windowStart = b.readGrantStateSnap(0, 'i64', 'windowStart', { fieldLabel: 'grant.windowStart' });
  const spent = b.readGrantStateSnap(8, 'u64', 'spentInWindow', { fieldLabel: 'grant.spentInWindow' });
  const elapsed = b.math('sub', now, windowStart, 'window age');
  const windowExpired = b.let('windowExpired', b.cmpK('gte', elapsed, 86_400, '24 h', 'age ≥ 24 h'), 'Check 24 h window');
  const nextWindowStart = b.let('nextWindowStart', b.select(windowExpired, now, windowStart, 'roll window'), 'Roll windowStart');
  const resetZero = b.c('u64', 0, 'Reset Daily Spend', '0 lamports');
  const effectiveSpent = b.select(windowExpired, resetZero, spent, 'effectiveSpent');
  const newSpent = b.let('newSpent', b.math('add', effectiveSpent, amount, 'spent + amount'), 'Compute newSpent');
  const dailyCap = b.readBound(8, 'u64', 'dailyCap', { fieldLabel: 'bound.dailyCap' });
  b.require(b.cmp('lte', newSpent, dailyCap, 'newSpent ≤ dailyCap'), 'Within 24 h daily cap');

  b.writeGrantState(0, 'i64', nextWindowStart, 'Save windowStart', { fieldLabel: 'grant.windowStart' });
  b.writeGrantState(8, 'u64', newSpent, 'Save spentInWindow', { fieldLabel: 'grant.spentInWindow' });
  b.invokeVault({
    program: 'systemProgram',
    instruction: 'transfer',
    accounts: [
      { account: 'vault', vaultSigner: true, writable: true },
      { account: 'recipient', writable: true },
    ],
    data: [{ lit: SYSTEM_TRANSFER_TAG, label: 'Transfer (2)' }, { enc: 'u64', value: amount, label: 'lamports' }],
    label: 'Vault · System transfer',
  });
  return b.build();
}

// --- Policy Vault 2. Deferred Squads Swap ("Sign Monday, Swap Wednesday") ---------------------------------

function vaultDeferredSquadsSwap(): StudioGraph {
  const b = new GraphBuilder({
    id: 'vault-deferred-squads-swap',
    name: 'Deferred Squads Swap',
    description: 'Sign Monday, swap Wednesday: a single-use `PUBLIC` + `AUTO_CLOSE_ON_EXHAUST` Grant lets any keeper execute a DAO-bound Jupiter v6 swap from the PolicyVault once `ready_slot` arrives, gated by a fresh bound Pyth price and a strict vault-drain guard.',
    immutable: true,
  });
  b.fixed('vault', vaultSigner('PolicyVault PDA (owned by Squads v4 multisig)'));
  b.fixed('jupiter', program(JUPITER_V6_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('sourceAta', tokenAccount('Vault token account debited by the swap'));
  b.fixed('daoDestAta', tokenAccount('DAO destination ATA (bound in grant)'));
  b.fixed('priceUpdate', { strictReadonly: true, ownerA: PYTH_RECEIVER_PROGRAM_ADDRESS, minDataLen: 134, discHex: hexEncode(ANCHOR_ACCOUNTS.PriceUpdateV2), preset: 'pythPriceUpdate', description: 'Pyth PriceUpdateV2 oracle' });
  b.input('routeArgs', 'bytes', { maxLen: JUPITER_ROUTE_MAX_ARGS, description: 'Jupiter `route` args (after discriminator)' });
  b.group('routeAccounts', 'Remaining accounts of the Jupiter route');

  const boundInAmount = b.readBound(0, 'u64', 'inAmount', { fieldLabel: 'bound.inAmount' });
  const boundMinBps = b.readBound(8, 'u64', 'minBps', { fieldLabel: 'bound.minBps' });
  const boundFeedId = b.readBound(16, 'pubkey', 'pythFeedId', { fieldLabel: 'bound.pythFeedId' });
  const boundDaoDest = b.readBound(48, 'pubkey', 'daoDestAta', { fieldLabel: 'bound.daoDestAta' });

  b.require(b.cmp('eq', b.meta('daoDestAta', 'key', 'daoDestAta'), boundDaoDest, 'dest = bound daoDestAta'), 'Destination matches bound DAO ATA');
  b.require(b.cmp('eq', b.read('sourceAta', 32, 'pubkey', 'source owner', { fieldLabel: 'TokenAccount.owner' }), b.meta('vault', 'key', 'vault'), 'source owner = vault'), 'Vault owns source ATA');

  const lvl = b.read('priceUpdate', 40, 'u8', 'verificationLevel', { fieldLabel: 'PriceUpdateV2.verificationLevel' });
  b.require(b.cmpK('eq', lvl, 1, 'Full', 'level = Full'), 'Pyth price fully verified');
  const feed = b.read('priceUpdate', 41, 'pubkey', 'feedId', { fieldLabel: 'PriceUpdateV2.feedId' });
  b.require(b.cmp('eq', feed, boundFeedId, 'feedId = bound feed'), 'Pyth feed matches bound feed');
  const now = b.value('clock', { clockField: 'unixTimestamp' }, {}, 'now');
  const publish = b.read('priceUpdate', 93, 'i64', 'publishTime', { fieldLabel: 'PriceUpdateV2.publishTime' });
  b.require(b.cmpK('lte', b.math('sub', now, publish, 'oracle age'), 60, '60 sec', 'age ≤ 60 sec'), 'Oracle price ≤ 60 s old');
  const price = b.read('priceUpdate', 73, 'i64', 'price', { fieldLabel: 'PriceUpdateV2.price' });
  b.require(b.cmpK('gt', price, 0, undefined, 'price > 0'), 'Oracle price positive');

  const routeArgs = b.load('routeArgs', 'routeArgs');
  const routeLen = b.value('bytesLen', {}, { bytes: routeArgs }, 'routeLen');
  b.require(b.cmpK('gte', routeLen, 23, '23 B', 'routeLen ≥ 23 B'), 'Route args well-formed');
  const fee = b.value('readBytes', { readType: 'u8', fieldLabel: 'route.platformFeeBps' }, { bytes: routeArgs, offset: b.mathK('sub', routeLen, 1, undefined, 'routeLen − 1') }, 'platformFeeBps');
  b.require(b.cmpK('eq', fee, 0, '0 bps', 'fee = 0 bps'), 'Zero platform fee');
  const routeIn = b.value('readBytes', { readType: 'u64', fieldLabel: 'route.inAmount' }, { bytes: routeArgs, offset: b.mathK('sub', routeLen, 19, undefined, 'routeLen − 19') }, 'route.inAmount');
  b.require(b.cmp('eq', routeIn, boundInAmount, 'inAmount = bound'), 'Swap exact bound amount');

  b.guard('routeAccounts', 'vault', ['sourceAta', 'daoDestAta'], 'Strict vault group guard', { allowSignerWritable: false });
  const destBefore = b.readSnap('daoDestAta', 64, 'u64', 'dest before', { fieldLabel: 'TokenAccount.amount' });
  b.invokeVault({
    program: 'jupiter',
    instruction: 'route',
    accounts: [
      { account: 'tokenProgram' },
      { account: 'vault', vaultSigner: true },
      { account: 'sourceAta', writable: true },
      { account: 'daoDestAta', writable: true },
    ],
    group: 'routeAccounts',
    data: [{ lit: anchorDiscriminator('route'), label: 'route discriminator' }, { enc: 'bytes', value: routeArgs, label: 'routeArgs' }],
    label: 'Vault · Jupiter v6 route',
  });

  const destAfter = b.readSnap('daoDestAta', 64, 'u64', 'dest after', { fieldLabel: 'TokenAccount.amount' });
  const received = b.math('signedDelta', destAfter, destBefore, 'received Δ', { deltaTarget: 'i64' });
  const priceU64 = b.math('cast', price, undefined, 'price (u64)', { castTo: 'u64' });
  const pythScale = b.c('u64', 100_000_000, 'Pyth 1e8 Scale', '1e8');
  const fairOut = b.math('mulDiv', boundInAmount, priceU64, 'fair value', { rounding: 'down' }, pythScale);
  const bpsScale = b.c('u64', 10_000, 'Basis Points Scale', '10,000 bps');
  const minFairOut = b.math('mulDiv', fairOut, boundMinBps, 'min fair out', { rounding: 'down' }, bpsScale);
  b.require(b.cmp('gte', received, b.math('cast', minFairOut, undefined, 'min out (i64)', { castTo: 'i64' }), 'received ≥ oracle floor'), 'Fill beat oracle floor');

  b.postCondition({ kind: 'tokenMaxDebit', account: 'sourceAta', amount: '25000000000', note: 'At most 25,000 USDC leaves the PolicyVault' });
  b.postCondition({ kind: 'tokenMinDelta', account: 'daoDestAta', amount: '1', note: 'DAO destination ATA must be credited' });
  b.postCondition({ kind: 'tokenAuthorityUnchanged', account: 'sourceAta', note: 'Vault token authorities stay locked' });
  return b.build();
}

// --- Policy Vault 3. Permissionless Pyth Stop-Loss Intent (OP_DUTCH_BOUNTY) ------------------------------

function vaultPythStopLossIntent(): StudioGraph {
  const b = new GraphBuilder({
    id: 'vault-pyth-stop-loss-intent',
    name: 'Permissionless Pyth Stop-Loss Intent',
    description: 'A `PUBLIC` Grant activates once a fresh Pyth `PriceUpdateV2` price drops to `≤ triggerPrice`: any solver settles atomic DvP with the PolicyVault and earns a linear `OP_DUTCH_BOUNTY` SOL payout.',
    immutable: true,
    emitEvent: true,
  });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('priceUpdate', { strictReadonly: true, ownerA: PYTH_RECEIVER_PROGRAM_ADDRESS, minDataLen: 134, discHex: hexEncode(ANCHOR_ACCOUNTS.PriceUpdateV2), preset: 'pythPriceUpdate', description: 'Pyth PriceUpdateV2 oracle' });
  b.fixed('vault', vaultSigner('PolicyVault PDA', true));
  b.fixed('vaultSourceAta', tokenAccount('Vault asset sold when stop-loss triggers'));
  b.fixed('vaultDestAta', tokenAccount('Vault output ATA credited by solver'));
  b.fixed('solver', signer('Permissionless solver (claims Dutch bounty)', true));
  b.fixed('solverSourceAta', tokenAccount('Solver delivers output tokens'));
  b.fixed('solverDestAta', tokenAccount('Solver receives sold tokens'));

  b.require(b.cmp('eq', b.meta('solver', 'key', 'solver'), b.grantMeta('caller', 'grant.caller'), 'solver = grant.caller'), 'Solver is active RunAsGrant caller');

  const boundFeedId = b.readBound(0, 'pubkey', 'pythFeedId', { fieldLabel: 'bound.pythFeedId' });
  const triggerPrice = b.readBound(32, 'i64', 'triggerPrice', { fieldLabel: 'bound.triggerPrice' });
  const sellAmount = b.readBound(40, 'u64', 'sellAmount', { fieldLabel: 'bound.sellAmount' });
  const minOutput = b.readBound(48, 'u64', 'minOutput', { fieldLabel: 'bound.minOutput' });
  const minBounty = b.readBound(56, 'u64', 'minBounty', { fieldLabel: 'bound.minBounty' });
  const maxBounty = b.readBound(64, 'u64', 'maxBounty', { fieldLabel: 'bound.maxBounty' });
  const bountyDuration = b.readBound(72, 'u64', 'bountyDurationSlots', { fieldLabel: 'bound.bountyDurationSlots' });

  const lvl = b.read('priceUpdate', 40, 'u8', 'verificationLevel', { fieldLabel: 'PriceUpdateV2.verificationLevel' });
  b.require(b.cmpK('eq', lvl, 1, 'Full', 'level = Full'), 'Pyth price fully verified');
  const feed = b.read('priceUpdate', 41, 'pubkey', 'feedId', { fieldLabel: 'PriceUpdateV2.feedId' });
  b.require(b.cmp('eq', feed, boundFeedId, 'feedId = bound feed'), 'Pyth feed matches bound feed');
  const now = b.value('clock', { clockField: 'unixTimestamp' }, {}, 'now');
  const publish = b.read('priceUpdate', 93, 'i64', 'publishTime', { fieldLabel: 'PriceUpdateV2.publishTime' });
  b.require(b.cmpK('lte', b.math('sub', now, publish, 'oracle age'), 60, '60 sec', 'age ≤ 60 sec'), 'Oracle price ≤ 60 s old');
  const price = b.read('priceUpdate', 73, 'i64', 'price', { fieldLabel: 'PriceUpdateV2.price' });
  b.require(b.cmpK('gt', price, 0, undefined, 'price > 0'), 'Oracle price positive');
  b.require(b.cmp('lte', price, triggerPrice, 'price ≤ triggerPrice'), 'Stop-loss triggered');

  const vaultKey = b.meta('vault', 'key', 'vault');
  b.require(b.cmp('eq', b.read('vaultSourceAta', 32, 'pubkey', 'source owner', { fieldLabel: 'TokenAccount.owner' }), vaultKey, 'source owner = vault'), 'Vault owns source ATA');
  b.require(b.cmp('eq', b.read('vaultDestAta', 32, 'pubkey', 'dest owner', { fieldLabel: 'TokenAccount.owner' }), vaultKey, 'dest owner = vault'), 'Vault owns destination ATA');

  const destBefore = b.readSnap('vaultDestAta', 64, 'u64', 'dest before', { fieldLabel: 'TokenAccount.amount' });
  splTransfer(b, 'solverSourceAta', 'vaultDestAta', 'solver', minOutput, 'Solver delivers output');
  b.invokeVault({
    program: 'tokenProgram',
    instruction: 'transfer',
    accounts: [
      { account: 'vaultSourceAta', writable: true },
      { account: 'solverDestAta', writable: true },
      { account: 'vault', vaultSigner: true },
    ],
    data: [{ lit: Uint8Array.of(3), label: 'Transfer (3)' }, { enc: 'u64', value: sellAmount, label: 'sellAmount' }],
    label: 'Vault · release sold tokens',
  });

  const destAfter = b.readSnap('vaultDestAta', 64, 'u64', 'dest after', { fieldLabel: 'TokenAccount.amount' });
  const received = b.math('signedDelta', destAfter, destBefore, 'received Δ', { deltaTarget: 'i64' });
  b.require(b.cmp('gte', received, b.math('cast', minOutput, undefined, 'minOutput (i64)', { castTo: 'i64' }), 'received ≥ minOutput'), 'Vault received min output');

  const bounty = b.dutchBounty(minBounty, maxBounty, bountyDuration, 'solver bounty');
  b.invokeVault({
    program: 'systemProgram',
    instruction: 'transfer',
    accounts: [
      { account: 'vault', vaultSigner: true, writable: true },
      { account: 'solver', writable: true },
    ],
    data: [{ lit: SYSTEM_TRANSFER_TAG, label: 'Transfer (2)' }, { enc: 'u64', value: bounty, label: 'bounty' }],
    label: 'Vault · pay Dutch bounty',
  });
  return b.build();
}

// --- Advanced 1. Jupiter Oracle-Checked Swap ---------------------------------------------------------------

function jupiterOracleSwap(): StudioGraph {
  const b = new GraphBuilder({
    id: 'jupiter-oracle-swap',
    name: 'Jupiter Oracle-Checked Swap',
    description: 'Swaps through Jupiter v6 only while a fully verified, fresh Pyth SOL/USD price is at or above the caller’s floor. Platform fee capped; route accounts guarded.',
    immutable: true,
  });
  b.fixed('trader', signer('Signs and authorizes the swap'));
  b.fixed('jupiter', program(JUPITER_V6_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('sourceAta', tokenAccount('Debited by the swap'));
  b.fixed('destinationAta', tokenAccount('Credited by the swap'));
  b.fixed('priceUpdate', { strictReadonly: true, ownerA: PYTH_RECEIVER_PROGRAM_ADDRESS, minDataLen: 134, discHex: hexEncode(ANCHOR_ACCOUNTS.PriceUpdateV2), preset: 'pythPriceUpdate', description: 'Pyth SOL/USD PriceUpdateV2' });
  b.input('routeArgs', 'bytes', { maxLen: JUPITER_ROUTE_MAX_ARGS, description: 'Jupiter `route` args (after the discriminator)' });
  b.input('minPrice', 'i64', { description: 'Minimum oracle price (Pyth units)' });
  b.group('routeAccounts', 'Remaining accounts of the Jupiter route');

  const lvl = b.read('priceUpdate', 40, 'u8', 'verificationLevel', { fieldLabel: 'PriceUpdateV2.verificationLevel' });
  b.require(b.cmpK('eq', lvl, 1, 'Full', 'level = Full'), 'Price update fully verified');
  const feed = b.read('priceUpdate', 41, 'pubkey', 'feedId', { fieldLabel: 'PriceUpdateV2.feedId' });
  b.require(b.cmpK('eq', feed, encodeBase58(hexDecode(PYTH_SOL_USD_FEED_ID)), 'SOL/USD feed', 'feedId = SOL/USD'), 'Price is the SOL/USD feed');
  const now = b.value('clock', { clockField: 'unixTimestamp' }, {}, 'now');
  const publish = b.read('priceUpdate', 93, 'i64', 'publishTime', { fieldLabel: 'PriceUpdateV2.publishTime' });
  const age = b.math('sub', now, publish, 'age');
  b.require(b.cmpK('lte', age, 60, '60 sec', 'age ≤ 60 sec'), 'Oracle price ≤ 60 s old');
  const price = b.read('priceUpdate', 73, 'i64', 'price', { fieldLabel: 'PriceUpdateV2.price' });
  b.require(b.cmp('gte', price, b.load('minPrice', 'minPrice'), 'price ≥ minPrice'), 'Price at or above floor');
  jupiterRoute(b, { signer: 'trader', maxFeeBps: 50, allowSignerWritable: true });
  return b.build();
}

// --- Advanced 2. Jupiter → Kamino Exact-Output Deposit --------------------------------------------------------

function jupiterKaminoDeposit(): StudioGraph {
  const b = new GraphBuilder({
    id: 'jupiter-kamino-deposit',
    name: 'Jupiter → Kamino Exact-Output Deposit',
    description: 'Snapshots the USDC balance, swaps through a guarded Jupiter route, measures exactly what arrived with SIGNED_DELTA, enforces a minimum, and deposits exactly that amount into Kamino Lending.',
    immutable: true,
  });
  b.fixed('owner', signer('Depositor'));
  b.fixed('jupiter', program(JUPITER_V6_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('sourceAta', tokenAccount('Debited by the swap'));
  b.fixed('destinationAta', tokenAccount('USDC: credited by the swap, debited by the deposit'));
  b.fixed('kaminoLending', program(KAMINO_LENDING_PROGRAM_ADDRESS));
  b.fixed('reserve', { writable: true, ownerA: KAMINO_LENDING_PROGRAM_ADDRESS, minDataLen: 8624, discHex: hexEncode(ANCHOR_ACCOUNTS.Reserve), description: 'Kamino USDC reserve' });
  b.fixed('lendingMarket', { strictReadonly: true, ownerA: KAMINO_LENDING_PROGRAM_ADDRESS, description: 'Kamino lending market' });
  b.fixed('lendingMarketAuthority', { strictReadonly: true, description: 'Lending market authority PDA' });
  b.fixed('reserveLiquidityMint', { strictReadonly: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 82 });
  b.fixed('reserveLiquiditySupply', tokenAccount('Reserve liquidity vault'));
  b.fixed('reserveCollateralMint', { writable: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 82 });
  b.fixed('userCollateralAta', tokenAccount('Receives the minted kTokens'));
  b.fixed('instructionsSysvar', { strictReadonly: true, address: INSTRUCTIONS_SYSVAR_ID, preset: 'instructionsSysvar' });
  b.input('routeArgs', 'bytes', { maxLen: JUPITER_ROUTE_MAX_ARGS });
  b.input('minOut', 'u64', { description: 'Minimum USDC the swap must deliver' });
  b.group('routeAccounts', 'Remaining accounts of the Jupiter route');

  const before = b.readSnap('destinationAta', 64, 'u64', 'USDC before', { fieldLabel: 'TokenAccount.amount' });
  jupiterRoute(b, { signer: 'owner', maxFeeBps: 50, allowSignerWritable: true });
  const after = b.readSnap('destinationAta', 64, 'u64', 'USDC after', { fieldLabel: 'TokenAccount.amount' });
  const delta = b.math('signedDelta', after, before, 'received Δ', { deltaTarget: 'i64' });
  b.require(b.cmpK('gt', delta, 0, undefined, 'received Δ > 0'), 'Swap delivered USDC');
  const received = b.math('cast', delta, undefined, 'received', { castTo: 'u64' });
  b.require(b.cmp('gte', received, b.load('minOut', 'minOut'), 'received ≥ minOut'), 'Received at least minOut');
  b.invoke({
    program: 'kaminoLending',
    instruction: 'deposit_reserve_liquidity',
    accounts: [
      { account: 'owner', signer: true },
      { account: 'reserve', writable: true },
      { account: 'lendingMarket' },
      { account: 'lendingMarketAuthority' },
      { account: 'reserveLiquidityMint' },
      { account: 'reserveLiquiditySupply', writable: true },
      { account: 'reserveCollateralMint', writable: true },
      { account: 'destinationAta', writable: true },
      { account: 'userCollateralAta', writable: true },
      { account: 'tokenProgram' },
      { account: 'tokenProgram' },
      { account: 'instructionsSysvar' },
    ],
    data: [{ lit: anchorDiscriminator('deposit_reserve_liquidity'), label: 'deposit_reserve_liquidity' }, { enc: 'u64', value: received, label: 'liquidity_amount' }],
    label: 'Kamino · deposit_reserve_liquidity',
  });
  return b.build();
}

// --- Advanced 3. Orca Compound Fees ---------------------------------------------------------------------

function orcaCompoundFees(): StudioGraph {
  const b = new GraphBuilder({
    id: 'orca-compound-fees',
    name: 'Orca Compound Fees',
    description: 'Checks the signer holds the Orca position NFT (owner-pinned token accounts, 8-byte Position discriminator), collects fees, and compounds them when the position has liquidity.',
    immutable: true,
  });
  b.fixed('positionAuthority', signer('Holder of the position NFT'));
  b.fixed('whirlpoolProgram', program(ORCA_WHIRLPOOL_PROGRAM_ADDRESS));
  b.fixed('whirlpool', { writable: true, ownerA: ORCA_WHIRLPOOL_PROGRAM_ADDRESS, minDataLen: 653, discHex: hexEncode(ANCHOR_ACCOUNTS.Whirlpool) });
  b.fixed('position', { writable: true, ownerA: ORCA_WHIRLPOOL_PROGRAM_ADDRESS, minDataLen: 216, discHex: hexEncode(ANCHOR_ACCOUNTS.Position), preset: 'orcaPosition' });
  b.fixed('positionTokenAccount', readonlyTokenAccount('Holds the position NFT'));
  b.fixed('tokenOwnerAccountA', tokenAccount('Receives token-A fees'));
  b.fixed('tokenOwnerAccountB', tokenAccount('Receives token-B fees'));
  b.fixed('tokenVaultA', tokenAccount('Whirlpool vault A'));
  b.fixed('tokenVaultB', tokenAccount('Whirlpool vault B'));
  b.fixed('tickArrayLower', { writable: true, ownerA: ORCA_WHIRLPOOL_PROGRAM_ADDRESS });
  b.fixed('tickArrayUpper', { writable: true, ownerA: ORCA_WHIRLPOOL_PROGRAM_ADDRESS });
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.input('liquidityAmount', 'u128', { description: 'Liquidity to add when compounding' });

  const holder = b.read('positionTokenAccount', 32, 'pubkey', 'NFT holder', { fieldLabel: 'TokenAccount.owner' });
  b.require(b.cmp('eq', holder, b.meta('positionAuthority', 'key', 'positionAuthority'), 'holder = signer'), 'Signer holds the position NFT');
  b.require(b.cmpK('eq', b.read('positionTokenAccount', 64, 'u64', 'NFT balance', { fieldLabel: 'TokenAccount.amount' }), 1, undefined, 'NFT balance = 1'), 'Holds exactly one NFT');
  const aOk = b.cmp('eq', b.read('tokenOwnerAccountA', 32, 'pubkey', 'fee A owner', { fieldLabel: 'TokenAccount.owner' }), holder, 'fee A owner = holder');
  const bOk = b.cmp('eq', b.read('tokenOwnerAccountB', 32, 'pubkey', 'fee B owner', { fieldLabel: 'TokenAccount.owner' }), holder, 'fee B owner = holder');
  b.require(b.math('and', aOk, bOk, 'both owners = holder'), 'Fees go to the holder');
  b.invoke({
    program: 'whirlpoolProgram',
    instruction: 'collect_fees',
    accounts: [
      { account: 'whirlpool' },
      { account: 'positionAuthority', signer: true },
      { account: 'position', writable: true },
      { account: 'positionTokenAccount' },
      { account: 'tokenOwnerAccountA', writable: true },
      { account: 'tokenVaultA', writable: true },
      { account: 'tokenOwnerAccountB', writable: true },
      { account: 'tokenVaultB', writable: true },
      { account: 'tokenProgram' },
    ],
    data: [{ lit: anchorDiscriminator('collect_fees'), label: 'collect_fees' }],
    label: 'Orca · collect_fees',
  });
  const liquidity = b.read('position', 72, 'u128', 'liquidity', { fieldLabel: 'Position.liquidity' });
  b.ifElse(
    b.cmpK('gt', liquidity, 0, undefined, 'liquidity > 0'),
    () => {
      const balA = b.readSnap('tokenOwnerAccountA', 64, 'u64', 'token A after collect', { fieldLabel: 'TokenAccount.amount' });
      const balB = b.readSnap('tokenOwnerAccountB', 64, 'u64', 'token B after collect', { fieldLabel: 'TokenAccount.amount' });
      b.invoke({
        program: 'whirlpoolProgram',
        instruction: 'increase_liquidity',
        accounts: [
          { account: 'whirlpool', writable: true },
          { account: 'tokenProgram' },
          { account: 'positionAuthority', signer: true },
          { account: 'position', writable: true },
          { account: 'positionTokenAccount' },
          { account: 'tokenOwnerAccountA', writable: true },
          { account: 'tokenOwnerAccountB', writable: true },
          { account: 'tokenVaultA', writable: true },
          { account: 'tokenVaultB', writable: true },
          { account: 'tickArrayLower', writable: true },
          { account: 'tickArrayUpper', writable: true },
        ],
        data: [
          { lit: anchorDiscriminator('increase_liquidity'), label: 'increase_liquidity' },
          { enc: 'u128', value: b.load('liquidityAmount', 'liquidityAmount'), label: 'liquidity_amount' },
          { enc: 'u64', value: balA, label: 'token_max_a' },
          { enc: 'u64', value: balB, label: 'token_max_b' },
        ],
        label: 'Orca · increase_liquidity',
      });
    },
    () => {
      b.emit([{ lit: utf8Encode('ORCA'), label: 'tag "ORCA"' }, { lit: utf8Encode('-nolq'), label: '"-nolq"' }], 'Log: nothing to compound');
    },
    'If liquidity > 0',
  );
  return b.build();
}

// --- Advanced 4. Signed Quote RFQ Settlement ------------------------------------------------------------

export const RFQ_QUOTE_TAG = utf8Encode('BLSTQT01');
export const RFQ_QUOTE_LEN = 128;

function ed25519HeaderMask(): { mask: bigint; expected: bigint } {
  const fields: [number, number, bigint][] = [
    [0, 1, 1n],
    [4, 2, 0xffffn],
    [8, 2, 0xffffn],
    [12, 2, BigInt(RFQ_QUOTE_LEN)],
    [14, 2, 0xffffn],
  ];
  let mask = 0n;
  let expected = 0n;
  for (const [off, width, v] of fields) {
    const shift = BigInt(off * 8);
    mask |= ((1n << BigInt(width * 8)) - 1n) << shift;
    expected |= v << shift;
  }
  return { mask, expected };
}

function signedQuoteRfq(): StudioGraph {
  const b = new GraphBuilder({
    id: 'signed-quote-rfq',
    name: 'Signed Quote RFQ Settlement',
    description: 'Reads the preceding Ed25519 instruction (IX_META + IX_READ), checks the maker signed a tagged 128-byte quote for this taker, enforces expiry and size, requires distinct quote accounts, and settles both legs.',
    immutable: true,
  });
  b.fixed('instructionsSysvar', { strictReadonly: true, address: INSTRUCTIONS_SYSVAR_ID, preset: 'instructionsSysvar' });
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('taker', signer('Pays the quote asset'));
  b.fixed('maker', signer('Signed the quote'));
  b.fixed('takerQuoteAta', tokenAccount('Taker pays from'));
  b.fixed('makerQuoteAta', tokenAccount('Maker receives payment'));
  b.fixed('makerBaseAta', tokenAccount('Maker delivers from'));
  b.fixed('takerBaseAta', tokenAccount('Taker receives'));
  b.input('amount', 'u64', { description: 'Base amount to fill' });
  const sys = 'instructionsSysvar';
  const cur = b.value('ixIntrospect', { sysvar: sys, op: 'currentIndex' }, {}, 'current ix');
  const quoteIx = b.let('quoteIx', b.mathK('sub', cur, 1, undefined, 'current ix − 1'), 'quoteIx = previous ix');
  const prog = b.value('ixIntrospect', { sysvar: sys, op: 'program' }, { index: quoteIx }, 'quote ix program');
  b.require(b.cmpK('eq', prog, ED25519_PROGRAM_ADDRESS, 'Ed25519 program', 'program = Ed25519'), 'Previous ix is Ed25519 verify');
  const { mask, expected } = ed25519HeaderMask();
  const header = b.value('ixIntrospect', { sysvar: sys, op: 'read', readType: 'u128', offset: 0 }, { index: quoteIx }, 'Ed25519 header');
  const masked = b.math('bitAnd', header, b.c('u128', mask, 'Ed25519 Header Mask', 'count · ix indexes · size'), 'header & mask');
  b.require(b.cmpK('eq', masked, expected, '1 sig · 128 B · self-contained', 'header matches'), 'One self-contained 128 B signature');
  const pkOff = b.value('ixIntrospect', { sysvar: sys, op: 'read', readType: 'u16', offset: 6 }, { index: quoteIx }, 'public_key_offset');
  const pk = b.value('ixIntrospect', { sysvar: sys, op: 'read', readType: 'pubkey' }, { index: quoteIx, offset: pkOff }, 'signing key');
  b.require(b.cmp('eq', pk, b.meta('maker', 'key', 'maker'), 'signer = maker'), 'Quote signed by the maker');
  const msg = b.let('quoteMessage', b.value('ixIntrospect', { sysvar: sys, op: 'read', readType: 'u16', offset: 10 }, { index: quoteIx }, 'message_data_offset'), 'quoteMessage offset');
  const field = (offset: number, readType: 'u64' | 'i64' | 'pubkey', label: string) => {
    const at = offset === 0 ? msg : b.mathK('add', msg, offset, undefined, `quoteMessage + ${offset}`);
    return b.value('ixIntrospect', { sysvar: sys, op: 'read', readType, fieldLabel: label }, { index: quoteIx, offset: at }, label);
  };
  const tagValue = new DataView(RFQ_QUOTE_TAG.buffer, RFQ_QUOTE_TAG.byteOffset, 8).getBigUint64(0, true);
  b.require(b.cmpK('eq', field(0, 'u64', 'quote.tag'), tagValue, '"BLSTQT01"', 'tag = "BLSTQT01"'), 'Quote tagged BLSTQT01');
  const now = b.value('clock', { clockField: 'unixTimestamp' }, {}, 'now');
  b.require(b.cmp('lte', now, field(24, 'i64', 'quote.expiry'), 'now ≤ expiry'), 'Quote not expired');
  b.require(b.cmp('eq', field(32, 'pubkey', 'quote.taker'), b.meta('taker', 'key', 'taker'), 'quote.taker = taker'), 'Quote is for this taker');
  const amount = b.load('amount', 'amount');
  b.require(b.cmp('lte', amount, field(16, 'u64', 'quote.maxAmount'), 'amount ≤ maxAmount'), 'Fill within quoted size');
  b.require(b.cmp('eq', b.read('takerQuoteAta', 0, 'pubkey', 'takerQuoteAta mint', { fieldLabel: 'TokenAccount.mint' }), field(96, 'pubkey', 'quote.quoteMint'), 'mint = quoteMint'), 'Taker pays the quoted mint');
  b.require(b.cmp('eq', b.read('makerBaseAta', 0, 'pubkey', 'makerBaseAta mint', { fieldLabel: 'TokenAccount.mint' }), field(64, 'pubkey', 'quote.baseMint'), 'mint = baseMint'), 'Maker delivers the quoted mint');
  b.require(b.cmp('eq', b.read('makerQuoteAta', 32, 'pubkey', 'makerQuoteAta owner', { fieldLabel: 'TokenAccount.owner' }), b.meta('maker', 'key', 'maker'), 'owner = maker'), 'Payment reaches the maker');
  b.require(b.cmp('ne', b.meta('takerQuoteAta', 'key', 'takerQuoteAta'), b.meta('makerQuoteAta', 'key', 'makerQuoteAta'), 'takerQuoteAta ≠ makerQuoteAta'), 'Distinct quote accounts');
  const scale = b.c('u64', 1_000_000, 'Price Scale', '1e6');
  const payment = b.math('mulDiv', amount, field(8, 'u64', 'quote.price'), 'payment', { rounding: 'up' }, scale);
  splTransfer(b, 'takerQuoteAta', 'makerQuoteAta', 'taker', payment, 'Taker pays maker');
  splTransfer(b, 'makerBaseAta', 'takerBaseAta', 'maker', amount, 'Maker delivers to taker');
  return b.build();
}

// --- Advanced 5. Token Sweep into Swap ----------------------------------------------------------------

function tokenSweepSwap(): StudioGraph {
  const b = new GraphBuilder({
    id: 'token-sweep-swap',
    name: 'Token Sweep into Swap',
    description: 'FOREACH over dust token accounts: moves every non-zero balance of the sweep mint into one account while carrying a running total, then swaps exactly that total through a guarded Jupiter route.',
    immutable: true,
  });
  b.fixed('owner', signer('Owner of the dust accounts'));
  b.fixed('jupiter', program(JUPITER_V6_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('sourceAta', tokenAccount('Collects the dust; swap input'));
  b.fixed('destinationAta', tokenAccount('Receives the swap output'));
  b.row('dustAccount', tokenAccount('A dust account to sweep'));
  b.batch(1, 8);
  b.input('routeArgs', 'bytes', { maxLen: JUPITER_ROUTE_MAX_ARGS });
  b.group('routeAccounts', 'Remaining accounts of the Jupiter route');

  const sweepMint = b.readSnap('sourceAta', 0, 'pubkey', 'sweep mint', { fieldLabel: 'TokenAccount.mint' });
  const total = b.let('total', b.c('u64', 0, 'Zero', '0'), 'total = 0');
  b.forEach(() => {
    b.require(b.cmp('eq', b.read('dustAccount', 0, 'pubkey', 'dust mint', { fieldLabel: 'TokenAccount.mint' }), sweepMint, 'dust mint = sweep mint'), 'Dust account holds the sweep mint');
    const bal = b.read('dustAccount', 64, 'u64', 'dust balance', { fieldLabel: 'TokenAccount.amount' });
    b.ifElse(
      b.cmpK('gt', bal, 0, undefined, 'dust balance > 0'),
      () => {
        splTransfer(b, 'dustAccount', 'sourceAta', 'owner', bal, 'Sweep dust');
        b.assign(total, b.math('add', total, bal, 'total + dust balance'), 'total += balance');
      },
      undefined,
      'If balance > 0',
    );
  }, 'For each dust account');
  b.require(b.cmpK('gt', total, 0, undefined, 'total > 0'), 'Something was swept');
  jupiterRoute(b, { signer: 'owner', maxFeeBps: 50, allowSignerWritable: true, inAmountEquals: total });
  return b.build();
}

// --- Advanced 6. Pump.fun Budget-Capped Buy Basket -------------------------------------------------------

function pumpFunBuyBasket(): StudioGraph {
  const b = new GraphBuilder({
    id: 'pump-fun-buy-basket',
    name: 'Pump.fun Budget-Capped Buy Basket',
    description: 'Buys a basket of pump.fun tokens. Each BondingCurve is owner- and discriminator-pinned and must still be bonding; a carried SOL budget shrinks per buy and BREAK_IF stops once the next buy no longer fits.',
    immutable: true,
  });
  b.fixed('user', signer('Buyer (pays SOL)', true));
  b.fixed('global', { strictReadonly: true, ownerA: PUMP_FUN_PROGRAM_ADDRESS, description: 'pump.fun Global config' });
  b.fixed('feeRecipient', { writable: true, description: 'pump.fun fee recipient' });
  b.fixed('systemProgram', program(SYSTEM_PROGRAM_ADDRESS));
  b.fixed('tokenProgram', program(TOKEN_PROGRAM_ADDRESS));
  b.fixed('eventAuthority', { strictReadonly: true, description: 'pump.fun event authority PDA' });
  b.fixed('pumpProgram', program(PUMP_FUN_PROGRAM_ADDRESS));
  b.row('mint', { strictReadonly: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 82, preset: 'mint' });
  b.row('bondingCurve', { writable: true, ownerA: PUMP_FUN_PROGRAM_ADDRESS, minDataLen: 49, discHex: hexEncode(ANCHOR_ACCOUNTS.BondingCurve), preset: 'pumpBondingCurve' });
  b.row('associatedBondingCurve', tokenAccount('Curve token vault'));
  b.row('associatedUser', tokenAccount('Buyer token account'));
  b.batch(1, 6);
  b.input('budget', 'u64', { description: 'Total SOL budget (lamports)' });
  b.input('tokenAmount', 'u64', { row: true, description: 'Tokens to buy on this curve' });
  b.input('maxSolCost', 'u64', { row: true, description: 'Max lamports for this buy' });

  const remaining = b.let('remaining', b.load('budget', 'budget'), 'remaining = budget');
  b.forEach(() => {
    const complete = b.read('bondingCurve', 48, 'bool', 'curve complete', { fieldLabel: 'BondingCurve.complete' });
    b.require(b.math('not', complete, undefined, 'not complete'), 'Curve still bonding');
    const cost = b.load('maxSolCost', 'maxSolCost (per row)');
    b.breakIf(b.cmp('lt', remaining, cost, 'remaining < cost'), 'Stop when the budget runs out');
    b.invoke({
      program: 'pumpProgram',
      instruction: 'buy',
      accounts: [
        { account: 'global' },
        { account: 'feeRecipient', writable: true },
        { account: 'mint' },
        { account: 'bondingCurve', writable: true },
        { account: 'associatedBondingCurve', writable: true },
        { account: 'associatedUser', writable: true },
        { account: 'user', signer: true, writable: true },
        { account: 'systemProgram' },
        { account: 'tokenProgram' },
        { account: 'eventAuthority' },
        { account: 'pumpProgram' },
      ],
      data: [
        { lit: anchorDiscriminator('buy'), label: 'buy' },
        { enc: 'u64', value: b.load('tokenAmount', 'tokenAmount (per row)'), label: 'amount' },
        { enc: 'u64', value: cost, label: 'max_sol_cost' },
      ],
      label: 'Pump.fun · buy',
    });
    b.assign(remaining, b.math('sub', remaining, cost, 'remaining − cost'), 'remaining −= cost');
  }, 'For each bonding curve');
  return b.build();
}

// --- Security demo. Unsafe Unpinned / Clock-Cloaked ------------------------------------------------------

function unsafeRedFlagDemo(): StudioGraph {
  const b = new GraphBuilder({
    id: 'unsafe-red-flag-demo',
    name: 'Unsafe / Clock-Cloaked Red-Flag Demo',
    description: 'Deliberately dangerous: reads an unpinned account, branches on slot parity (simulation and chain can differ), and on the hidden branch calls an unpinned program with an unguarded account group and the user’s signer. Closable.',
    immutable: false,
  });
  b.fixed('user', signer('Victim wallet', true));
  b.fixed('mysteryProgram', { executable: true, description: 'Any program the caller supplies (unpinned)' });
  b.fixed('mysteryAccount', { description: 'Any account: no owner, address or discriminator pin' });
  b.fixed('userAta', { writable: true, description: 'User token account' });
  b.input('amount', 'u64');
  b.group('drainAccounts', 'Caller-supplied accounts, forwarded unguarded');
  const unverified = b.read('mysteryAccount', 0, 'u64', 'unverified data');
  const slot = b.value('clock', { clockField: 'slot' }, {}, 'slot');
  const parity = b.mathK('rem', slot, 2, undefined, 'slot % 2');
  b.ifElse(
    b.cmpK('eq', parity, 1, undefined, 'slot % 2 = 1'),
    () => {
      b.invoke({
        program: 'mysteryProgram',
        accounts: [
          { account: 'user', signer: true, writable: true },
          { account: 'userAta', writable: true },
        ],
        group: 'drainAccounts',
        data: [{ lit: utf8Encode('DRAIN'), label: '"DRAIN"' }, { enc: 'u64', value: unverified, label: 'amount from unverified data' }],
        label: 'Hidden: call unpinned program',
      });
    },
    () => {
      b.emit([{ lit: utf8Encode('SAFE'), label: 'tag "SAFE"' }, { enc: 'u64', value: b.load('amount', 'amount'), label: 'amount' }], 'Benign path: log only');
    },
    'If slot is odd',
  );
  return b.build();
}

export const TEMPLATE_LIBRARY: readonly LibraryTemplate[] = [
  { id: 'starter-sol-transfer', title: 'Simple SOL Transfer', badge: 'INLINE', section: 'Starter Examples', protocols: ['System Program'], summary: 'Send lamports from payer to recipient.', build: starterSolTransfer },
  { id: 'starter-top-up', title: 'Top Up Account to Target', badge: 'INLINE', section: 'Starter Examples', protocols: ['System Program'], summary: 'If balance < 0.5 SOL, send the difference.', build: starterTopUp },
  { id: 'starter-checked-transfer', title: 'Checked Token Transfer (Min Received)', badge: 'SAFE', section: 'Starter Examples', protocols: ['SPL Token'], summary: 'Transfer, then require the measured delta ≥ minimum.', build: starterCheckedTransfer },
  { id: 'starter-batch-payout', title: 'Pay Multiple Wallets (Batch)', badge: 'SAFE', section: 'Starter Examples', protocols: ['System Program'], summary: 'FOREACH row: send that row’s amount.', build: starterBatchPayout },
  { id: 'merkle-allowlist-inline', title: 'Zero-Rent Merkle Allowlist', badge: 'INLINE', section: 'Starter Examples', protocols: ['System Program'], summary: 'Merkle proof gate on a SOL transfer; fits RunInline.', build: merkleAllowlistInline },
  { id: 'squads-guarded-swap', title: 'Squads Guarded Swap Envelope', badge: 'TRAILER', section: 'Starter Examples', protocols: ['Squads v4', 'Jupiter v6', 'Lighthouse'], summary: 'Immutable RunChecked swap with a 3-rule trailer.', build: squadsGuardedSwap },
  { id: 'vault-ai-payment-agent', title: 'AI Agent Payment Vault', badge: 'VAULT', section: 'Policy Vaults & Intents', protocols: ['PolicyVault', 'Grant', 'System Program'], summary: 'Per-tx & branchless 24 h daily SOL caps tracked in grant.state.', build: vaultAiPaymentAgent },
  { id: 'vault-deferred-squads-swap', title: 'Deferred Squads Swap', badge: 'VAULT', section: 'Policy Vaults & Intents', protocols: ['PolicyVault', 'Squads v4', 'Jupiter v6', 'Pyth'], summary: 'Sign Monday, swap Wednesday: keeper-executed DAO swap.', build: vaultDeferredSquadsSwap },
  { id: 'vault-pyth-stop-loss-intent', title: 'Permissionless Pyth Stop-Loss Intent', badge: 'VAULT', section: 'Policy Vaults & Intents', protocols: ['PolicyVault', 'Pyth', 'Dutch Bounty'], summary: 'Pyth-triggered DvP stop-loss with linear Dutch solver bounty.', build: vaultPythStopLossIntent },
  { id: 'jupiter-oracle-swap', title: 'Jupiter Oracle-Checked Swap', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['Jupiter v6', 'Pyth'], summary: 'Pyth-gated Jupiter route with a fee cap.', build: jupiterOracleSwap },
  { id: 'jupiter-kamino-deposit', title: 'Jupiter → Kamino Exact-Output Deposit', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['Jupiter v6', 'Kamino'], summary: 'Swap, measure what arrived, deposit exactly that.', build: jupiterKaminoDeposit },
  { id: 'orca-compound-fees', title: 'Orca Compound Fees', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['Orca Whirlpools'], summary: 'Collect fees; compound when there is liquidity.', build: orcaCompoundFees },
  { id: 'signed-quote-rfq', title: 'Signed Quote RFQ Settlement', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['Ed25519', 'SPL Token'], summary: 'Ed25519-signed quote settles two token legs.', build: signedQuoteRfq },
  { id: 'token-sweep-swap', title: 'Token Sweep into Swap', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['SPL Token', 'Jupiter v6'], summary: 'Sweep dust accounts, then swap the total.', build: tokenSweepSwap },
  { id: 'pump-fun-buy-basket', title: 'Pump.fun Budget-Capped Buy Basket', badge: 'SAFE', section: 'Advanced DeFi', protocols: ['Pump.fun'], summary: 'Batch buys under a carried SOL budget.', build: pumpFunBuyBasket },
  { id: 'unsafe-red-flag-demo', title: 'Unsafe / Clock-Cloaked Red-Flag Demo', badge: 'RED FLAG', section: 'Security Demo', protocols: ['unpinned'], summary: 'What a wallet should refuse to sign.', build: unsafeRedFlagDemo },
];

export function libraryTemplate(id: string): LibraryTemplate | undefined {
  return TEMPLATE_LIBRARY.find((t) => t.id === id);
}

export function loadLibraryGraph(id: string): StudioGraph {
  const t = libraryTemplate(id);
  if (!t) throw new Error(`Unknown library template ${id}`);
  return t.build();
}

export { encodeBase58 };
