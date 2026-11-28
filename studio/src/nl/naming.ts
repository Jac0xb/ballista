/** Human-readable naming heuristics for raw `BVM2` account slots, inputs and groups. */

import {
  ACCOUNT_DYNAMIC_WRITABLE,
  ACCOUNT_EXECUTABLE,
  ACCOUNT_SIGNER,
  ACCOUNT_STRICT_READONLY,
  ACCOUNT_VAULT_SIGNER,
  ACCOUNT_WRITABLE,
  INSTRUCTIONS_SYSVAR_ID,
  INPUT_TYPE_NAMES,
  NO_INDEX,
  TOKEN_2022_PROGRAM_ADDRESS,
  TOKEN_PROGRAM_ADDRESS,
} from '../bvm2/constants.js';
import { encodeBase58, hexEncode } from '../bvm2/crypto.js';
import type { AccountConstraint, ParsedProgram } from '../bvm2/wire.js';
import { type AccountLayout, anchorAccountName, knownProgram, matchLayout } from './registry.js';

const PROGRAM_SLOT_NAMES: Record<string, string> = {
  'Jupiter v6': 'jupiter',
  'Pyth Receiver': 'pythReceiver',
  'Kamino Lend': 'kaminoLending',
  'Orca Whirlpool': 'whirlpoolProgram',
  'Pump.fun': 'pumpProgram',
  'Squads v4': 'squads',
  'SPL Token': 'tokenProgram',
  'Token-2022': 'token2022Program',
  System: 'systemProgram',
  ATA: 'ataProgram',
  Memo: 'memoProgram',
  'Instructions sysvar': 'instructionsSysvar',
  Clock: 'clockSysvar',
  Rent: 'rentSysvar',
  Ed25519: 'ed25519Program',
  'Compute Budget': 'computeBudget',
  Ballista: 'ballista',
};

const ANCHOR_SLOT_NAMES: Record<string, string> = {
  PriceUpdateV2: 'priceUpdate',
  Position: 'position',
  Whirlpool: 'whirlpool',
  BondingCurve: 'bondingCurve',
  Reserve: 'reserve',
  Obligation: 'obligation',
  Global: 'global',
};

export interface AccountFacts {
  index: number;
  isRow: boolean;
  slot: string;
  flags: number;
  address?: string;
  owners: string[];
  minDataLen: number;
  discOffset: number;
  disc?: Uint8Array;
  layout?: AccountLayout;
  anchorName?: string;
}

export function accountFacts(p: ParsedProgram, index: number): AccountFacts {
  const c: AccountConstraint = p.accounts[index]!;
  const fixed = p.header.fixedAccountCount;
  const isRow = index >= fixed;
  const pk = (i: number) => (i !== NO_INDEX && p.pubkeys[i] ? encodeBase58(p.pubkeys[i]!) : undefined);
  const owners = [pk(c.ownerAIndex), pk(c.ownerBIndex)].filter((x): x is string => !!x);
  const disc = c.discLen > 0 ? p.blob.slice(c.discBlobOffset, c.discBlobOffset + c.discLen) : undefined;
  const layout = matchLayout({ discriminator: disc, owners, minDataLen: c.minDataLen, address: pk(c.addressIndex) });
  return {
    index,
    isRow,
    slot: isRow ? `r${index - fixed}` : `a${index}`,
    flags: c.flags,
    address: pk(c.addressIndex),
    owners,
    minDataLen: c.minDataLen,
    discOffset: c.discOffset,
    disc,
    layout,
    anchorName: disc && disc.length === 8 ? anchorAccountName(disc) : undefined,
  };
}

/** Suggests a camelCase name for an account slot. */
export function suggestAccountName(f: AccountFacts): string {
  const prog = knownProgram(f.address);
  if (prog) return PROGRAM_SLOT_NAMES[prog.short] ?? camel(prog.short);
  if (f.address === INSTRUCTIONS_SYSVAR_ID) return 'instructionsSysvar';
  if (f.anchorName) return ANCHOR_SLOT_NAMES[f.anchorName] ?? camel(f.anchorName);
  const isToken = f.owners.length > 0 && f.owners.every((o) => o === TOKEN_PROGRAM_ADDRESS || o === TOKEN_2022_PROGRAM_ADDRESS);
  if (isToken) return f.minDataLen === 82 ? 'mint' : 'tokenAccount';
  if (f.owners.length > 0) {
    const ownerProg = knownProgram(f.owners[0]);
    if (ownerProg) return `${PROGRAM_SLOT_NAMES[ownerProg.short] ?? camel(ownerProg.short)}Account`;
  }
  if ((f.flags & ACCOUNT_EXECUTABLE) !== 0) return f.address ? 'program' : 'unpinnedProgram';
  if ((f.flags & ACCOUNT_VAULT_SIGNER) !== 0) return 'vault';
  if ((f.flags & ACCOUNT_SIGNER) !== 0) return (f.flags & ACCOUNT_WRITABLE) !== 0 ? 'payer' : 'signer';
  if (f.address) return 'pinnedAccount';
  return (f.flags & (ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE)) !== 0 ? 'writableAccount' : 'account';
}

/** Short human description of an account's role. */
export function describeAccountRole(f: AccountFacts, name?: string): string {
  const prog = knownProgram(f.address);
  if (prog) return `${prog.name}${(f.flags & ACCOUNT_EXECUTABLE) !== 0 ? ' (program)' : ''}`;
  if (f.layout) return f.layout.name;
  if ((f.flags & ACCOUNT_EXECUTABLE) !== 0) return f.address ? `pinned program ${short(f.address)}` : 'caller-chosen (unpinned) program';
  if ((f.flags & ACCOUNT_VAULT_SIGNER) !== 0) return (f.flags & ACCOUNT_WRITABLE) !== 0 ? 'PolicyVault PDA signer (writable / holds SOL)' : 'PolicyVault PDA signer';
  if ((f.flags & ACCOUNT_SIGNER) !== 0) return (f.flags & ACCOUNT_WRITABLE) !== 0 ? 'signing wallet (pays / writable)' : 'signing wallet';
  if (f.owners.length > 0) return `account owned by ${f.owners.map((o) => knownProgram(o)?.short ?? short(o)).join(' or ')}`;
  return name ? `unconstrained account “${name}”` : 'unconstrained account';
}

export function accountFlagLabels(flags: number): string[] {
  const out: string[] = [];
  if ((flags & ACCOUNT_SIGNER) !== 0) out.push('signer');
  if ((flags & ACCOUNT_VAULT_SIGNER) !== 0) out.push('vault signer');
  if ((flags & ACCOUNT_WRITABLE) !== 0) out.push('writable');
  if ((flags & ACCOUNT_DYNAMIC_WRITABLE) !== 0) out.push('dynamic-writable');
  if ((flags & ACCOUNT_STRICT_READONLY) !== 0) out.push('strict read-only');
  if ((flags & ACCOUNT_EXECUTABLE) !== 0) out.push('executable');
  return out;
}

export function accountPinLabels(f: AccountFacts): string[] {
  const pins: string[] = [];
  if (f.address) pins.push(`address = ${knownProgram(f.address)?.short ?? short(f.address)}`);
  if (f.owners.length > 0) pins.push(`owner ∈ {${f.owners.map((o) => knownProgram(o)?.short ?? short(o)).join(', ')}}`);
  if (f.minDataLen > 0) pins.push(`data ≥ ${f.minDataLen} B`);
  if (f.disc) pins.push(`disc@${f.discOffset} = ${f.anchorName ? `${f.anchorName} ` : ''}0x${hexEncode(f.disc)}`);
  return pins;
}

/** Unique names for all account slots of a parsed program. */
export function suggestAccountNames(p: ParsedProgram): string[] {
  const taken = new Map<string, number>();
  const raw = p.accounts.map((_, i) => {
    const f = accountFacts(p, i);
    const n = suggestAccountName(f);
    return f.isRow ? `row${n[0]!.toUpperCase()}${n.slice(1)}` : n;
  });
  const counts = new Map<string, number>();
  for (const n of raw) counts.set(n, (counts.get(n) ?? 0) + 1);
  return raw.map((n) => {
    if ((counts.get(n) ?? 0) <= 1) return n;
    const k = (taken.get(n) ?? 0) + 1;
    taken.set(n, k);
    return `${n}${k}`;
  });
}

export function suggestInputNames(p: ParsedProgram): string[] {
  const fixed = p.header.fixedInputCount;
  return p.inputs.map((inp, i) => {
    const t = INPUT_TYPE_NAMES[inp.inputType] ?? 'input';
    const tag = t === 'bytes' ? 'Bytes' : t === 'pubkey' ? 'Key' : t === 'bool' ? 'Flag' : 'Value';
    return i < fixed ? `input${i}${tag}` : `rowInput${i - fixed}${tag}`;
  });
}

export function short(address: string): string {
  return address.length > 12 ? `${address.slice(0, 4)}…${address.slice(-4)}` : address;
}

function camel(s: string): string {
  const parts = s.replace(/[^A-Za-z0-9]+/g, ' ').trim().split(/\s+/);
  return parts.map((p, i) => (i === 0 ? p.toLowerCase() : p[0]!.toUpperCase() + p.slice(1).toLowerCase())).join('') || 'account';
}
