/**
 * Known-Solana registry: program IDs, Anchor account & instruction discriminators, native
 * instruction tags and account field layouts used to turn raw `BVM2` reads and CPIs into crisp,
 * protocol-aware English. Offsets match `clients/js/examples/protocols/shared.ts`.
 */

import {
  ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
  BALLISTA_PROGRAM_ID,
  BPF_LOADER_UPGRADEABLE_ADDRESS,
  CLOCK_SYSVAR_ID,
  COMPUTE_BUDGET_PROGRAM_ADDRESS,
  ED25519_PROGRAM_ADDRESS,
  INSTRUCTIONS_SYSVAR_ID,
  JUPITER_V6_PROGRAM_ADDRESS,
  KAMINO_LENDING_PROGRAM_ADDRESS,
  MEMO_PROGRAM_ADDRESS,
  ORCA_WHIRLPOOL_PROGRAM_ADDRESS,
  PUMP_FUN_PROGRAM_ADDRESS,
  PYTH_RECEIVER_PROGRAM_ADDRESS,
  RENT_SYSVAR_ID,
  SQUADS_V4_PROGRAM_ADDRESS,
  SYSTEM_PROGRAM_ADDRESS,
  TOKEN_2022_PROGRAM_ADDRESS,
  TOKEN_PROGRAM_ADDRESS,
} from '../bvm2/constants.js';
import { anchorAccountDiscriminator, anchorDiscriminator, bytesEqual, encodeBase58, hexEncode } from '../bvm2/crypto.js';
import type { StudioAccount } from '../graph/types.js';

export interface KnownProgram {
  address: string;
  name: string;
  short: string;
  kind: 'native' | 'spl' | 'defi' | 'oracle' | 'sysvar' | 'precompile' | 'ballista' | 'multisig';
  description: string;
}

export const KNOWN_PROGRAMS: readonly KnownProgram[] = [
  { address: BALLISTA_PROGRAM_ID, name: 'Ballista', short: 'Ballista', kind: 'ballista', description: 'Ballista BVM2 template runtime (devnet pre-release, upgradeable).' },
  { address: SYSTEM_PROGRAM_ADDRESS, name: 'System Program', short: 'System', kind: 'native', description: 'Native SOL transfers and account creation.' },
  { address: BPF_LOADER_UPGRADEABLE_ADDRESS, name: 'BPF Loader Upgradeable', short: 'BPF Loader', kind: 'native', description: 'Upgradeable BPF program loader (v3).' },
  { address: TOKEN_PROGRAM_ADDRESS, name: 'SPL Token', short: 'SPL Token', kind: 'spl', description: 'Classic SPL token program.' },
  { address: TOKEN_2022_PROGRAM_ADDRESS, name: 'SPL Token-2022', short: 'Token-2022', kind: 'spl', description: 'Token extensions program.' },
  { address: ASSOCIATED_TOKEN_PROGRAM_ADDRESS, name: 'Associated Token Account Program', short: 'ATA', kind: 'spl', description: 'Creates associated token accounts.' },
  { address: MEMO_PROGRAM_ADDRESS, name: 'SPL Memo', short: 'Memo', kind: 'spl', description: 'Attaches UTF-8 memos.' },
  { address: INSTRUCTIONS_SYSVAR_ID, name: 'Instructions Sysvar', short: 'Instructions sysvar', kind: 'sysvar', description: 'Lets a program read sibling instructions in the same transaction.' },
  { address: CLOCK_SYSVAR_ID, name: 'Clock Sysvar', short: 'Clock', kind: 'sysvar', description: 'Slot / timestamp sysvar.' },
  { address: RENT_SYSVAR_ID, name: 'Rent Sysvar', short: 'Rent', kind: 'sysvar', description: 'Rent parameters sysvar.' },
  { address: ED25519_PROGRAM_ADDRESS, name: 'Ed25519 Signature Precompile', short: 'Ed25519', kind: 'precompile', description: 'Native Ed25519 signature verification precompile.' },
  { address: COMPUTE_BUDGET_PROGRAM_ADDRESS, name: 'Compute Budget', short: 'Compute Budget', kind: 'native', description: 'Compute unit limit / price.' },
  { address: JUPITER_V6_PROGRAM_ADDRESS, name: 'Jupiter Aggregator v6', short: 'Jupiter v6', kind: 'defi', description: 'DEX aggregator swap router.' },
  { address: PYTH_RECEIVER_PROGRAM_ADDRESS, name: 'Pyth Solana Receiver', short: 'Pyth Receiver', kind: 'oracle', description: 'Owns verified Pyth PriceUpdateV2 accounts.' },
  { address: KAMINO_LENDING_PROGRAM_ADDRESS, name: 'Kamino Lending', short: 'Kamino Lend', kind: 'defi', description: 'Kamino lending markets (reserves & obligations).' },
  { address: ORCA_WHIRLPOOL_PROGRAM_ADDRESS, name: 'Orca Whirlpools', short: 'Orca Whirlpool', kind: 'defi', description: 'Concentrated-liquidity AMM.' },
  { address: PUMP_FUN_PROGRAM_ADDRESS, name: 'Pump.fun', short: 'Pump.fun', kind: 'defi', description: 'Bonding-curve token launchpad.' },
  { address: SQUADS_V4_PROGRAM_ADDRESS, name: 'Squads v4 Multisig', short: 'Squads v4', kind: 'multisig', description: 'Smart-account multisig program.' },
];

const PROGRAM_BY_ADDRESS = new Map(KNOWN_PROGRAMS.map((p) => [p.address, p]));

export function knownProgram(address: string | Uint8Array | undefined): KnownProgram | undefined {
  if (!address) return undefined;
  return PROGRAM_BY_ADDRESS.get(typeof address === 'string' ? address : encodeBase58(address));
}

export function programName(address: string | Uint8Array | undefined): string | undefined {
  return knownProgram(address)?.name;
}

// --- Account field layouts --------------------------------------------------------------------------

export interface FieldLayout {
  name: string;
  offset: number;
  type: 'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bool' | 'bytes';
  length?: number;
  description: string;
}

export interface AccountLayout {
  key: string;
  name: string;
  /** Owning program(s) (base58). */
  owners: string[];
  /** Anchor discriminator (8 bytes) if any. */
  discriminator?: Uint8Array;
  minLength: number;
  fields: FieldLayout[];
  description: string;
}

export const ANCHOR_ACCOUNTS = {
  PriceUpdateV2: anchorAccountDiscriminator('PriceUpdateV2'),
  Position: anchorAccountDiscriminator('Position'),
  Whirlpool: anchorAccountDiscriminator('Whirlpool'),
  BondingCurve: anchorAccountDiscriminator('BondingCurve'),
  Reserve: anchorAccountDiscriminator('Reserve'),
  Obligation: anchorAccountDiscriminator('Obligation'),
  Global: anchorAccountDiscriminator('Global'),
} as const;

export const ACCOUNT_LAYOUTS: readonly AccountLayout[] = [
  {
    key: 'splTokenAccount',
    name: 'SPL Token Account',
    owners: [TOKEN_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS],
    minLength: 165,
    description: 'A 165-byte SPL token account (balance holder).',
    fields: [
      { name: 'mint', offset: 0, type: 'pubkey', description: 'token mint' },
      { name: 'owner', offset: 32, type: 'pubkey', description: 'owner / authority' },
      { name: 'amount', offset: 64, type: 'u64', description: 'token balance' },
      { name: 'delegateTag', offset: 72, type: 'u32', description: 'delegate option tag' },
      { name: 'delegate', offset: 76, type: 'pubkey', description: 'delegate' },
      { name: 'state', offset: 108, type: 'u8', description: 'account state' },
      { name: 'delegatedAmount', offset: 121, type: 'u64', description: 'delegated amount' },
      { name: 'closeAuthorityTag', offset: 129, type: 'u32', description: 'close-authority option tag' },
      { name: 'closeAuthority', offset: 133, type: 'pubkey', description: 'close authority' },
    ],
  },
  {
    key: 'splMint',
    name: 'SPL Mint',
    owners: [TOKEN_PROGRAM_ADDRESS, TOKEN_2022_PROGRAM_ADDRESS],
    minLength: 82,
    description: 'An 82-byte SPL mint.',
    fields: [
      { name: 'mintAuthority', offset: 4, type: 'pubkey', description: 'mint authority' },
      { name: 'supply', offset: 36, type: 'u64', description: 'total supply' },
      { name: 'decimals', offset: 44, type: 'u8', description: 'decimals' },
      { name: 'isInitialized', offset: 45, type: 'bool', description: 'initialized flag' },
      { name: 'freezeAuthority', offset: 50, type: 'pubkey', description: 'freeze authority' },
    ],
  },
  {
    key: 'pythPriceUpdateV2',
    name: 'Pyth PriceUpdateV2',
    owners: [PYTH_RECEIVER_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.PriceUpdateV2,
    minLength: 134,
    description: 'A verified Pyth pull-oracle price update.',
    fields: [
      { name: 'writeAuthority', offset: 8, type: 'pubkey', description: 'write authority' },
      { name: 'verificationLevel', offset: 40, type: 'u8', description: 'verification level (1 = Full)' },
      { name: 'feedId', offset: 41, type: 'pubkey', description: 'price feed id' },
      { name: 'price', offset: 73, type: 'i64', description: 'price' },
      { name: 'conf', offset: 81, type: 'u64', description: 'confidence interval' },
      { name: 'exponent', offset: 89, type: 'i32', description: 'price exponent' },
      { name: 'publishTime', offset: 93, type: 'i64', description: 'publish time (unix seconds)' },
      { name: 'prevPublishTime', offset: 101, type: 'i64', description: 'previous publish time' },
      { name: 'emaPrice', offset: 109, type: 'i64', description: 'EMA price' },
      { name: 'emaConf', offset: 117, type: 'u64', description: 'EMA confidence' },
      { name: 'postedSlot', offset: 125, type: 'u64', description: 'posted slot' },
    ],
  },
  {
    key: 'orcaPosition',
    name: 'Orca Whirlpool Position',
    owners: [ORCA_WHIRLPOOL_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.Position,
    minLength: 216,
    description: 'An Orca concentrated-liquidity position.',
    fields: [
      { name: 'whirlpool', offset: 8, type: 'pubkey', description: 'whirlpool' },
      { name: 'positionMint', offset: 40, type: 'pubkey', description: 'position NFT mint' },
      { name: 'liquidity', offset: 72, type: 'u128', description: 'liquidity' },
      { name: 'tickLowerIndex', offset: 88, type: 'i32', description: 'lower tick' },
      { name: 'tickUpperIndex', offset: 92, type: 'i32', description: 'upper tick' },
      { name: 'feeOwedA', offset: 112, type: 'u64', description: 'fees owed (token A)' },
      { name: 'feeOwedB', offset: 136, type: 'u64', description: 'fees owed (token B)' },
    ],
  },
  {
    key: 'orcaWhirlpool',
    name: 'Orca Whirlpool',
    owners: [ORCA_WHIRLPOOL_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.Whirlpool,
    minLength: 653,
    description: 'An Orca whirlpool pool state.',
    fields: [
      { name: 'tickSpacing', offset: 41, type: 'u16', description: 'tick spacing' },
      { name: 'feeRate', offset: 45, type: 'u16', description: 'fee rate' },
      { name: 'liquidity', offset: 49, type: 'u128', description: 'active liquidity' },
      { name: 'sqrtPrice', offset: 65, type: 'u128', description: 'sqrt price (Q64.64)' },
      { name: 'tickCurrentIndex', offset: 81, type: 'i32', description: 'current tick' },
      { name: 'tokenMintA', offset: 101, type: 'pubkey', description: 'token mint A' },
      { name: 'tokenMintB', offset: 181, type: 'pubkey', description: 'token mint B' },
    ],
  },
  {
    key: 'pumpBondingCurve',
    name: 'Pump.fun BondingCurve',
    owners: [PUMP_FUN_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.BondingCurve,
    minLength: 49,
    description: 'A pump.fun bonding curve.',
    fields: [
      { name: 'virtualTokenReserves', offset: 8, type: 'u64', description: 'virtual token reserves' },
      { name: 'virtualSolReserves', offset: 16, type: 'u64', description: 'virtual SOL reserves' },
      { name: 'realTokenReserves', offset: 24, type: 'u64', description: 'real token reserves' },
      { name: 'realSolReserves', offset: 32, type: 'u64', description: 'real SOL reserves' },
      { name: 'tokenTotalSupply', offset: 40, type: 'u64', description: 'total supply' },
      { name: 'complete', offset: 48, type: 'bool', description: 'curve completed (migrated)' },
    ],
  },
  {
    key: 'kaminoReserve',
    name: 'Kamino Reserve',
    owners: [KAMINO_LENDING_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.Reserve,
    minLength: 8624,
    description: 'A Kamino lending reserve.',
    fields: [
      { name: 'lendingMarket', offset: 32, type: 'pubkey', description: 'lending market' },
      { name: 'liquidityMint', offset: 128, type: 'pubkey', description: 'liquidity mint' },
    ],
  },
  {
    key: 'kaminoObligation',
    name: 'Kamino Obligation',
    owners: [KAMINO_LENDING_PROGRAM_ADDRESS],
    discriminator: ANCHOR_ACCOUNTS.Obligation,
    minLength: 3344,
    description: 'A Kamino lending obligation.',
    fields: [
      { name: 'lendingMarket', offset: 24, type: 'pubkey', description: 'lending market' },
      { name: 'owner', offset: 56, type: 'pubkey', description: 'obligation owner' },
    ],
  },
];

/** Finds a layout that matches an account's discriminator or (owners + length). */
export function matchLayout(input: { discriminator?: Uint8Array; owners?: string[]; minDataLen?: number; address?: string }): AccountLayout | undefined {
  if (input.discriminator && input.discriminator.length === 8) {
    const hit = ACCOUNT_LAYOUTS.find((l) => l.discriminator && bytesEqual(l.discriminator, input.discriminator!));
    if (hit) return hit;
  }
  const owners = input.owners ?? [];
  const isToken = owners.length > 0 && owners.every((o) => o === TOKEN_PROGRAM_ADDRESS || o === TOKEN_2022_PROGRAM_ADDRESS);
  if (isToken) {
    if ((input.minDataLen ?? 0) >= 165) return ACCOUNT_LAYOUTS[0];
    if ((input.minDataLen ?? 0) === 82) return ACCOUNT_LAYOUTS[1];
  }
  return undefined;
}

export function fieldAt(layout: AccountLayout | undefined, offset: number): FieldLayout | undefined {
  return layout?.fields.find((f) => f.offset === offset);
}

export function anchorAccountName(disc: Uint8Array): string | undefined {
  for (const [name, d] of Object.entries(ANCHOR_ACCOUNTS)) if (bytesEqual(d, disc)) return name;
  return undefined;
}

// --- Instruction discriminators ---------------------------------------------------------------------

export interface KnownInstruction {
  program: string;
  name: string;
  data: Uint8Array;
  description: string;
}

const anchorIx = (program: string, name: string, description: string): KnownInstruction => ({ program, name, data: anchorDiscriminator(name), description });
const le32 = (v: number) => Uint8Array.of(v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff, (v >>> 24) & 0xff);

export const KNOWN_INSTRUCTIONS: readonly KnownInstruction[] = [
  anchorIx(JUPITER_V6_PROGRAM_ADDRESS, 'route', 'swap along an aggregated route'),
  anchorIx(JUPITER_V6_PROGRAM_ADDRESS, 'shared_accounts_route', 'swap via shared program accounts'),
  anchorIx(JUPITER_V6_PROGRAM_ADDRESS, 'exact_out_route', 'swap for an exact output amount'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'deposit_reserve_liquidity', 'deposit liquidity into a reserve'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'deposit_reserve_liquidity_and_obligation_collateral_v2', 'deposit liquidity as obligation collateral'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'refresh_reserve', 'refresh reserve interest & prices'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'refresh_obligation', 'refresh an obligation'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'repay_obligation_liquidity_v2', 'repay borrowed liquidity'),
  anchorIx(KAMINO_LENDING_PROGRAM_ADDRESS, 'liquidate_obligation_and_redeem_reserve_collateral_v2', 'liquidate an unhealthy obligation'),
  anchorIx(ORCA_WHIRLPOOL_PROGRAM_ADDRESS, 'collect_fees', 'collect accrued position fees'),
  anchorIx(ORCA_WHIRLPOOL_PROGRAM_ADDRESS, 'update_fees_and_rewards', 'checkpoint fees & rewards'),
  anchorIx(ORCA_WHIRLPOOL_PROGRAM_ADDRESS, 'increase_liquidity', 'add liquidity to a position'),
  anchorIx(ORCA_WHIRLPOOL_PROGRAM_ADDRESS, 'increase_liquidity_by_token_amounts_v2', 'add liquidity by token amounts'),
  anchorIx(PUMP_FUN_PROGRAM_ADDRESS, 'buy', 'buy tokens from the bonding curve'),
  anchorIx(PUMP_FUN_PROGRAM_ADDRESS, 'sell', 'sell tokens into the bonding curve'),
  { program: TOKEN_PROGRAM_ADDRESS, name: 'transfer', data: Uint8Array.of(3), description: 'transfer tokens' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'approve', data: Uint8Array.of(4), description: 'approve a delegate' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'revoke', data: Uint8Array.of(5), description: 'revoke a delegate' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'setAuthority', data: Uint8Array.of(6), description: 'change an authority' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'mintTo', data: Uint8Array.of(7), description: 'mint tokens' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'burn', data: Uint8Array.of(8), description: 'burn tokens' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'closeAccount', data: Uint8Array.of(9), description: 'close a token account' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'transferChecked', data: Uint8Array.of(12), description: 'transfer tokens (decimals-checked)' },
  { program: TOKEN_PROGRAM_ADDRESS, name: 'syncNative', data: Uint8Array.of(17), description: 'sync a wrapped-SOL balance' },
  { program: SYSTEM_PROGRAM_ADDRESS, name: 'createAccount', data: le32(0), description: 'create an account' },
  { program: SYSTEM_PROGRAM_ADDRESS, name: 'assign', data: le32(1), description: 'assign an owner' },
  { program: SYSTEM_PROGRAM_ADDRESS, name: 'transfer', data: le32(2), description: 'transfer SOL' },
  { program: SYSTEM_PROGRAM_ADDRESS, name: 'allocate', data: le32(8), description: 'allocate account space' },
  { program: ASSOCIATED_TOKEN_PROGRAM_ADDRESS, name: 'createIdempotent', data: Uint8Array.of(1), description: 'create an ATA if missing' },
];

/** Identifies a CPI's instruction from its leading literal data bytes. */
export function identifyInstruction(programAddress: string | undefined, leadingLiteral: Uint8Array | undefined): KnownInstruction | undefined {
  if (!leadingLiteral || leadingLiteral.length === 0) return undefined;
  const candidates = KNOWN_INSTRUCTIONS.filter((k) => !programAddress || k.program === programAddress || (k.program === TOKEN_PROGRAM_ADDRESS && programAddress === TOKEN_2022_PROGRAM_ADDRESS));
  // Prefer the longest matching prefix (Anchor 8B before 1B/4B tags).
  const sorted = [...candidates].sort((a, b) => b.data.length - a.data.length);
  for (const k of sorted) {
    if (leadingLiteral.length >= k.data.length && bytesEqual(leadingLiteral.subarray(0, k.data.length), k.data)) {
      if (!programAddress && k.data.length < 8) continue;
      return k;
    }
  }
  return undefined;
}

// --- Account presets for the schema editor -----------------------------------------------------------

export interface AccountPreset {
  key: string;
  title: string;
  group: 'Programs' | 'Oracles & State' | 'Token Accounts' | 'Wallets' | 'Sysvars';
  make: () => Omit<StudioAccount, 'id' | 'name' | 'kind'> & { suggestedName: string };
}

const base = (): Omit<StudioAccount, 'id' | 'name' | 'kind'> => ({
  signer: false,
  writable: false,
  executable: false,
  dynamicWritable: false,
  strictReadonly: false,
  minDataLen: 0,
  discOffset: 0,
  discHex: '',
});

const programPreset = (key: string, title: string, address: string, suggestedName: string): AccountPreset => ({
  key,
  title,
  group: 'Programs',
  make: () => ({ ...base(), executable: true, address, preset: key, suggestedName }),
});

export const ACCOUNT_PRESETS: readonly AccountPreset[] = [
  programPreset('jupiter', 'Jupiter v6 program', JUPITER_V6_PROGRAM_ADDRESS, 'jupiter'),
  programPreset('kamino', 'Kamino Lending program', KAMINO_LENDING_PROGRAM_ADDRESS, 'kaminoLending'),
  programPreset('orca', 'Orca Whirlpool program', ORCA_WHIRLPOOL_PROGRAM_ADDRESS, 'whirlpoolProgram'),
  programPreset('pump', 'Pump.fun program', PUMP_FUN_PROGRAM_ADDRESS, 'pumpFun'),
  programPreset('token', 'SPL Token program', TOKEN_PROGRAM_ADDRESS, 'tokenProgram'),
  programPreset('token2022', 'Token-2022 program', TOKEN_2022_PROGRAM_ADDRESS, 'token2022Program'),
  programPreset('system', 'System program', SYSTEM_PROGRAM_ADDRESS, 'systemProgram'),
  programPreset('ata', 'Associated Token program', ASSOCIATED_TOKEN_PROGRAM_ADDRESS, 'ataProgram'),
  programPreset('squads', 'Squads v4 program', SQUADS_V4_PROGRAM_ADDRESS, 'squads'),
  {
    key: 'pythPriceUpdate',
    title: 'Pyth PriceUpdateV2',
    group: 'Oracles & State',
    make: () => ({ ...base(), strictReadonly: true, ownerA: PYTH_RECEIVER_PROGRAM_ADDRESS, minDataLen: 134, discHex: hexEncode(ANCHOR_ACCOUNTS.PriceUpdateV2), preset: 'pythPriceUpdate', suggestedName: 'priceUpdate' }),
  },
  {
    key: 'orcaPosition',
    title: 'Orca Position',
    group: 'Oracles & State',
    make: () => ({ ...base(), writable: true, ownerA: ORCA_WHIRLPOOL_PROGRAM_ADDRESS, minDataLen: 216, discHex: hexEncode(ANCHOR_ACCOUNTS.Position), preset: 'orcaPosition', suggestedName: 'position' }),
  },
  {
    key: 'pumpBondingCurve',
    title: 'Pump.fun BondingCurve',
    group: 'Oracles & State',
    make: () => ({ ...base(), writable: true, ownerA: PUMP_FUN_PROGRAM_ADDRESS, minDataLen: 49, discHex: hexEncode(ANCHOR_ACCOUNTS.BondingCurve), preset: 'pumpBondingCurve', suggestedName: 'bondingCurve' }),
  },
  {
    key: 'tokenAccount',
    title: 'Token account (writable, SPL/2022)',
    group: 'Token Accounts',
    make: () => ({ ...base(), writable: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 165, preset: 'tokenAccount', suggestedName: 'tokenAccount' }),
  },
  {
    key: 'tokenAccountRo',
    title: 'Token account (strict read-only)',
    group: 'Token Accounts',
    make: () => ({ ...base(), strictReadonly: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 165, preset: 'tokenAccountRo', suggestedName: 'tokenAccount' }),
  },
  {
    key: 'mint',
    title: 'SPL mint (read-only)',
    group: 'Token Accounts',
    make: () => ({ ...base(), strictReadonly: true, ownerA: TOKEN_PROGRAM_ADDRESS, ownerB: TOKEN_2022_PROGRAM_ADDRESS, minDataLen: 82, preset: 'mint', suggestedName: 'mint' }),
  },
  {
    key: 'signer',
    title: 'Signer wallet',
    group: 'Wallets',
    make: () => ({ ...base(), signer: true, preset: 'signer', suggestedName: 'user' }),
  },
  {
    key: 'signerWritable',
    title: 'Signer wallet (writable, pays SOL)',
    group: 'Wallets',
    make: () => ({ ...base(), signer: true, writable: true, preset: 'signerWritable', suggestedName: 'payer' }),
  },
  {
    key: 'vaultSigner',
    title: 'PolicyVault PDA signer (read-only)',
    group: 'Wallets',
    make: () => ({ ...base(), vaultSigner: true, strictReadonly: true, preset: 'vaultSigner', suggestedName: 'vault' }),
  },
  {
    key: 'vaultSignerWritable',
    title: 'PolicyVault PDA signer (writable, holds SOL)',
    group: 'Wallets',
    make: () => ({ ...base(), vaultSigner: true, writable: true, preset: 'vaultSignerWritable', suggestedName: 'vault' }),
  },
  {
    key: 'instructionsSysvar',
    title: 'Instructions sysvar',
    group: 'Sysvars',
    make: () => ({ ...base(), strictReadonly: true, address: INSTRUCTIONS_SYSVAR_ID, preset: 'instructionsSysvar', suggestedName: 'instructionsSysvar' }),
  },
];

export function accountPreset(key: string): AccountPreset | undefined {
  return ACCOUNT_PRESETS.find((p) => p.key === key);
}
