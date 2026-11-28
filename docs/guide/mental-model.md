# How it works

A `BVM2` template declares three things: the **inputs** a caller supplies, the **accounts** it touches, and the **steps** it runs. You compile it once — store it on chain (closable or immutable), attach it to a [`PolicyVault`](/guide/policy-vaults), or run it ephemerally with `RunInline` — and every run executes atomically under the same verified rules.

## A template in one screen

This template pays up to eight recipients from a treasury, each with a different amount, and reverts if the treasury drops below `reserve`.

```ts
const template = defineTemplate({
  // Inputs: typed values the caller supplies with each run.
  inputs: { reserve: { type: 'u64' } },

  // Accounts: constraints enforced before step 0 runs.
  accounts: {
    systemProgram: { executable: true, address: SYSTEM_PROGRAM_ADDRESS_BYTES },
    treasury: { signer: true, writable: true },
  },

  // Batch: a row of accounts and row inputs repeated once per recipient.
  batch: {
    maxIterations: 8,
    row: { recipient: { writable: true } },
    rowInputs: { amount: { type: 'u64' } },
  },

  // Steps: execute top to bottom inside Frame 1.
  steps: [
    step.forEach([
      systemTransfer({
        systemProgram: account.fixed('systemProgram'),
        from: account.fixed('treasury'),
        to: account.iteration('recipient'),
        lamports: expression.rowInput('amount'),
      }),
    ]),
    step.require(
      expression.greaterThanOrEqual(
        expression.accountField(account.fixed('treasury'), 'lamports'),
        expression.input('reserve'),
      ),
      'keepsReserve',
    ),
  ],
});
```

## Inputs

Named, typed values sent with each run: `bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, or `bytes` (up to 1,024 bytes). Narrow integer inputs (`u8`, `u16`, `u32`, `i32`) save wire bytes and widen automatically into `u64` or `i64` registers on load. **Row inputs** repeat once per batch row.

Under [`RunAsGrant`](/guide/policy-vaults), templates can also read authenticated **`bound_params`** committed by `grant.bound_params_hash` (`SHA-256`) and up to `128 B` of inline **`grant.state`**.

## Accounts

Each declared account (`AccountConstraint` v2, 16 bytes) specifies:

- **Privileges:** `signer` (external transaction signer), `vaultSigner` (fixed slots only; the active `PolicyVault` PDA under `RunAsGrant`, mutually exclusive with `signer` and `executable`), `executable`, and at most one mutability mode: `writable`, `dynamicWritable` (forwards the transaction's writable bit), or `strictReadonly` (never passed writable to any CPI, even if another instruction in the same transaction marks the account writable).
- **Identity & type pins:** exact `address`, one or two `owners` (for example `[TOKEN_PROGRAM, TOKEN_2022_PROGRAM]`), `minDataLength`, and an optional 1–8 byte `discriminator` pin at any `u16` offset (ideal for Anchor's 8-byte account discriminator).

Steps reference accounts in two ways:

| Reference | Meaning |
| --- | --- |
| `account.fixed('treasury')` | Fixed account passed once per run |
| `account.iteration('recipient')` | Current row's account, valid inside `forEach` only |

Templates can also declare up to 8 caller-sized **[account groups](/guide/accounts-and-cpis#account-groups)** forwarded to a CPI (such as Jupiter swap route pools). A template cannot read arbitrary fields of group members; instead it can read `expression.groupLength(group)` and enforce **`step.guardSignerGroup`** so no writable group member can drain a signer's (or vault signer's) SOL, SPL/Token-2022 tokens, delegate, close authority, or mint authority.

## Steps

Steps execute in order across four typed register banks (`w64`, `w128`, `pk`, `bytes`):

- **Bindings & assertions:** `step.let`, `step.snapshot`, `step.assign`, `step.require`, `step.revalidateAccount` (re-checks owner/size/discriminator mid-run after a CPI).
- **Control flow:** `step.if` / `else` (up to depth 4), `step.forEach`, `step.repeat` (up to 8 non-nested loops), and `step.breakIf` (early loop exit).
- **CPIs & guards:** `step.invoke` (plain CPIs with zero PDA signer seeds), `step.invokeVaultSigned` (`RunAsGrant` only, signed strictly by the active `PolicyVault` PDA), `step.guardSignerGroup`, `step.captureReturnData`.
- **Grant state:** `step.writeGrantState` (updates inline `0..=128 B` grant state during `RunAsGrant`, flushed before Lighthouse post-conditions).
- **Outputs & composition:** `step.emit` (2-slice attributed `Program data:` log), `step.setReturnData`, and compile-time `step.inline` (zero extra CPI frames).

See [Template language](/reference/language#steps) for every step and rule.

## Expressions

Expressions combine inputs, live account metadata (`key`, `owner`, `lamports`, `dataLength`, `isEmpty`, `isWritable`), fixed- or dynamic-offset account reads, `readBytes` / `sliceBytes` on `bytes` values, `sha256` and `verifyMerkle` proofs, `clock` (`slot`, `unixTimestamp`, `epoch`), PDA derivation, Instructions sysvar introspection, and Phase 2 grant expressions (`readBoundParam`, `readBoundParamBytes`, `readGrantState`, `dutchBounty`, and `grantOwner`/`grantDelegate`/`grantCaller`/`grantReadySlot`/`grantExpiryTs`/`grantRunsUsed`/`grantMaxRuns`).

All arithmetic is checked (no silent wrap or truncation): `add`, `subtract`, `multiply`, `divide`, `remainder`, `min`, `max`, `neg`, `abs`, exact `multiplyDivide` (round down or up), `signedDelta` (exact `after - before` without unsigned underflow), `powerOfTen` (`u64` or `u128`), shifts, bitwise ops, comparisons, boolean logic, casts (`u64`, `i64`, `u128`, `i128`), and `select`.

## Verify once, run safely

When you store a template (`CreateTemplate` or `BeginTemplate` → `WriteTemplateChunk` → `FinalizeTemplate`), Ballista runs its linear-time static verifier once and stamps a 48-byte [`CapabilityManifest`](/guide/capabilities) into the 128-byte account header:

- **Closable by default, or opt-in `IMMUTABLE`:** Creators reclaim rent with `CloseTemplate` unless they pass `immutable: true` at creation.
- **On-chain enforcement via `RunChecked`:** Callers pin `expectedPayloadHash` and `requiredCapFlags` so the runtime verifies template identity and safety guarantees before step 0.
- **Zero-rent ephemeral runs via `RunInline`:** Small workflows skip storage entirely; the program verifies `program_bytes` inline and runs immediately.
- **Scoped delegation via `PolicyVault` + `GrantAccount`:** Templates that use vault signing, grant state, or `OP_DUTCH_BOUNTY` must satisfy the **Strict Vault Gate (`CAP_VAULT_ELIGIBLE`)** at finalization. One `owner` funds the zero-rent `PolicyVault`, issues closable grants, runs policies via `RunAsGrant`, and retains the unconditional `VaultOwnerInvoke` escape hatch.
- **Caller-attached Lighthouse v2 post-condition trailers:** Any `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` can append up to 16 post-conditions (`PC_SOL_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) checked before and after execution in Frame 1.

If any requirement, CPI, or post-condition fails, Solana rolls back the entire transaction atomically. See [Trust model](/guide/trust-model) for exact custody and signing boundaries, and [Wire format](/reference/wire-format) for binary layouts.
