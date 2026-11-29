/**
 * Deferred Squads Execution — "Sign Monday, Swap Wednesday" via a PolicyVault and single-use Grant.
 *
 * A Squads v4 multisig approves a single `CreateGrant` transaction on Monday (`owner = Squads
 * vault PDA`, `max_runs = 1`, `GRANT_FLAG_PUBLIC_DELEGATE | GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST`,
 * `ready_slot = wednesdaySlot`, `expiry_ts = deadline`), committing the swap parameters via
 * `bound_params_hash`. After `ready_slot`, any permissionless keeper executes `RunAsGrant`:
 * - Verifies the destination ATA matches the DAO-pinned `daoDestAta` (`bound_params[56..88]`)
 * - Verifies Pyth `PriceUpdateV2` (`Full` verification, bound `feedId`, freshness, positive price)
 * - Verifies Jupiter v6 `routeArgs` (`platformFeeBps == 0`, `inAmount == bound_params[0..8]`)
 * - Guards `routeAccounts` against vault signer drain (`guardSignerGroup` WITHOUT `allowSignerWritable`)
 * - Executes Jupiter v6 `route` signed by the `PolicyVault` PDA (`OP_INVOKE_VAULT_SIGNED`)
 * - Asserts exact sell amount and oracle-checked minimum output (`minBps` of fair value)
 * - `AUTO_CLOSE_ON_EXHAUST` automatically closes the grant PDA and refunds rent to the Squads vault
 */
import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  account,
  compileTemplate,
  data,
  defineTemplate,
  encodeBoundParams,
  expression,
  planTemplateUpload,
  step,
} from '@jac0xb/ballista';
import {
  JUPITER_ROUTE,
  JUPITER_ROUTE_MAX_ARGS_LENGTH,
  JUPITER_ROUTE_MIN_ARGS_LENGTH,
  JUPITER_ROUTE_TAIL_LENGTH,
  JUPITER_V6,
  PYTH,
  PYTH_RECEIVER,
  SPL_MINT,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_MINT_OFFSET,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  addressBytes,
} from './protocols/shared.js';

export interface DeferredSquadsSwapBoundParamsInput {
  /** Exact input token amount (base units) the vault will sell. */
  inAmount: bigint | number;
  /** Minimum output valuation in basis points of the Pyth fair price (e.g. `9900n` = max 1% slippage). */
  minBps: bigint | number;
  /** Maximum Pyth price age in seconds (e.g. `60n`). */
  maxOracleAgeSeconds: bigint | number;
  /** 32-byte Pyth feed ID (e.g. SOL/USD). */
  pythFeedId: Uint8Array;
  /** 32-byte DAO destination ATA that MUST receive all swap proceeds. */
  daoDestAta: Uint8Array;
}

/** Encodes the 88-byte `bound_params` payload hashed into `grant.bound_params_hash`. */
export function encodeDeferredSquadsSwapBoundParams(input: DeferredSquadsSwapBoundParamsInput): Uint8Array {
  return encodeBoundParams([
    { type: 'u64', value: input.inAmount },
    { type: 'u64', value: input.minBps },
    { type: 'i64', value: input.maxOracleAgeSeconds },
    { type: 'pubkey', value: input.pythFeedId },
    { type: 'pubkey', value: input.daoDestAta },
  ]);
}

const balanceOf = (name: string) =>
  expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

const routeArgs = expression.input('routeArgs');
const routeLen = expression.variable('routeLen');

export const deferredSquadsSwap = defineTemplate({
  inputs: {
    routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH },
  },
  accounts: {
    jupiter: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    priceUpdate: {
      owner: addressBytes(PYTH_RECEIVER),
      minDataLength: PYTH.length,
      discriminator: PYTH.discriminator,
    },
    vault: { vaultSigner: true },
    sourceAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    daoDestAta: {
      writable: true,
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    sourceMint: {
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: SPL_MINT.length,
    },
    destinationMint: {
      owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
      minDataLength: SPL_MINT.length,
    },
  },
  accountGroups: ['routeAccounts'],
  steps: [
    // Bind destination ATA, vault source ownership, and mints.
    step.require(
      expression.equal(expression.accountKey('daoDestAta'), expression.readBoundParam(56, 'pubkey')),
      'daoDestMatchesBound',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.accountKey('vault'),
      ),
      'sourceOwnedByVault',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('sourceAta'), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey'),
        expression.accountKey('sourceMint'),
      ),
      'sourceMintMatches',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('daoDestAta'), TOKEN_ACCOUNT_MINT_OFFSET, 'pubkey'),
        expression.accountKey('destinationMint'),
      ),
      'destinationMintMatches',
    ),

    // Verify Pyth PriceUpdateV2 against bound feedId & maxOracleAge (100% branchless on clock).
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
        expression.readBoundParam(24, 'pubkey'),
      ),
      'priceIsBoundFeed',
    ),
    step.require(
      expression.lessThanOrEqual(
        expression.subtract(
          expression.clockUnixTimestamp(),
          expression.accountData(account.fixed('priceUpdate'), PYTH.publishTime, 'i64'),
        ),
        expression.readBoundParam(16, 'i64'),
      ),
      'oracleIsFresh',
    ),
    step.let('oraclePrice', expression.accountData(account.fixed('priceUpdate'), PYTH.price, 'i64'), 'readOraclePrice'),
    step.require(expression.greaterThan(expression.variable('oraclePrice'), expression.i64(0)), 'oraclePriceIsPositive'),

    // Inspect Jupiter routeArgs: zero platform fee and exact bound inAmount.
    step.let('inAmount', expression.readBoundParam(0, 'u64'), 'readBoundInAmount'),
    step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
    step.require(
      expression.greaterThanOrEqual(routeLen, expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)),
      'routeArgsWellFormed',
    ),
    step.require(
      expression.equal(
        expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'),
        expression.u64(0),
      ),
      'zeroPlatformFee',
    ),
    step.require(
      expression.equal(
        expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(JUPITER_ROUTE_TAIL_LENGTH)), 'u64'),
        expression.variable('inAmount'),
      ),
      'routeInAmountMatchesBound',
    ),

    // Strict vault group scan (no allowSignerWritable) preserves CAP_NO_UNSCANNED_GROUPS.
    step.guardSignerGroup({
      group: 'routeAccounts',
      signer: account.fixed('vault'),
      allowed: [account.fixed('sourceAta'), account.fixed('daoDestAta')],
      label: 'guardRouteAccounts',
    }),

    step.snapshot('sourceBefore', balanceOf('sourceAta'), 'snapshotSourceBefore'),
    step.snapshot('destBefore', balanceOf('daoDestAta'), 'snapshotDestBefore'),

    step.invokeVaultSigned({
      program: account.fixed('jupiter'),
      accounts: [
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('vault'), vaultSigner: true, writable: false },
        { account: account.fixed('sourceAta'), signer: false, writable: true },
        { account: account.fixed('daoDestAta'), signer: false, writable: true },
      ],
      accountGroup: 'routeAccounts',
      data: [data.literal(JUPITER_ROUTE), data.encode('bytes', routeArgs)],
      label: 'swapFromVault',
    }),

    step.let('sold', expression.subtract(expression.snapshot('sourceBefore'), balanceOf('sourceAta')), 'measureSold'),
    step.require(expression.equal(expression.variable('sold'), expression.variable('inAmount')), 'soldExactBoundAmount'),

    // Decimal-scaled Pyth oracle floor checked against bound minBps.
    step.let(
      'scale',
      expression.subtract(
        expression.add(
          expression.cast('i64', expression.accountData(account.fixed('destinationMint'), SPL_MINT.decimals, 'u8')),
          expression.accountData(account.fixed('priceUpdate'), PYTH.exponent, 'i32'),
        ),
        expression.cast('i64', expression.accountData(account.fixed('sourceMint'), SPL_MINT.decimals, 'u8')),
      ),
      'computeDecimalScale',
    ),
    step.let(
      'scaled',
      expression.multiply(
        expression.cast('u128', expression.variable('sold')),
        expression.cast('u128', expression.variable('oraclePrice')),
      ),
      'computeRawValue',
    ),
    step.if(
      expression.greaterThanOrEqual(expression.variable('scale'), expression.i64(0)),
      [
        step.assign(
          'scaled',
          expression.multiply(
            expression.variable('scaled'),
            expression.powerOfTen(expression.cast('u64', expression.variable('scale'))),
          ),
        ),
      ],
      [
        step.assign(
          'scaled',
          expression.divide(
            expression.variable('scaled'),
            expression.powerOfTen(expression.cast('u64', expression.neg(expression.variable('scale')))),
          ),
        ),
      ],
      'scaleByDecimals',
    ),
    step.let(
      'minFairOut',
      expression.cast(
        'u64',
        expression.multiplyDivide(
          expression.variable('scaled'),
          expression.cast('u128', expression.readBoundParam(8, 'u64')),
          expression.u128(10_000),
        ),
      ),
      'computeOracleFloor',
    ),
    step.require(
      expression.greaterThanOrEqual(
        expression.subtract(balanceOf('daoDestAta'), expression.snapshot('destBefore')),
        expression.variable('minFairOut'),
      ),
      'fillBeatOracleFloor',
    ),
  ],
});

export const compiledDeferredSquadsSwap = compileTemplate(deferredSquadsSwap, {
  templateFlags: TEMPLATE_FLAG_IMMUTABLE,
});
export const uploadPlan = planTemplateUpload(compiledDeferredSquadsSwap, 0, { immutable: true });
