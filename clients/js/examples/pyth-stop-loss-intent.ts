/**
 * Permissionless Pyth Stop-Loss Intent with Linear Dutch-Auction Solver Bounty (Phase 2).
 *
 * A vault owner creates a single-use `PUBLIC_DELEGATE | AUTO_CLOSE_ON_EXHAUST` grant committing
 * a stop-loss trigger price, settlement amounts, and Dutch-auction solver bounty schedule in
 * `bound_params_hash`. Once the Pyth `PriceUpdateV2` price drops to or below `triggerPrice`, any
 * solver can atomically settle the intent:
 * 1. Verifies `solver == grantCaller()` (`META_GRANT_CALLER`)
 * 2. Verifies Pyth `PriceUpdateV2` (`Full`, bound `feedId`, fresh, `0 < price <= triggerPrice`)
 * 3. Executes atomic DvP: solver delivers `minOutputAmount` into `vaultDestAta` (`OP_INVOKE`),
 *    vault releases `sellAmount` from `vaultSourceAta` to `solverDestAta` (`OP_INVOKE_VAULT_SIGNED`)
 * 4. Verifies exact post-settlement token balance deltas on both vault ATAs
 * 5. Computes the deterministic linear Dutch-auction bounty (`OP_DUTCH_BOUNTY` from `grant.ready_slot`)
 *    and pays the solver in native SOL from `vault` (`OP_INVOKE_VAULT_SIGNED`)
 */
import {
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  account,
  compileTemplate,
  defineTemplate,
  encodeBoundParams,
  expression,
  planTemplateUpload,
  step,
  tokenTransfer,
  vaultSystemTransfer,
  vaultTokenTransfer,
} from '@jac0xb/ballista';
import {
  PYTH,
  PYTH_RECEIVER,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  addressBytes,
} from './protocols/shared.js';

export interface PythStopLossBoundParamsInput {
  /** 32-byte Pyth feed ID. */
  pythFeedId: Uint8Array;
  /** Trigger price threshold (same exponent as Pyth feed); intent activates when `price <= triggerPrice`. */
  triggerPrice: bigint | number;
  /** Maximum Pyth price age in seconds. */
  maxOracleAgeSeconds: bigint | number;
  /** Minimum output tokens (base units) that MUST be credited to `vaultDestAta`. */
  minOutputAmount: bigint | number;
  /** Starting Dutch-auction solver bounty in lamports at `grant.ready_slot`. */
  minBountyLamports: bigint | number;
  /** Maximum Dutch-auction solver bounty in lamports at `grant.ready_slot + bountyDurationSlots`. */
  maxBountyLamports: bigint | number;
  /** Linear ramp duration in slots (`0` pays `maxBountyLamports` immediately). */
  bountyDurationSlots: bigint | number;
  /** Exact input tokens (base units) released from `vaultSourceAta` to the solver. */
  sellAmount: bigint | number;
}

/** Encodes the 88-byte `bound_params` payload hashed into `grant.bound_params_hash`. */
export function encodePythStopLossBoundParams(input: PythStopLossBoundParamsInput): Uint8Array {
  return encodeBoundParams([
    { type: 'pubkey', value: input.pythFeedId },
    { type: 'i64', value: input.triggerPrice },
    { type: 'i64', value: input.maxOracleAgeSeconds },
    { type: 'u64', value: input.minOutputAmount },
    { type: 'u64', value: input.minBountyLamports },
    { type: 'u64', value: input.maxBountyLamports },
    { type: 'u64', value: input.bountyDurationSlots },
    { type: 'u64', value: input.sellAmount },
  ]);
}

const balanceOf = (name: string) =>
  expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

const vault = account.fixed('vault');
const solver = account.fixed('solver');

export const pythStopLossIntent = defineTemplate({
  emitEvent: true,
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    priceUpdate: {
      owner: addressBytes(PYTH_RECEIVER),
      minDataLength: PYTH.length,
      discriminator: PYTH.discriminator,
    },
    vault: { vaultSigner: true, writable: true },
    vaultSourceAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    vaultDestAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    solver: { signer: true, writable: true },
    solverSourceAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    solverDestAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
  },
  steps: [
    // Ensure the bounty recipient is the active RunAsGrant caller.
    step.require(expression.equal(expression.accountKey('solver'), expression.grantCaller()), 'solverIsGrantCaller'),

    // Verify Pyth PriceUpdateV2 trigger condition (branchless on clock).
    step.require(
      expression.equal(
        expression.accountData(account.fixed('priceUpdate'), PYTH.verificationLevel, 'u8'),
        expression.u64(PYTH.verificationLevelFull),
      ),
      'priceIsFullyVerified',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('priceUpdate'), PYTH.feedId, 'pubkey'),
        expression.readBoundParam(0, 'pubkey'),
      ),
      'priceIsBoundFeed',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(
          expression.clockUnixTimestamp(),
          expression.accountData(account.fixed('priceUpdate'), PYTH.publishTime, 'i64'),
        ),
        expression.readBoundParam(40, 'i64'),
      ),
      'oracleIsFresh',
    ),
    step.let('oraclePrice', expression.accountData(account.fixed('priceUpdate'), PYTH.price, 'i64'), 'readOraclePrice'),
    step.require(expression.greaterThan(expression.variable('oraclePrice'), expression.i64(0)), 'oraclePriceIsPositive'),
    step.require(
      expression.lessThanOrEqual(expression.variable('oraclePrice'), expression.readBoundParam(32, 'i64')),
      'stopLossTriggered',
    ),

    // Verify vault owns both settlement token accounts.
    step.let('vaultKey', expression.accountKey('vault')),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('vaultSourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('vaultKey'),
      ),
      'sourceAtaOwnedByVault',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('vaultDestAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.variable('vaultKey'),
      ),
      'destAtaOwnedByVault',
    ),

    step.let('minOut', expression.readBoundParam(48, 'u64'), 'readMinOutput'),
    step.let('sellAmount', expression.readBoundParam(80, 'u64'), 'readSellAmount'),
    step.snapshot('vaultSourceBefore', balanceOf('vaultSourceAta'), 'snapshotSourceBefore'),
    step.snapshot('vaultDestBefore', balanceOf('vaultDestAta'), 'snapshotDestBefore'),

    // Atomic DvP settlement: solver delivers output tokens, vault releases sell tokens.
    tokenTransfer({
      tokenProgram: account.fixed('tokenProgram'),
      source: account.fixed('solverSourceAta'),
      destination: account.fixed('vaultDestAta'),
      authority: solver,
      amount: expression.variable('minOut'),
      label: 'solverDeliversOutput',
    }),
    vaultTokenTransfer({
      tokenProgram: account.fixed('tokenProgram'),
      source: account.fixed('vaultSourceAta'),
      destination: account.fixed('solverDestAta'),
      authority: vault,
      amount: expression.variable('sellAmount'),
      label: 'vaultReleasesSoldTokens',
    }),

    // Outcome assertions MUST pass before any Dutch-auction bounty leaves the vault.
    step.require(
      expression.greaterThanOrEqual(
        expression.subtract(balanceOf('vaultDestAta'), expression.snapshot('vaultDestBefore')),
        expression.variable('minOut'),
      ),
      'vaultReceivedMinOutput',
    ),
    step.require(
      expression.equal(
        expression.subtract(expression.snapshot('vaultSourceBefore'), balanceOf('vaultSourceAta')),
        expression.variable('sellAmount'),
      ),
      'vaultSoldExactAmount',
    ),

    // Compute deterministic linear Dutch-auction bounty from grant.ready_slot and pay solver.
    step.let(
      'bounty',
      expression.dutchBounty(
        expression.readBoundParam(56, 'u64'),
        expression.readBoundParam(64, 'u64'),
        expression.readBoundParam(72, 'u64'),
      ),
      'computeDutchBounty',
    ),
    vaultSystemTransfer({
      systemProgram: account.fixed('systemProgram'),
      from: vault,
      to: solver,
      lamports: expression.variable('bounty'),
      label: 'paySolverBounty',
    }),
  ],
});

export const compiledPythStopLossIntent = compileTemplate(pythStopLossIntent, {
  templateFlags: TEMPLATE_FLAG_IMMUTABLE,
});
export const uploadPlan = planTemplateUpload(compiledPythStopLossIntent, 0, { immutable: true });
