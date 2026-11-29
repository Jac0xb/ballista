/** Liquidate with a minimum payout: docs/examples/protocols/kamino-liquidate.md. */
// #region template
import {
  TOKEN_2022_PROGRAM_ADDRESS_BYTES,
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  data,
  defineTemplate,
  expression,
  step,
} from '@jac0xb/ballista';
import {
  KAMINO_LEND,
  KAMINO_LIQUIDATE,
  SYSVAR_INSTRUCTIONS,
  TOKEN_ACCOUNT_AMOUNT_OFFSET,
  TOKEN_ACCOUNT_LENGTH,
  TOKEN_ACCOUNT_OWNER_OFFSET,
  addressBytes,
} from './shared.js';

const TOKEN_PROGRAMS = [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES];

export const kaminoLiquidateWithProof = defineTemplate({
  inputs: {
    liquidityAmount: { type: 'u64' },
    minAcceptableReceived: { type: 'u64' },
    minimumBounty: { type: 'u64' },
  },
  accounts: {
    kamino: { executable: true, address: addressBytes(KAMINO_LEND) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    instructionsSysvar: { address: addressBytes(SYSVAR_INSTRUCTIONS) },
    liquidator: { signer: true },
    obligation: { writable: true },
    lendingMarket: {},
    lendingMarketAuthority: {},
    repayReserve: { writable: true },
    repayReserveLiquidityMint: {},
    repayReserveLiquiditySupply: { writable: true },
    withdrawReserve: { writable: true },
    withdrawReserveLiquidityMint: {},
    withdrawReserveCollateralMint: { writable: true },
    withdrawReserveCollateralSupply: { writable: true },
    withdrawReserveLiquiditySupply: { writable: true },
    withdrawReserveFeeReceiver: { writable: true },
    userSourceLiquidity: { writable: true },
    userDestinationCollateral: {
      writable: true,
      owners: TOKEN_PROGRAMS,
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
    userDestinationLiquidity: {
      writable: true,
      owners: TOKEN_PROGRAMS,
      minDataLength: TOKEN_ACCOUNT_LENGTH,
    },
  },
  accountGroups: ['farmAccounts'],
  steps: [
    step.require(
      expression.equal(
        expression.accountData(account.fixed('userDestinationLiquidity'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.accountField(account.fixed('liquidator'), 'key'),
      ),
      'bountyGoesToTheLiquidator',
    ),
    step.require(
      expression.equal(
        expression.accountData(account.fixed('userDestinationCollateral'), TOKEN_ACCOUNT_OWNER_OFFSET, 'pubkey'),
        expression.accountField(account.fixed('liquidator'), 'key'),
      ),
      'seizedCollateralGoesToTheLiquidator',
    ),
    step.guardSignerGroup({
      group: 'farmAccounts',
      signer: account.fixed('liquidator'),
      label: 'guardFarmAccounts',
    }),
    step.snapshot(
      'payoutBefore',
      expression.accountData(account.fixed('userDestinationLiquidity'), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64'),
      'readPayoutBefore',
    ),
    step.invoke({
      program: account.fixed('kamino'),
      accounts: [
        { account: account.fixed('liquidator'), signer: true, writable: false },
        { account: account.fixed('obligation'), signer: false, writable: true },
        { account: account.fixed('lendingMarket'), signer: false, writable: false },
        { account: account.fixed('lendingMarketAuthority'), signer: false, writable: false },
        { account: account.fixed('repayReserve'), signer: false, writable: true },
        { account: account.fixed('repayReserveLiquidityMint'), signer: false, writable: false },
        { account: account.fixed('repayReserveLiquiditySupply'), signer: false, writable: true },
        { account: account.fixed('withdrawReserve'), signer: false, writable: true },
        { account: account.fixed('withdrawReserveLiquidityMint'), signer: false, writable: false },
        { account: account.fixed('withdrawReserveCollateralMint'), signer: false, writable: true },
        { account: account.fixed('withdrawReserveCollateralSupply'), signer: false, writable: true },
        { account: account.fixed('withdrawReserveLiquiditySupply'), signer: false, writable: true },
        { account: account.fixed('withdrawReserveFeeReceiver'), signer: false, writable: true },
        { account: account.fixed('userSourceLiquidity'), signer: false, writable: true },
        { account: account.fixed('userDestinationCollateral'), signer: false, writable: true },
        { account: account.fixed('userDestinationLiquidity'), signer: false, writable: true },
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('instructionsSysvar'), signer: false, writable: false },
      ],
      accountGroup: 'farmAccounts',
      data: [
        data.literal(KAMINO_LIQUIDATE),
        data.encode('u64', expression.input('liquidityAmount')),
        data.encode('u64', expression.input('minAcceptableReceived')),
        data.encode('u64', expression.u64(0)),
      ],
      label: 'liquidate',
    }),
    step.require(
      expression.greaterThanOrEqual(
        expression.subtract(
          expression.accountData(account.fixed('userDestinationLiquidity'), TOKEN_ACCOUNT_AMOUNT_OFFSET, 'u64'),
          expression.snapshot('payoutBefore'),
        ),
        expression.input('minimumBounty'),
      ),
      'liquidationPaidTheBounty',
    ),
  ],
});

export const compiled = compileTemplate(kaminoLiquidateWithProof);
// #endregion template
