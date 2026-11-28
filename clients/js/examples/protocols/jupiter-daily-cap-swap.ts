/**
 * Zero-rent Merkle-allowlisted capped Jupiter swap of wrapped SOL:
 * docs/examples/protocols/daily-cap.md.
 *
 * Enforces a zero-rent stateless SHA-256 Merkle allowlist (`OP_SHA256` + `OP_VERIFY_MERKLE`)
 * committing `(actor, maxSwapAmount)`, plus `readBytes` on whole `routeArgs` and
 * `guardSignerGroup` on forwarded `actionAccounts`.
 */
// #region template
import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  data,
  defineTemplate,
  expression,
  merkleAllowlist,
  step,
} from '@jac0xb/ballista';
import {
  JUPITER_ROUTE,
  JUPITER_ROUTE_MAX_ARGS_LENGTH,
  JUPITER_ROUTE_MIN_ARGS_LENGTH,
  JUPITER_ROUTE_TAIL_LENGTH,
  JUPITER_V6,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_MINT_OFFSET,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  WRAPPED_SOL_MINT,
  addressBytes,
} from './shared.js';

const sourceBalance = expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

/** 1.728 SOL, in lamports: global ceiling enforced in addition to each caller's Merkle-committed cap. */
export const MAX_SWAP_CAP = 1_728_000_000n;
/** Backwards-compatible alias for the cap constant. */
export const DAILY_CAP = MAX_SWAP_CAP;

/** Domain tag separating `(actor, maxSwapAmount)` allowlist leaves from internal Merkle nodes. */
export const ALLOWLIST_LEAF_DOMAIN = new TextEncoder().encode('BVM2CAP1');

/** Pinned 32-byte Merkle root over allowed `(actor, maxSwapAmount)` leaves (replace with your deployment's root). */
export const ALLOWLIST_ROOT = new Uint8Array(32).fill(0x42);

/** The route's platform fee account and rate are chosen by whoever builds the run: cap the rate. */
export const MAX_PLATFORM_FEE_BPS = 0n;

const routeArgs = expression.input('routeArgs');
const routeLen = expression.variable('routeLen');

export const jupiterDailyCapSwap = defineTemplate({
  inputs: {
    /** Complete Jupiter `route` args after the 8-byte discriminator. */
    routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
    /** The caller's per-swap cap committed in the Merkle allowlist leaf. */
    callerCap: { type: 'u64' },
    /** Sorted-pair SHA-256 Merkle proof (32 bytes per tree level; up to 8 levels = 256 callers). */
    allowlistProof: { type: 'bytes', maxLength: 256 },
  },
  accounts: {
    actionProgram: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    actor: { signer: true, writable: true },
    sourceAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    destinationAta: { writable: true },
  },
  accountGroups: ['actionAccounts'],
  steps: [
    // Verify wrapped-SOL source account belongs to the signing actor.
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey'),
        expression.pubkey(addressBytes(WRAPPED_SOL_MINT)),
      ),
      'spendsWrappedSol',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.accountKey('actor'),
      ),
      'sourceBelongsToTheCaller',
    ),

    // Zero-rent stateless Merkle proof authorizing `(actor, callerCap)`.
    merkleAllowlist({
      leafParts: [
        data.literal(ALLOWLIST_LEAF_DOMAIN),
        data.encode('pubkey', expression.accountKey('actor')),
        data.encode('u64', expression.input('callerCap')),
      ],
      root: ALLOWLIST_ROOT,
      proof: expression.input('allowlistProof'),
      label: 'callerInAllowlist',
    }),

    // Inspect whole `routeArgs` via `readBytes`.
    step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
    step.require(
      expression.greaterThanOrEqual(routeLen, expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)),
      'routeArgsWellFormed',
    ),
    step.let(
      'platformFeeBps',
      expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'),
      'readPlatformFeeBps',
    ),
    step.require(
      expression.lessThanOrEqual(expression.variable('platformFeeBps'), expression.u64(MAX_PLATFORM_FEE_BPS)),
      'platformFeeWithinCap',
    ),
    step.let(
      'inAmount',
      expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(JUPITER_ROUTE_TAIL_LENGTH)), 'u64'),
      'readInAmount',
    ),
    step.require(
      expression.lessThanOrEqual(expression.variable('inAmount'), expression.min(expression.input('callerCap'), expression.u64(MAX_SWAP_CAP))),
      'withinSwapCap',
    ),

    step.guardSignerGroup({
      group: 'actionAccounts',
      signer: account.fixed('actor'),
      allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
      allowSignerWritable: true,
      label: 'guardActionAccounts',
    }),

    step.snapshot('sourceBefore', sourceBalance, 'readSourceBeforeSwap'),

    step.invoke({
      program: account.fixed('actionProgram'),
      accounts: [
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('actor'), signer: true, writable: false },
        { account: account.fixed('sourceAta'), signer: false, writable: true },
        { account: account.fixed('destinationAta'), signer: false, writable: true },
      ],
      accountGroup: 'actionAccounts',
      data: [data.literal(JUPITER_ROUTE), data.encode('bytes', routeArgs)],
      label: 'swapWithinTheCap',
    }),

    step.require(
      expression.equal(
        expression.subtract(expression.snapshot('sourceBefore'), expression.variable('inAmount')),
        sourceBalance,
      ),
      'soldWhatTheCapCharged',
    ),
  ],
});
// #endregion template

export const compiled = compileTemplate(jupiterDailyCapSwap);
