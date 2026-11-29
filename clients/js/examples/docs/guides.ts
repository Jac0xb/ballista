/**
 * Compiled TypeScript snippets included directly by the VitePress guide and example pages
 * (`docs/examples/policy-vaults.md`, `docs/guide/template-lifecycle.md`, `docs/guide/trust-model.md`,
 * `docs/guide/accounts-and-cpis.md`, `docs/guide/mental-model.md`, `docs/guide/expressions.md`,
 * `docs/guide/loops.md`, and `docs/guide/guardrails.md`) via `#region` markers so `tsc` and
 * `vitest` guarantee every documentation snippet compiles and stays in sync with `@jac0xb/ballista`.
 *
 * Verified by `clients/js/examples/docs/docs-examples.test.ts`.
 */
import type { Address, TransactionSigner } from '@solana/kit';

import {
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  addressBytes,
  assertPda,
  buildMerkleTree,
  capabilityFlag,
  compileTemplate,
  data,
  defineTemplate,
  expression,
  grantDailyLimit,
  hashMerkleLeaf,
  jupiterRouteAdapter,
  merkleAllowlist,
  postConditions,
  pythPriceAdapter,
  step,
  systemTransfer,
  tokenTransfer,
  vaultSystemTransfer,
  vaultTokenTransfer,
  type CompiledTemplate,
  type RunInputValue,
} from '@jac0xb/ballista';
import {
  SYSTEM_PROGRAM_ADDRESS,
  buildKitCreateGrantInstruction,
  buildKitCreateTemplateInstruction,
  buildKitInitFeeConfigInstruction,
  buildKitRunCheckedInstruction,
  buildKitRunInlineInstruction,
  buildKitUpdateFeeConfigInstruction,
  type KitAccountBinding,
} from '@jac0xb/ballista/kit';
import {
  JUPITER_ROUTE,
  JUPITER_ROUTE_MAX_ARGS_LENGTH,
  JUPITER_ROUTE_MIN_ARGS_LENGTH,
  JUPITER_ROUTE_TAIL_LENGTH,
  JUPITER_V6,
  PYTH,
  PYTH_RECEIVER,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_OWNER_OFFSET,
} from '../protocols/shared.js';

const PLACEHOLDER_PROGRAM_BYTES = new Uint8Array(32).fill(0x11);
const ALLOWLIST_ROOT = new Uint8Array(32).fill(0xab);

const balanceOf = (name: string) =>
  expression.accountData(account.fixed(name), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

/** AI agent payment vault with branchless rolling 24h cap (`docs/examples/policy-vaults.md`). */
export function policyVaultDailyLimit(): CompiledTemplate {
  // #region policy-vault-daily-limit
  const amount = expression.input('amount');
  const vault = account.fixed('vault');
  const recipient = account.fixed('recipient');

  const aiAgentPaymentVault = defineTemplate({
    emitEvent: true,
    inputs: { amount: { type: 'u64' } },
    accounts: {
      systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
      vault: { vaultSigner: true, writable: true },
      recipient: { writable: true },
    },
    steps: [
      step.require(expression.greaterThan(amount, expression.u64(0)), 'amountIsPositive'),
      step.require(expression.lessThanOrEqual(amount, expression.readBoundParam(0, 'u64')), 'withinPerTxCap'),
      step.require(
        expression.equal(expression.accountKey('recipient'), expression.readBoundParam(24, 'pubkey')),
        'recipientMatchesBound',
      ),
      ...grantDailyLimit({
        spendAmount: amount,
        dailyLimit: expression.readBoundParam(8, 'u64'),
        windowSeconds: expression.readBoundParam(16, 'i64'),
        stateOffset: 0,
        name: 'daily',
      }),
      step.let('vaultBefore', expression.accountField(vault, 'lamports'), 'snapshotVaultBefore'),
      vaultSystemTransfer({
        systemProgram: account.fixed('systemProgram'),
        from: vault,
        to: recipient,
        lamports: amount,
        label: 'payFromVault',
      }),
      step.require(
        expression.equal(
          expression.subtract(expression.variable('vaultBefore'), expression.accountField(vault, 'lamports')),
          amount,
        ),
        'exactVaultDebit',
      ),
    ],
  });

  const compiled = compileTemplate(aiAgentPaymentVault, {
    templateFlags: TEMPLATE_FLAG_IMMUTABLE,
  });
  // #endregion policy-vault-daily-limit
  return compiled;
}

/** Key steps of the Deferred Squads swap PolicyVault template (`docs/examples/policy-vaults.md`). */
export function deferredSquadsSwapKeySteps(): CompiledTemplate {
  const routeArgs = expression.input('routeArgs');
  const routeLen = expression.variable('routeLen');

  const template = defineTemplate({
    inputs: { routeArgs: { type: 'bytes', maxLength: JUPITER_ROUTE_MAX_ARGS_LENGTH } },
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
    },
    accountGroups: ['routeAccounts'],
    steps: [
      step.let('inAmount', expression.readBoundParam(0, 'u64'), 'readBoundInAmount'),
      step.let('routeLen', expression.bytesLength(routeArgs), 'measureRouteArgs'),
      step.require(
        expression.greaterThanOrEqual(routeLen, expression.u64(JUPITER_ROUTE_MIN_ARGS_LENGTH)),
        'routeArgsWellFormed',
      ),
      // #region deferred-squads-swap-steps
      // 1. Bind destination ATA and vault source ownership.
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

      // 2. Verify Pyth PriceUpdateV2 (`Full`, bound feedId, fresh).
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

      // 3. Inspect Jupiter routeArgs: zero platform fee and exact bound inAmount.
      step.require(
        expression.equal(
          expression.readBytes(routeArgs, expression.subtract(routeLen, expression.u64(1)), 'u8'),
          expression.u64(0),
        ),
        'zeroPlatformFee',
      ),
      step.require(
        expression.equal(
          expression.readBytes(
            routeArgs,
            expression.subtract(routeLen, expression.u64(JUPITER_ROUTE_TAIL_LENGTH)),
            'u64',
          ),
          expression.variable('inAmount'),
        ),
        'routeInAmountMatchesBound',
      ),

      // 4. Strict vault group scan (no allowSignerWritable) preserves CAP_NO_UNSCANNED_GROUPS.
      step.guardSignerGroup({
        group: 'routeAccounts',
        signer: account.fixed('vault'),
        allowed: [account.fixed('sourceAta'), account.fixed('daoDestAta')],
        label: 'guardRouteAccounts',
      }),

      // 5. Vault-signed Jupiter v6 swap.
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
      // #endregion deferred-squads-swap-steps
    ],
  });

  return compileTemplate(template, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
}

/** Key steps of the Pyth stop-loss intent PolicyVault template (`docs/examples/policy-vaults.md`). */
export function pythStopLossKeySteps(): CompiledTemplate {
  const vault = account.fixed('vault');
  const solver = account.fixed('solver');

  const template = defineTemplate({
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
      step.let('oraclePrice', expression.accountData(account.fixed('priceUpdate'), PYTH.price, 'i64')),
      step.let('minOut', expression.readBoundParam(48, 'u64')),
      step.let('sellAmount', expression.readBoundParam(80, 'u64')),
      step.snapshot('vaultSourceBefore', balanceOf('vaultSourceAta')),
      step.snapshot('vaultDestBefore', balanceOf('vaultDestAta')),
      // #region pyth-stop-loss-steps
      // 1. Bind solver to the active RunAsGrant caller and check Pyth stop-loss trigger.
      step.require(expression.equal(expression.accountKey('solver'), expression.grantCaller()), 'solverIsGrantCaller'),
      step.require(
        expression.lessThanOrEqual(expression.variable('oraclePrice'), expression.readBoundParam(32, 'i64')),
        'stopLossTriggered',
      ),

      // 2. Atomic DvP: solver delivers minOutputAmount; vault releases sellAmount.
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

      // 3. Verify both post-settlement token deltas before paying any solver bounty.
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

      // 4. Compute deterministic linear Dutch-auction bounty from grant.ready_slot and pay solver.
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
      // #endregion pyth-stop-loss-steps
    ],
  });

  return compileTemplate(template, { templateFlags: TEMPLATE_FLAG_IMMUTABLE });
}

/** Protocol creation fee configuration and fee-enabled creation builders (`docs/guide/template-lifecycle.md`). */
export async function feeConfigExample(input: {
  upgradeAuthority: Address;
  feeAuthority: Address;
  treasury: Address;
  creator: Address;
  compiled: CompiledTemplate;
  owner: Address;
  templateAddress: Address;
  delegate: Address;
}) {
  const { upgradeAuthority, feeAuthority, treasury, creator, compiled, owner, templateAddress, delegate } = input;
  // #region fee-config
  // 1. Initialize the singleton FeeConfig PDA (signed by the program upgrade authority).
  const initIx = await buildKitInitFeeConfigInstruction({
    upgradeAuthority,
    authority: feeAuthority,
    treasury,
    templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
    grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
  });

  // 2. Update fees or rotate treasury/authority later (signed by current FeeConfig.authority).
  const updateIx = await buildKitUpdateFeeConfigInstruction({
    authority: feeAuthority,
    newAuthority: feeAuthority,
    newTreasury: treasury,
    templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
    grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
  });

  // 3. Pass `feeTreasury` on template and grant creations whenever the active fee is > 0.
  const createTplIx = await buildKitCreateTemplateInstruction({
    compiled,
    creator,
    templateId: 7,
    immutable: true,
    feeTreasury: treasury,
  });

  const createGrantIx = await buildKitCreateGrantInstruction({
    owner,
    templateAddress,
    salt: 0,
    grantId: 0,
    delegate,
    feeTreasury: treasury,
  });
  // #endregion fee-config
  return { initIx, updateIx, createTplIx, createGrantIx };
}

/** Ephemeral `RunInline` with a Lighthouse post-condition trailer (`docs/guide/template-lifecycle.md`). */
export function postConditionTrailerExample(input: {
  compiled: CompiledTemplate;
  vault: TransactionSigner;
  destination: Address;
}) {
  const { compiled, vault, destination } = input;
  // #region post-condition-trailer
  const ix = buildKitRunInlineInstruction({
    compiled,
    accounts: {
      systemProgram: { address: SYSTEM_PROGRAM_ADDRESS },
      vault: { address: vault.address, signer: vault },
      destination: { address: destination },
    },
    inputs: { reserve: 2_000_000n },
    postConditions: [postConditions.solMaxDebit('vault', 500_000_000n)],
  });
  // #endregion post-condition-trailer
  return ix;
}

/** Bounding an untrusted swap in a 23-byte Lighthouse trailer (`docs/guide/template-lifecycle.md`). */
export function swapPostConditionsExample(input: {
  compiled: CompiledTemplate;
  templateAddress: Address;
  accounts: Readonly<Record<string, KitAccountBinding>>;
  inputs: Readonly<Record<string, RunInputValue>>;
}) {
  const { compiled, templateAddress, accounts, inputs } = input;
  // #region swap-post-conditions
  const ix = buildKitRunCheckedInstruction({
    compiled,
    templateAddress,
    accounts,
    inputs,
    postConditions: [
      postConditions.tokenMaxDebit('sourceAta', 1_000_000_000n), // spend at most 1 wSOL
      postConditions.tokenMinDelta('destinationAta', 150_000_000n), // receive at least 150 USDC (even if ATA starts uncreated)
      postConditions.tokenAuthorityUnchanged('sourceAta'), // block SPL::Approve / SetAuthority hijacks
    ],
  });
  // #endregion swap-post-conditions
  return ix;
}

/** Pinning `expectedPayloadHash` and `requiredCapFlags` on chain (`docs/guide/trust-model.md`). */
export function runCheckedExample(input: {
  compiled: CompiledTemplate;
  templateAddress: Address;
  vault: TransactionSigner;
  destination: Address;
}) {
  const { compiled, templateAddress, vault, destination } = input;
  // #region run-checked
  const SAFE_POLICY =
    capabilityFlag.allProgramsPinned |
    capabilityFlag.noSelfReentry |
    capabilityFlag.noClockBranch |
    capabilityFlag.noUnscannedGroups |
    capabilityFlag.immutable;

  const ix = buildKitRunCheckedInstruction({
    compiled,
    templateAddress,
    expectedPayloadHash: compiled.hash,
    requiredCapFlags: SAFE_POLICY,
    accounts: {
      systemProgram: { address: SYSTEM_PROGRAM_ADDRESS },
      vault: { address: vault.address, signer: vault },
      destination: { address: destination },
    },
    inputs: { reserve: 2_000_000n },
  });
  // #endregion run-checked
  return ix;
}

/** Compile-time module inlining with built-in protocol adapters (`docs/guide/accounts-and-cpis.md`). */
export function inlineModuleExample(): CompiledTemplate {
  // #region inline-module
  const pyth = pythPriceAdapter({ maxAgeSeconds: 60 });
  const jup = jupiterRouteAdapter({ maxPlatformFeeBps: 0n });

  const oracleSwap = defineTemplate({
    accounts: {},
    steps: [
      step.inline(pyth, { prefix: 'oracle', bindExports: { price: 'oraclePrice' } }),
      step.inline(jup, { prefix: 'swap' }),
      step.require(expression.greaterThan(expression.variable('oraclePrice'), expression.i64(0))),
    ],
  });

  const compiled = compileTemplate(oracleSwap);
  // #endregion inline-module
  return compiled;
}

/** Overview template shown in `docs/guide/mental-model.md`. */
export function mentalModelTemplate(): CompiledTemplate {
  // #region mental-model-template
  const template = defineTemplate({
    // Inputs: typed values the caller supplies with each run.
    inputs: { reserve: { type: 'u64' } },

    // Accounts: constraints enforced before step 0 runs.
    accounts: {
      systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
      treasury: { signer: true, writable: true },
    },

    // Batch: a row of accounts and row inputs repeated once per recipient.
    batch: {
      maxIterations: 8,
      row: { recipient: { writable: true } },
      rowInputs: { amount: { type: 'u64' } },
    },

    // Steps: execute top to bottom inside Frame 1.
    steps: [
      step.forEach([
        systemTransfer({
          systemProgram: account.fixed('systemProgram'),
          from: account.fixed('treasury'),
          to: account.iteration('recipient'),
          lamports: expression.rowInput('amount'),
        }),
      ]),
      step.require(
        expression.greaterThanOrEqual(
          expression.accountField(account.fixed('treasury'), 'lamports'),
          expression.input('reserve'),
        ),
        'keepsReserve',
      ),
    ],
  });
  // #endregion mental-model-template
  return compileTemplate(template);
}

/** Named input wire-type showcase (`docs/guide/expressions.md`). */
export function namedInputTypesTemplate(): CompiledTemplate {
  // #region named-input-types
  const template = defineTemplate({
    inputs: {
      amount: { type: 'u64' },
      deadline: { type: 'i64' },
      slippageBps: { type: 'u16' }, // 2 wire bytes -> widens to u64
      exponent: { type: 'i32' }, // 4 wire bytes -> sign-extends to i64
      enabled: { type: 'bool' },
      routeData: { type: 'bytes', maxLength: 512 },
    },
    accounts: {},
    steps: [step.require(expression.input('enabled'))],
  });
  // #endregion named-input-types
  return compileTemplate(template);
}

/** Checked math, `signedDelta`, `multiplyDivide`, and `powerOfTen` (`docs/guide/expressions.md`). */
export function expressionsMathTemplate(): CompiledTemplate {
  const balanceBefore = expression.snapshot('before');
  const balanceAfter = expression.accountData(account.fixed('vault'), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64');

  // #region expressions-math
  // Exact signed balance delta (`after - before`) without unsigned underflow:
  const netChange = expression.signedDelta(balanceAfter, balanceBefore, 'i128');

  // Decimal-scaled quote rounded up:
  const decimals = expression.accountData(account.fixed('mint'), 44, 'u8');
  const cost = expression.cast(
    'u64',
    expression.multiplyDivide(
      expression.cast('u128', expression.input('amount')),
      expression.cast('u128', expression.input('price')),
      expression.powerOfTen(decimals),
      'up',
    ),
  );
  // #endregion expressions-math

  const template = defineTemplate({
    inputs: { amount: { type: 'u64' }, price: { type: 'u64' } },
    accounts: {
      vault: {
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: TOKEN_ACCOUNT_LENGTH,
      },
      mint: {
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: 82,
      },
    },
    steps: [
      step.snapshot('before', balanceAfter),
      step.require(expression.greaterThanOrEqual(netChange, expression.i128(0))),
      step.require(expression.greaterThan(cost, expression.u64(0))),
    ],
  });

  return compileTemplate(template);
}

/** Structured `step.if` / `else` branching (`docs/guide/expressions.md`). */
export function expressionsIfElseTemplate(): CompiledTemplate {
  const template = defineTemplate({
    inputs: { scale: { type: 'i64' }, initial: { type: 'u128' } },
    accounts: {},
    steps: [
      step.let('scale', expression.input('scale')),
      step.let('scaled', expression.input('initial')),
      // #region expressions-if-else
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
      // #endregion expressions-if-else
      step.require(expression.greaterThan(expression.variable('scaled'), expression.u128(0))),
    ],
  });

  return compileTemplate(template);
}

/** Early exit with `step.breakIf` inside a carried `forEach` loop (`docs/guide/loops.md`). */
export function loopBreakIfTemplate(): CompiledTemplate {
  const template = defineTemplate({
    accounts: {
      systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
      treasury: { signer: true, writable: true },
    },
    batch: {
      maxIterations: 8,
      minIterations: 1,
      row: { creditor: { writable: true } },
      rowInputs: { owed: { type: 'u64' } },
    },
    steps: [
      step.let('remaining', expression.accountField(account.fixed('treasury'), 'lamports')),
      // #region loop-break-if
      step.forEach(
        [
          step.breakIf(expression.equal(expression.variable('remaining'), expression.u64(0))),
          step.let('pay', expression.min(expression.variable('remaining'), expression.rowInput('owed'))),
          systemTransfer({
            systemProgram: account.fixed('systemProgram'),
            from: account.fixed('treasury'),
            to: account.iteration('creditor'),
            lamports: expression.variable('pay'),
          }),
          step.assign('remaining', expression.subtract(expression.variable('remaining'), expression.variable('pay'))),
        ],
        { carry: ['remaining'] },
      ),
      // #endregion loop-break-if
    ],
  });

  return compileTemplate(template);
}

/** Anti-drain guard for forwarded account groups (`docs/guide/guardrails.md`). */
export function guardSignerGroupTemplate(): CompiledTemplate {
  const template = defineTemplate({
    accounts: {
      trader: { signer: true },
      sourceAta: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: TOKEN_ACCOUNT_LENGTH,
      },
      destinationAta: {
        writable: true,
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: TOKEN_ACCOUNT_LENGTH,
      },
    },
    accountGroups: ['routeAccounts'],
    steps: [
      // #region guard-signer-group
      step.guardSignerGroup({
        group: 'routeAccounts',
        signer: account.fixed('trader'),
        allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
        requireSortedUnique: false, // optional: require strictly ascending unique addresses
      }),
      // #endregion guard-signer-group
    ],
  });

  return compileTemplate(template);
}

/** Exact signed balance delta check (`docs/guide/guardrails.md`). */
export function signedDeltaTemplate(): CompiledTemplate {
  const template = defineTemplate({
    accounts: {
      vault: {
        owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES],
        minDataLength: TOKEN_ACCOUNT_LENGTH,
      },
    },
    steps: [
      // #region signed-delta
      step.snapshot('before', expression.accountData(account.fixed('vault'), 64, 'u64')),
      // ... CPI that may credit or debit vault ...
      step.let(
        'delta',
        expression.signedDelta(
          expression.accountData(account.fixed('vault'), 64, 'u64'),
          expression.snapshot('before'),
          'i128',
        ),
      ),
      step.require(expression.greaterThanOrEqual(expression.variable('delta'), expression.i128(-50_000n)), 'boundedNetLoss'),
      // #endregion signed-delta
    ],
  });

  return compileTemplate(template);
}

/** Supplying an off-chain PDA bump (`docs/guide/guardrails.md`). */
export function assertPdaBumpTemplate(): CompiledTemplate {
  const template = defineTemplate({
    inputs: {
      positionId: { type: 'u64' },
      positionBump: { type: 'u8' },
    },
    accounts: {
      protocolProgram: { executable: true, address: PLACEHOLDER_PROGRAM_BYTES },
      owner: {},
      position: {},
    },
    steps: [
      // #region assert-pda-bump
      assertPda({
        account: account.fixed('position'),
        program: account.fixed('protocolProgram'),
        seeds: [
          expression.bytes(new TextEncoder().encode('position')),
          expression.accountField(account.fixed('owner'), 'key'),
          expression.input('positionId'),
        ],
        bump: expression.input('positionBump'), // computed off chain, 0..=255
      }),
      // #endregion assert-pda-bump
    ],
  });

  return compileTemplate(template);
}

/** Stateless Merkle allowlist binding per-caller cap (`docs/guide/guardrails.md`). */
export function merkleLeafPartsTemplate(): CompiledTemplate {
  const template = defineTemplate({
    inputs: {
      callerCap: { type: 'u64' },
      allowlistProof: { type: 'bytes', maxLength: 256 },
    },
    accounts: {
      actor: { signer: true },
    },
    steps: [
      // #region merkle-leaf-parts
      merkleAllowlist({
        leafParts: [
          data.literal(new TextEncoder().encode('BVM2CAP1')),
          data.encode('pubkey', expression.accountKey('actor')),
          data.encode('u64', expression.input('callerCap')),
        ],
        root: ALLOWLIST_ROOT,
        proof: expression.input('allowlistProof'),
        label: 'callerInAllowlist',
      }),
      // #endregion merkle-leaf-parts
    ],
  });

  return compileTemplate(template);
}

/** Off-chain Merkle tree builder (`docs/guide/guardrails.md`). */
export function buildMerkleTreeExample(allowedAddresses: readonly string[]) {
  // #region build-merkle-tree
  const leaves = allowedAddresses.map((addr) => hashMerkleLeaf(addressBytes(addr)));
  const tree = buildMerkleTree(leaves, 'sorted');
  // Pin `tree.root` in your template; pass `tree.proofFor(callerIndex)` as the `proof` input.
  // #endregion build-merkle-tree
  return tree;
}
