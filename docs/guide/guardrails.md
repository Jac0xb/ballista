# Safety guardrails

A guardrail runs in the same transaction as the operation it protects. If any check fails, Solana rolls back every CPI that ran before it.

`BVM2` combines **template-author guardrails** (compiled into the bytecode below) with **caller-attached [Lighthouse v2 post-condition trailers](/guide/inline-and-trailers)** that wallets can append to any run without trusting the template author.

## Deadline and minimum output

Reject expired quotes or outputs below a floor before calling the swap program.

::: code-group

<<< @/../clients/js/examples/docs/deadline-and-minimum-output.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/deadline-and-minimum-output.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#deadline-and-minimum-output [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#deadline-and-minimum-output [Rust · Run]

:::

Comparing two inputs only checks what the caller claimed. To verify what the swap actually delivered, snapshot the destination balance before the swap and check the delta after, as [Swap then deposit](/examples/composition#swap-then-deposit) does. Always cap `platformFeeBps` to a constant on Jupiter routes.

## Pinned program, 2 owners, and 8-byte Anchor discriminators

Fix callee program addresses, account owners, and account struct types directly in `AccountConstraint` v2—enforced before step 0 runs:

::: code-group

<<< @/../clients/js/examples/docs/pinned-program-and-owner.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/pinned-program-and-owner.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#pinned-program-and-owner [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#pinned-program-and-owner [Rust · Run]

:::

In `BVM2`, `AccountConstraint` v2 strengthens account pinning in two ways:

- **Two-owner pins (`owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES]`):** Accept both SPL Token and Token-2022 accounts on one slot with zero `unsafeUnpinned`.
- **1–8 byte discriminator pins (`discriminator: anchorAccountDiscriminator('Position')`):** Enforce Anchor's 8-byte account discriminator (at offset 0 or any `u16` offset) before step 0, closing type-confusion attacks between different structs owned by the same program. Also sets `CAP_ALL_READS_DISCRIMINATED` in the [`CapabilityManifest`](/guide/capabilities).

## Anti-drain guard for forwarded account groups (`guardSignerGroup`)

Whenever a CPI forwards a caller-supplied [account group](/guide/accounts-and-cpis#account-groups) (such as Jupiter route accounts) alongside a signing wallet, a malicious route builder could sneak another writable account of that signer into the group.

Place `step.guardSignerGroup` before the CPI:

```ts
step.guardSignerGroup({
  group: 'routeAccounts',
  signer: account.fixed('trader'),
  allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
  requireSortedUnique: false, // optional: also require strictly ascending unique addresses
});
```

For every writable member of `group` not in `allowed`, Ballista rejects the run with `SignerGroupViolation` (`6030`) if:
- the member's address equals `signer` (protecting SOL, unless `allowSignerWritable: true` is explicitly set);
- it is an SPL Token / Token-2022 account (`len >= 165`) whose `owner` (32..64), active `delegate` (76..108), or active `close_authority` (133..165) equals `signer`;
- it is an SPL Token / Token-2022 Mint (`len == 82`) whose active `mint_authority` (4..36) or active `freeze_authority` (50..82) equals `signer`.

::: tip Jupiter v6 routes and `allowSignerWritable: true`
Mainnet Jupiter v6 routes through venues such as Meteora DLMM and Raydium CLMM repeat the user's wallet pubkey inside `routeAccounts`. Because the wallet is also the transaction's fee payer, Solana promotes it to `is_writable == true` transaction-wide. Set `allowSignerWritable: true` (TypeScript) / `.allow_signer_writable()` (Rust) on Jupiter `routeAccounts` / `actionAccounts` so honest routes pass while 100% of SPL Token / Token-2022 accounts and Mint authorities remain blocked (and keep `allowSignerWritable: false` on Kamino `farmAccounts` or strict vaults). Measured overhead is **105 CU per token member** (2,065 CU total for an 8-account scan).
:::

Guarding every signer-delegating group CPI sets `CAP_NO_UNSCANNED_GROUPS` in `CapabilityManifest`.

## Mid-run revalidation (`revalidateAccount`)

A CPI can close, realloc, or reassign an account mid-run (TOCTOU). Calling `step.revalidateAccount(account.fixed('position'))` after a CPI re-runs the full `AccountConstraint` v2 check (owner A/B, executable, `minDataLength`, and discriminator), failing with `AccountConstraintFailed` (`6023`) if the account mutated unexpectedly.

## Oracle price band

Read an oracle price account pinned by owner (and Anchor discriminator for Pyth `PriceUpdateV2`) and require the price to stay in range.

::: code-group

<<< @/../clients/js/examples/docs/oracle-price-band.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/oracle-price-band.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#oracle-price-band [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#oracle-price-band [Rust · Run]

:::

::: warning Layout, feed, and freshness
Check the account's discriminator, verification level (`Full`), feed ID, and publish timestamp—not just the raw price bytes. [Act only on a fresh price](/examples/protocols/pyth-gate) and `pythPriceAdapter` enforce all of these.
:::

## Maximum lamport spend & `signedDelta`

Snapshot a signer's balance before a CPI and revert if the balance fell by more than `maximumSpend`.

::: code-group

<<< @/../clients/js/examples/docs/maximum-lamport-spend.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/maximum-lamport-spend.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#maximum-lamport-spend [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#maximum-lamport-spend [Rust · Run]

:::

Unsigned subtraction (`before - after`) reverts if the balance actually *increased* during the call. When a call might either credit or debit an account, use **`expression.signedDelta(after, before)`** (`OP_SIGNED_DELTA`), which computes exact signed `after - before` (`i64` or `i128`) without unsigned underflow.

## Canonical position account

Verify that a position account matches the canonical PDA derived from `owner` and `positionId`.

::: code-group

<<< @/../clients/js/examples/docs/canonical-position-account.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/canonical-position-account.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#canonical-position-account [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#canonical-position-account [Rust · Run]

:::

See [PDA and ATA assertions](/guide/pda-assertions) for ~300 CU/bump PDA derivation details, and [Lighthouse v2 post-condition trailers](/guide/inline-and-trailers) for caller-side outcome guards.
