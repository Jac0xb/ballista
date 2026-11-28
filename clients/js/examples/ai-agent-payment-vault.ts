/**
 * Tamper-proof AI Agent Payment Vault using a PolicyVault and scoped Grant.
 *
 * The user's wallet (owner) creates an immutable PolicyVault and issues a Grant to an AI agent's
 * delegate key. Every run cryptographically enforces:
 * - Per-transaction SOL cap (`bound_params[0..8]`)
 * - Rolling 24h (or custom window) spend limit (`bound_params[8..16]` + `bound_params[16..24]`),
 *   tracked branchlessly inside 16 bytes of `grant.state` via `OP_SELECT` (`CAP_NO_CLOCK_BRANCH`!)
 * - Owner-pinned recipient (`bound_params[24..56]`)
 * - Vault-signed `System::Transfer` via `OP_INVOKE_VAULT_SIGNED` + post-transfer lamport check
 *
 * The AI agent can never exceed its caps, redirect funds, or mutate the grant; the owner can
 * revoke at any time (`RevokeGrant`) or rescue funds unconditionally (`VaultOwnerInvoke`).
 */
import {
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  TEMPLATE_FLAG_IMMUTABLE,
  account,
  compileTemplate,
  defineTemplate,
  encodeBoundParams,
  expression,
  grantDailyLimit,
  planTemplateUpload,
  step,
  vaultSystemTransfer,
} from '@jac0xb/ballista';

/** Exact `grant.state` byte length required by this template: `[windowStartTs: i64, spentInWindow: u64]`. */
export const AI_AGENT_GRANT_STATE_LENGTH = 16;

export interface AiAgentBoundParamsInput {
  perTxCapLamports: bigint | number;
  dailyCapLamports: bigint | number;
  /** Rolling spend window / cooldown duration in seconds (e.g. `86_400n` for 24 hours). */
  windowSeconds: bigint | number;
  /** 32-byte recipient address allowed by this grant. */
  allowedRecipient: Uint8Array;
}

/** Encodes the 56-byte `bound_params` payload hashed into `grant.bound_params_hash`. */
export function encodeAiAgentBoundParams(input: AiAgentBoundParamsInput): Uint8Array {
  return encodeBoundParams([
    { type: 'u64', value: input.perTxCapLamports },
    { type: 'u64', value: input.dailyCapLamports },
    { type: 'i64', value: input.windowSeconds },
    { type: 'pubkey', value: input.allowedRecipient },
  ]);
}

const amount = expression.input('amount');
const vault = account.fixed('vault');
const recipient = account.fixed('recipient');

export const aiAgentPaymentVault = defineTemplate({
  emitEvent: true,
  inputs: {
    amount: { type: 'u64' },
  },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    vault: { vaultSigner: true, writable: true },
    recipient: { writable: true },
  },
  steps: [
    step.require(expression.greaterThan(amount, expression.u64(0)), 'amountIsPositive'),
    step.require(
      expression.lessThanOrEqual(amount, expression.readBoundParam(0, 'u64')),
      'withinPerTxCap',
    ),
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

export const compiledAiAgentPaymentVault = compileTemplate(aiAgentPaymentVault, {
  templateFlags: TEMPLATE_FLAG_IMMUTABLE,
});
export const uploadPlan = planTemplateUpload(compiledAiAgentPaymentVault, 0, { immutable: true });
