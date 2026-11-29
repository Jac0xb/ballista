import type { Address, Instruction } from '@solana/kit';

import { buildKitRunInstruction, type KitAccountBinding } from '@jac0xb/ballista/kit';
import { compiled } from '../pyth-fresh-price-gate.js';
import { JUPITER_V6, splitJupiterRoute } from '../shared.js';
import { TOKEN_PROGRAM, at, pinned } from './programs.js';

export function buildPythGateRun(input: {
  templateAddress: Address;
  priceUpdate: Address;
  feedId: Uint8Array;
  exponent: bigint;
  actor: Address;
  sourceAta: Address;
  destinationAta: Address;
  maximumAge: bigint;
  maximumConfidence: bigint;
  floorPrice: bigint;
  ceilingPrice: bigint;
  routeData: Uint8Array;
  actionAccounts: readonly KitAccountBinding[];
}): Instruction {
  const route = splitJupiterRoute(input.routeData);
  return buildKitRunInstruction({
    compiled,
    templateAddress: input.templateAddress,
    inputs: {
      feedId: input.feedId,
      exponent: input.exponent,
      maximumAge: input.maximumAge,
      maximumConfidence: input.maximumConfidence,
      floorPrice: input.floorPrice,
      ceilingPrice: input.ceilingPrice,
      routeArgs: route.args,
    },
    accounts: {
      priceUpdate: at(input.priceUpdate),
      actionProgram: pinned(JUPITER_V6),
      tokenProgram: pinned(TOKEN_PROGRAM),
      actor: at(input.actor),
      sourceAta: at(input.sourceAta),
      destinationAta: at(input.destinationAta),
    },
    accountGroups: { actionAccounts: input.actionAccounts },
  });
}
