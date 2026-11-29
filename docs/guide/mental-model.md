# How it works

A `BVM2` template declares three things: the **inputs** a caller supplies, the **accounts** it touches, and the **steps** it executes. You compile it once, then store it on chain (closable or immutable), attach it to a [`PolicyVault`](/guide/policy-vaults), or run it inline with zero rent. Every run executes atomically under the same verified rules.

## A template in one screen

This template pays up to eight recipients from a treasury, each with a different amount, and reverts if the treasury drops below `reserve`.

<<< @/../clients/js/examples/docs/guides.ts#mental-model-template

## Inputs

Inputs are named, typed values sent with each run: `bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `pubkey`, or `bytes` (up to `1,024 B`). Narrow integers (`u8`, `u16`, `u32`, `i32`) save wire bytes and widen automatically into `u64` or `i64` registers on load. **Row inputs** repeat once per batch row.

Under [`RunAsGrant`](/guide/policy-vaults), templates can also read authenticated **`bound_params`** committed by `grant.bound_params_hash` (`SHA-256`) and up to `128 B` of inline **`grant.state`**.

## Accounts

Each declared account constraint (`16 B`) specifies:

- **Signers and executables:** `signer` (external transaction signer), `vaultSigner` (fixed slots only; the active `PolicyVault` PDA under `RunAsGrant`, mutually exclusive with `signer` and `executable`), and `executable`.
- **Mutability (at most one):** `writable`, `dynamicWritable` (forwards the transaction's writable flag), or `strictReadonly` (never passed writable to any CPI, even when a sibling instruction marks the account writable).
- **Identity and type pins:** exact `address`, one or two `owners` (such as `[TOKEN_PROGRAM, TOKEN_2022_PROGRAM]`), `minDataLength`, and an optional 1–8 byte `discriminator` pin at any `u16` offset.

Steps reference accounts in two ways:

| Reference | Meaning |
| --- | --- |
| `account.fixed('treasury')` | Fixed account passed once per run |
| `account.iteration('recipient')` | Current row's account, valid inside `forEach` only |

Templates can also declare up to 8 caller-sized **[account groups](/guide/accounts-and-cpis#account-groups)** forwarded to a CPI (such as Jupiter route pools). A template cannot read arbitrary fields from group members. It can read `expression.accountGroupLength(group)` and run `step.guardSignerGroup` to block writable group members from draining a signer's (or vault signer's) SOL, SPL/Token-2022 accounts, or mint authorities.

## Steps

Steps execute in order across four typed register banks (`w64`, `w128`, `pk`, `bytes`):

- **Bindings and checks:** `step.let`, `step.snapshot`, `step.assign`, `step.require`, and `step.revalidateAccount` (re-checks owner, size, and discriminator after a CPI).
- **Control flow:** `step.if` / `else` (up to depth 4), `step.forEach`, `step.repeat` (up to 8 non-nested loops), and `step.breakIf` (early loop exit).
- **CPIs and guards:** `step.invoke` (plain CPIs with zero PDA signer seeds), `step.invokeVaultSigned` (`RunAsGrant` only, signed by the active `PolicyVault` PDA), `step.guardSignerGroup`, and `step.captureReturnData`.
- **Grant state:** `step.writeGrantState` updates inline `0..=128 B` grant state during `RunAsGrant`, flushed before Lighthouse post-conditions run.
- **Outputs and composition:** `step.emit` (2-slice attributed `Program data:` log), `step.setReturnData`, and compile-time `step.inline` (zero extra CPI frames).

See [Template language](/reference/language#steps) for the full list.

## Expressions

Expressions read live on-chain data and compute checked values:

| Category | What it reads or computes |
| --- | --- |
| **Inputs & bindings** | Named inputs (`input`, `rowInput`), variables (`variable`, `snapshot`), `loopIndex`, and `accountGroupLength`. |
| **Account state** | Metadata (`key`, `owner`, `lamports`, `dataLength`, `isEmpty`, `isWritable`), typed data reads at static or dynamic offsets (`accountData`), and zero-copy byte slices (`accountDataBytes`). |
| **Bytes & crypto** | Scalar reads and slices on byte buffers (`readBytes`, `sliceBytes`, `bytesLength`), `sha256`, `verifyMerkle`, and PDA derivation (`pda`). |
| **Chain & transaction context** | Network clock (`clockSlot`, `clockUnixTimestamp`, `clockEpoch`) and Instructions sysvar introspection. |
| **Policy vaults & grants** | Authenticated parameters (`readBoundParam`, `readBoundParamBytes`), inline `grant.state` (`readGrantState`), linear solver bounties (`dutchBounty`), and grant metadata (`grantOwner` through `grantMaxRuns`). |
| **Checked math & logic** | `add`, `subtract`, `multiply`, `divide`, `remainder`, `min`, `max`, `neg`, `abs`, exact `multiplyDivide` (round down or up), `signedDelta` (`after - before` without underflow), `powerOfTen`, shifts, bitwise ops, comparisons, boolean logic, casts, and `select`. |

Every arithmetic operation and cast is checked. Overflow, underflow, out-of-range casts, and division by zero revert the transaction immediately.

## Verify once, run safely

When you store a template (`CreateTemplate` or chunked upload), Ballista runs its linear-time static verifier once and stamps a 48-byte [`CapabilityManifest`](/guide/trust-model#capability-manifest) into the 128-byte account header:

- **Closable by default, or opt-in `IMMUTABLE`:** Creators reclaim rent with `CloseTemplate` unless they pass `immutable: true` at creation.
- **On-chain enforcement via `RunChecked`:** Callers pin `expectedPayloadHash` and `requiredCapFlags` so the runtime checks template identity and safety guarantees before step 0.
- **Zero-rent ephemeral runs via `RunInline`:** Small workflows skip storage entirely; the program verifies `program_bytes` inline and runs immediately.
- **Scoped delegation via `PolicyVault` + `GrantAccount`:** Templates using vault signing, grant state, or `OP_DUTCH_BOUNTY` must pass the Strict Vault Gate (`CAP_VAULT_ELIGIBLE`) at finalization. One `owner` funds the zero-rent `PolicyVault`, issues closable grants, runs policies via `RunAsGrant`, and keeps `VaultOwnerInvoke` as an unconditional escape hatch.
- **Caller-attached Lighthouse post-condition trailers:** Any `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` can append up to 16 post-conditions checked before and after execution in Frame 1.

If any requirement, CPI, or post-condition fails, Solana rolls back the entire transaction atomically. See [Trust & capabilities](/guide/trust-model) for exact signing boundaries, and [Wire format](/reference/wire-format) for binary layouts.
