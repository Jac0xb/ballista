import type { Address, Instruction } from '@solana/kit';

import { buildKitRunInstruction, type KitAccountBinding } from '@jac0xb/ballista/kit';
import { compiled } from '../jupiter-oracle-checked-swap.js';
import { JUPITER_V6, USDC_MINT, WRAPPED_SOL_MINT, splitJupiterRoute } from '../shared.js';
import { TOKEN_PROGRAM, at, pinned } from './programs.js';

export function buildOracleSwapRun(input: {
  templateAddress: Address;
  priceUpdate: Address;
  trader: Address;
  sourceAta: Address;
  destinationAta: Address;
  routeData: Uint8Array;
  routeAccounts: readonly KitAccountBinding[];
}): Instruction {
  const route = splitJupiterRoute(input.routeData);
  return buildKitRunInstruction({
    compiled,
    templateAddress: input.templateAddress,
    inputs: {
      routeArgs: route.args,
    },
    accounts: {
      jupiter: pinned(JUPITER_V6),
      tokenProgram: pinned(TOKEN_PROGRAM),
      priceUpdate: at(input.priceUpdate),
      trader: at(input.trader),
      sourceAta: at(input.sourceAta),
      destinationAta: at(input.destinationAta),
      sourceMint: pinned(WRAPPED_SOL_MINT),
      destinationMint: pinned(USDC_MINT),
    },
    accountGroups: { routeAccounts: input.routeAccounts },
  });
}
