// #region template
import {
  TOKEN_PROGRAM_ADDRESS_BYTES,
  account,
  data,
  defineTemplate,
  expression,
  step,
} from '@jac0xb/ballista';
import { JUPITER_V6, addressBytes } from '../protocols/shared.js';

/**
 * One swap over a caller-supplied route guarded by `OP_GUARD_SIGNER_GROUP` so no other writable
 * token account, delegate, close authority, or mint authority of `user` can be drained, while
 * permitting `user`'s own wallet key when inner DEX venues (e.g. Meteora DLMM, Raydium CLMM)
 * repeat it inside the route group and fee-payer promotion marks it writable.
 */
export const swapThroughACheckedRoute = defineTemplate({
  inputs: { route: { type: 'bytes', maxLength: 256 } },
  accounts: {
    jupiter: { executable: true, address: addressBytes(JUPITER_V6) },
    tokenProgram: { executable: true, address: TOKEN_PROGRAM_ADDRESS_BYTES },
    user: { signer: true },
    source: { writable: true },
    destination: { writable: true },
  },
  accountGroups: ['amm'],
  steps: [
    step.guardSignerGroup({
      group: 'amm',
      signer: account.fixed('user'),
      allowed: [account.fixed('source'), account.fixed('destination')],
      allowSignerWritable: true,
      label: 'noOtherUserTokenAccount',
    }),
    step.invoke({
      program: account.fixed('jupiter'),
      accounts: [
        { account: account.fixed('tokenProgram'), signer: false, writable: false },
        { account: account.fixed('user'), signer: true, writable: false },
        { account: account.fixed('source'), signer: false, writable: true },
        { account: account.fixed('destination'), signer: false, writable: true },
      ],
      accountGroup: 'amm',
      data: [data.encode('bytes', expression.input('route'))],
    }),
  ],
});
// #endregion template

// #region run
import { address, type Address } from '@solana/kit';

import { compileTemplate } from '@jac0xb/ballista';
import { buildKitRunInstruction, type KitAccountBinding } from '@jac0xb/ballista/kit';

const TOKEN_PROGRAM = address('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA');

export function runSwapThroughACheckedRoute(run: {
  templateAddress: Address;
  user: Address;
  source: Address;
  destination: Address;
  route: Uint8Array;
  pools: readonly KitAccountBinding[];
}) {
  return buildKitRunInstruction({
    compiled: compileTemplate(swapThroughACheckedRoute),
    templateAddress: run.templateAddress,
    accounts: {
      jupiter: { address: address(JUPITER_V6) },
      tokenProgram: { address: TOKEN_PROGRAM },
      user: { address: run.user },
      source: { address: run.source },
      destination: { address: run.destination },
    },
    inputs: { route: run.route },
    accountGroups: { amm: run.pools },
  });
}
// #endregion run
