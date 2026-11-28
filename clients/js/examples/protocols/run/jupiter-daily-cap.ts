import type { Address, Instruction } from '@solana/kit';

import { buildKitRunInstruction, type KitAccountBinding } from '@jac0xb/ballista/kit';
import { compiled } from '../jupiter-daily-cap-swap.js';
import { JUPITER_V6, splitJupiterRoute } from '../shared.js';
import { TOKEN_PROGRAM, at, pinned } from './programs.js';

/**
 * Zero-rent Merkle-allowlisted capped Jupiter swap run.
 * Caller supplies their `callerCap` and sorted-pair SHA-256 `allowlistProof` proving membership
 * in `ALLOWLIST_ROOT` — zero rent-bearing registry accounts needed.
 */
export function buildDailyCapRun(input: {
  templateAddress: Address;
  actor: Address;
  sourceAta: Address;
  destinationAta: Address;
  routeData: Uint8Array;
  callerCap: bigint;
  allowlistProof: Uint8Array;
  actionAccounts: readonly KitAccountBinding[];
}): Instruction {
  const route = splitJupiterRoute(input.routeData);
  return buildKitRunInstruction({
    compiled,
    templateAddress: input.templateAddress,
    inputs: {
      routeArgs: route.args,
      callerCap: input.callerCap,
      allowlistProof: input.allowlistProof,
    },
    accounts: {
      actionProgram: pinned(JUPITER_V6),
      tokenProgram: pinned(TOKEN_PROGRAM),
      actor: at(input.actor),
      sourceAta: at(input.sourceAta),
      destinationAta: at(input.destinationAta),
    },
    accountGroups: { actionAccounts: input.actionAccounts },
  });
}
