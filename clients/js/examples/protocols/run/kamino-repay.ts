// #region run
import type { Address, Instruction } from '@solana/kit';

import { buildKitRunInstruction, type KitAccountBinding } from '@jac0xb/ballista/kit';
import { compiled } from '../kamino-repay-swap-output.js';
import { JUPITER_V6, KAMINO_LEND, SYSVAR_INSTRUCTIONS, splitJupiterRoute } from '../shared.js';
import { KAMINO_FARMS_PROGRAM, kaminoFarmPair, type KaminoFarm } from './kamino.js';
import { TOKEN_PROGRAM, at, pinned } from './programs.js';

export function buildKaminoRepayRun(input: {
  templateAddress: Address;
  borrower: Address;
  collateralAta: Address;
  borrowedAssetAta: Address;
  obligation: Address;
  lendingMarket: Address;
  lendingMarketAuthority: Address;
  repayReserve: Address;
  reserveLiquidityMint: Address;
  reserveLiquiditySupply: Address;
  debtFarm?: KaminoFarm;
  routeData: Uint8Array;
  minimumRepayment: bigint;
  routeAccounts: readonly KitAccountBinding[];
}): Instruction {
  const route = splitJupiterRoute(input.routeData);
  return buildKitRunInstruction({
    compiled,
    templateAddress: input.templateAddress,
    inputs: {
      routeArgs: route.args,
      minimumRepayment: input.minimumRepayment,
    },
    accounts: {
      jupiter: pinned(JUPITER_V6),
      kamino: pinned(KAMINO_LEND),
      tokenProgram: pinned(TOKEN_PROGRAM),
      instructionsSysvar: pinned(SYSVAR_INSTRUCTIONS),
      borrower: at(input.borrower),
      collateralAta: at(input.collateralAta),
      borrowedAssetAta: at(input.borrowedAssetAta),
      obligation: at(input.obligation),
      lendingMarket: at(input.lendingMarket),
      repayReserve: at(input.repayReserve),
      reserveLiquidityMint: at(input.reserveLiquidityMint),
      reserveLiquiditySupply: at(input.reserveLiquiditySupply),
    },
    accountGroups: {
      routeAccounts: input.routeAccounts,
      farmAccounts: [
        ...kaminoFarmPair(input.debtFarm),
        { address: input.lendingMarketAuthority },
        KAMINO_FARMS_PROGRAM,
      ],
    },
  });
}
// #endregion run
