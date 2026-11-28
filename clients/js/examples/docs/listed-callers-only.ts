/**
 * Zero-rent Merkle allowlist (`OP_SHA256` + `OP_VERIFY_MERKLE`):
 * Only callers who supply a valid sorted-pair SHA-256 Merkle proof against the pinned allowlist
 * root can execute the guarded call — zero rent-bearing PDA accounts required!
 */
// #region template
import {
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  account,
  data,
  defineTemplate,
  expression,
  merkleAllowlist,
  step,
} from '@jac0xb/ballista';

const PROTOCOL_PROGRAM = SYSTEM_PROGRAM_ADDRESS_BYTES;
const CALL_DATA = Uint8Array.of(2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0);

/** Pinned 32-byte Merkle root committing the allowed caller pubkeys. */
export const ALLOWLIST_ROOT = new Uint8Array(32).fill(7);

/** Only allowlisted callers make the call (zero-rent stateless Merkle proof). */
export const listedCallersOnly = defineTemplate({
  inputs: {
    /** Sorted-pair SHA-256 Merkle proof (32 bytes per tree level). */
    proof: { type: 'bytes', maxLength: 256 },
  },
  accounts: {
    caller: { signer: true, writable: true },
    protocolProgram: { executable: true, address: PROTOCOL_PROGRAM },
    pool: { writable: true },
  },
  steps: [
    merkleAllowlist({
      member: expression.accountKey('caller'),
      root: ALLOWLIST_ROOT,
      proof: expression.input('proof'),
      label: 'listed',
    }),
    step.invoke({
      program: account.fixed('protocolProgram'),
      accounts: [
        { account: account.fixed('caller'), signer: true, writable: true },
        { account: account.fixed('pool'), signer: false, writable: true },
      ],
      data: [data.literal(CALL_DATA)],
    }),
  ],
});
// #endregion template

// #region run
import type { Address } from '@solana/kit';

import { compileTemplate } from '@jac0xb/ballista';
import { SYSTEM_PROGRAM_ADDRESS, buildKitRunInstruction } from '@jac0xb/ballista/kit';

const PROTOCOL_PROGRAM_ADDRESS = SYSTEM_PROGRAM_ADDRESS;

export function runListedCallersOnly(run: {
  templateAddress: Address;
  caller: Address;
  pool: Address;
  proof: Uint8Array;
}) {
  const compiled = compileTemplate(listedCallersOnly);
  return buildKitRunInstruction({
    compiled,
    templateAddress: run.templateAddress,
    inputs: { proof: run.proof },
    accounts: {
      caller: { address: run.caller },
      protocolProgram: { address: PROTOCOL_PROGRAM_ADDRESS },
      pool: { address: run.pool },
    },
  });
}
// #endregion run
