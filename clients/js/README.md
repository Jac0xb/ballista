# `@jac0xb/ballista`

TypeScript SDK for [Ballista](https://ballista.sh/). Author, compose, compile, inspect, and disassemble `BVM2` templates, build all 16 instructions (`0..=15`) with optional Lighthouse post-condition trailers, manage `PolicyVault` grants and SOL-only `FeeConfig` accounts, and decode errors and `BEV2` / `OP_EMIT` logs.

Templates compiled with `compileTemplate` produce byte-for-byte identical `BVM2` bytecode to the Rust SDK (`ballista-sdk`).

> [!WARNING]
> **Pre-release, unaudited, not on mainnet.** The program (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is unaudited, upgradeable, and not deployed to mainnet. Build from this repository for localnet or devnet testing, and do not use it with real mainnet funds until independent audits finish and an immutable release is deployed. See [Security details](https://ballista.sh/guide/security#audit-status).

## What it covers

- **Verified templates (`BVM2`):** Define accounts, typed inputs, checked 64- and 128-bit math, loops, guards, and CPIs with Zod schemas (`defineTemplate`, `defineModule`, `step.inline`). Run `inspectTemplate` and `disassembleTemplate` off chain before signing.
- **Direct runs and post-conditions:** Build `Run`, hash- and capability-pinned [`RunChecked`](https://ballista.sh/guide/trust-model#run-checked), or zero-rent [`RunInline`](https://ballista.sh/guide/template-lifecycle#run-inline) instructions. Append up to 16 [Lighthouse post-condition checks](https://ballista.sh/guide/template-lifecycle#post-condition-trailers) (`postConditions.*`) to any run inside Frame 1.
- **`PolicyVault` and `Grant`:** Build immutable vault policies with `vaultSystemTransfer`, `vaultTokenTransfer`, `grantDailyLimit`, `encodeBoundParams`, and `hashBoundParams`. Create, revoke, close, and run grants (`buildCreateGrantInstruction`, `buildRevokeGrantInstruction`, `buildCloseGrantInstruction`, `buildRunAsGrantInstruction`), rescue funds with `buildVaultOwnerInvokeInstruction`, and decode on-chain state with `decodeGrantAccount`. See [Policy vaults & grants](https://ballista.sh/guide/policy-vaults).
- **Zero-fee runs, flat SOL creation fees:** Every execution (`Run`, `RunChecked`, `RunInline`, `RunAsGrant`, `VaultOwnerInvoke`), chunk upload, revocation, and close charges `0` protocol fee. Template creation (`CreateTemplate` / `FinalizeTemplate`) and grant creation (`CreateGrant`) charge a flat SOL fee only when the singleton [`FeeConfig`](https://ballista.sh/guide/template-lifecycle#protocol-creation-fees) PDA is initialized (defaults: `0.01 SOL` per template, `0.002 SOL` per grant; hard-capped at `0.1 SOL` and `0.02 SOL`; `0` on uninitialized localnet). Manage and inspect fees with `buildInitFeeConfigInstruction`, `buildUpdateFeeConfigInstruction`, `decodeFeeConfigAccount`, and the optional `feeTreasury` option on creation builders.

## Entry points

- **`@jac0xb/ballista` (zero RPC dependency):** Template authoring, `BVM2` compiler, built-in adapters (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`), PDA/ATA and Merkle helpers (`assertPda`, `assertAta`, `merkleAllowlist`), instruction codecs (`0..=15`), post-condition trailer codecs, account decoders (`decodeTemplateAccount`, `decodeGrantAccount`, `decodeFeeConfigAccount`), and error/event decoders (`explainRunError`, `decodeBallistaProgramData`).
- **`@jac0xb/ballista/kit` (`@solana/kit` v8 peer dependency):** PDA derivation (`getTemplateAddress`, `findPolicyVaultAddress`, `findGrantAddress`, `findFeeConfigAddress`, `findProgramDataAddress`, `findFreeTemplateId`), RPC account fetchers (`fetchGrantAccount`, `fetchFeeConfigAccount`), Kit instruction builders (`buildKit*Instruction`, `buildKitTemplateUploadPlan`, `buildKitResumeTemplateUploadPlan`), transaction sizing (`measureInstructionInTransaction`, `measureTransactionMessage`), and `createComputeUnitProvider().estimateAndSet()` for compute and 32 KiB loaded-account-data headroom.

## Install

The package is not on npm yet. Build and pack it from this repository (requires Node.js 22+ and pnpm):

```bash
pnpm install && pnpm build:sdk
(cd clients/js && npm pack)
npm install ./clients/js/jac0xb-ballista-1.0.0.tgz @solana/kit@8
```

## Example

Define and compile a template that transfers SOL and asserts the exact debit from a live snapshot:

```ts
import {
  SYSTEM_PROGRAM_ADDRESS_BYTES,
  account,
  compileTemplate,
  defineTemplate,
  expression,
  step,
  systemTransfer,
} from '@jac0xb/ballista';

const task = defineTemplate({
  inputs: { amount: { type: 'u64' } },
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    sender: { signer: true, writable: true },
    recipient: { writable: true },
  },
  steps: [
    step.snapshot('before', expression.accountField(account.fixed('sender'), 'lamports')),
    systemTransfer({
      systemProgram: account.fixed('systemProgram'),
      from: account.fixed('sender'),
      to: account.fixed('recipient'),
      lamports: expression.input('amount'),
    }),
    step.require(
      expression.equal(
        expression.accountField(account.fixed('sender'), 'lamports'),
        expression.subtract(expression.snapshot('before'), expression.input('amount')),
      ),
      'exactDebit',
    ),
  ],
});

const compiled = compileTemplate(task);
```

`assertPda` checks canonical program-derived addresses and `assertAta` checks Associated Token Program `[owner, tokenProgram, mint]` derivations. Both are address assertions, not PDA signers.

## Documentation

- [Getting started](https://ballista.sh/guide/getting-started)
- [TypeScript SDK reference](https://ballista.sh/reference/typescript)
- [Policy vaults & grants](https://ballista.sh/guide/policy-vaults)
- [Trust & capabilities](https://ballista.sh/guide/trust-model)
- [Lifecycle, `RunInline`, fees & trailers](https://ballista.sh/guide/template-lifecycle)
