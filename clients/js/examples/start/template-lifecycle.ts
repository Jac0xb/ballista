/**
 * Template lifecycle (`docs/guide/template-lifecycle.md`): upload a template too large for one
 * transaction, and resume an upload that stopped partway. The regions continue Getting started, so
 * they use its helpers and don't import what it already imports. Start the local validator Getting
 * started describes, then run:
 *
 *   pnpm --dir clients/js exec tsx examples/start/template-lifecycle.ts
 */
import { compileTemplate } from '@jac0xb/ballista';
import { buildKitTemplateUploadPlan } from '@jac0xb/ballista/kit';
import { signedQuoteSettlement } from '../protocols/signed-quote-settlement.js';
import { emptyMessage, fundedSigner, rpc, send } from './connect.js';

// Under BVM2, every protocol template fits in a single transaction. Passing a smaller chunk cap
// here demonstrates the chunked Begin -> WriteChunk -> Finalize upload and resume lifecycle.
const compiled = compileTemplate(signedQuoteSettlement);
const creator = await fundedSigner();

// #region upload
const plan = await buildKitTemplateUploadPlan({
  compiled,
  creator: creator.address,
  templateId: 42,
  // Size each instruction to fit the transactions `send` builds.
  transactionMessage: await emptyMessage(creator),
  maxInstructionDataBytes: 400,
});
for (const { kind, offset, instruction } of plan.instructions) {
  await send(creator, [instruction]);
  console.log(kind, offset ?? '');
}
// #endregion upload

// An upload of the same template as ID 43 that stopped after its first write.
const interrupted = await buildKitTemplateUploadPlan({
  compiled,
  creator: creator.address,
  templateId: 43,
  transactionMessage: await emptyMessage(creator),
  maxInstructionDataBytes: 400,
});
for (const { instruction } of interrupted.instructions.slice(0, 2)) {
  await send(creator, [instruction]);
}

// #region resume
import { fetchEncodedAccount } from '@solana/kit';
import { buildKitResumeTemplateUploadPlan, getTemplateAddress } from '@jac0xb/ballista/kit';

// Plan only the writes the account is missing, then the finalize.
const [templateAddress] = await getTemplateAddress(creator.address, 43);
const stored = await fetchEncodedAccount(rpc, templateAddress);
if (!stored.exists) throw new Error('No upload to resume');
const resumed = await buildKitResumeTemplateUploadPlan({
  compiled,
  account: stored.data,
  creator: creator.address,
  templateId: 43,
  transactionMessage: await emptyMessage(creator),
});
for (const { instruction } of resumed.instructions) {
  await send(creator, [instruction]);
}
// #endregion resume
