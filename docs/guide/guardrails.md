# Guards, assertions & allowlists

A guardrail runs inside the same transaction as the operation it protects. If any check fails, Solana rolls back every CPI that ran before it.

Templates can combine **author-side guards** (compiled into the bytecode below) with **caller-attached [Lighthouse post-condition trailers](/guide/template-lifecycle#post-condition-trailers)** that wallets append to any run without trusting the template author.

## Deadline and minimum output {#deadline-and-minimum-output}

Reject expired quotes or outputs below a floor before calling the swap program.

::: code-group

<<< @/../clients/js/examples/docs/deadline-and-minimum-output.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/deadline-and-minimum-output.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#deadline-and-minimum-output [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#deadline-and-minimum-output [Rust · Run]

:::

Comparing two inputs only checks what the caller claimed. To verify what the swap actually delivered, snapshot the destination balance before the swap and check the delta after, as [Swap then deposit](/examples/composition#swap-then-deposit) does. Always cap `platformFeeBps` to a constant on Jupiter routes.

## Pinned programs, dual owners, and Anchor discriminators

Fix callee program addresses, account owners, and account struct types directly in `AccountConstraint`, enforced before step 0 runs:

::: code-group

<<< @/../clients/js/examples/docs/pinned-program-and-owner.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/pinned-program-and-owner.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#pinned-program-and-owner [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#pinned-program-and-owner [Rust · Run]

:::

`AccountConstraint` supports two extra pins beyond single-owner checks:

- **Two-owner pins (`owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES]`):** Accept both SPL Token and Token-2022 accounts on one slot without `unsafeUnpinned`.
- **1–8 byte discriminator pins (`discriminator: anchorAccountDiscriminator('Position')`):** Enforce Anchor's 8-byte account discriminator (at offset 0 or any `u16` offset) before step 0, preventing type confusion between structs owned by the same program. Also sets `CAP_ALL_READS_DISCRIMINATED` in [`CapabilityManifest`](/guide/trust-model#capability-manifest).

## Anti-drain guard for account groups (`guardSignerGroup`)

Whenever a CPI forwards a caller-supplied [account group](/guide/accounts-and-cpis#account-groups) (such as Jupiter route accounts) alongside a signer or `vaultSigner`, a malicious route builder could sneak another writable account of that signer into the group.

Place `step.guardSignerGroup` before the CPI:

```ts
step.guardSignerGroup({
  group: 'routeAccounts',
  signer: account.fixed('trader'),
  allowed: [account.fixed('sourceAta'), account.fixed('destinationAta')],
  requireSortedUnique: false, // optional: require strictly ascending unique addresses
});
```

For every writable member of `group` not in `allowed`, Ballista rejects the run with `SignerGroupViolation` (`6030`) if:

- the member's address equals `signer` (protecting native SOL, unless `allowSignerWritable: true` is set);
- it is an SPL Token or Token-2022 account (`len >= 165`) whose `owner` (32..64), active `delegate` (76..108), or active `close_authority` (133..165) equals `signer`;
- it is an SPL Token or Token-2022 Mint (`len == 82`) whose active `mint_authority` (4..36) or active `freeze_authority` (50..82) equals `signer`.

::: tip Jupiter v6 routes and `allowSignerWritable: true`
Mainnet Jupiter v6 routes through venues such as Meteora DLMM and Raydium CLMM repeat the user's wallet pubkey inside `routeAccounts`. Because the wallet is also the transaction fee payer, Solana promotes it to `is_writable == true` transaction-wide. Set `allowSignerWritable: true` (TypeScript) / `.allow_signer_writable()` (Rust) on direct Jupiter `routeAccounts` so honest routes pass while SPL Token / Token-2022 accounts and Mint authorities stay blocked. Keep `allowSignerWritable: false` on Kamino `farmAccounts` and on all `PolicyVault` templates (required for `CAP_NO_UNSCANNED_GROUPS` and `CAP_VAULT_ELIGIBLE`).
:::

## Mid-run revalidation (`revalidateAccount`)

A CPI can close, resize, or reassign an account mid-run. Calling `step.revalidateAccount(account.fixed('position'))` after a CPI re-runs the full `AccountConstraint` check (owner A/B, executable, `minDataLength`, and discriminator), failing with `AccountConstraintFailed` (`6023`) if the account changed unexpectedly.

## Oracle price band {#oracle-price-band}

Read an oracle price account pinned by owner (and Anchor discriminator for Pyth `PriceUpdateV2`) and require the price to stay in range.

::: code-group

<<< @/../clients/js/examples/docs/oracle-price-band.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/oracle-price-band.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#oracle-price-band [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#oracle-price-band [Rust · Run]

:::

::: warning Layout, feed, and freshness
Check the account's discriminator, verification level (`Full`), feed ID, and publish timestamp, not just raw price bytes. [Act only on a fresh price](/examples/protocols/pyth-gate) and `pythPriceAdapter` enforce all of these.
:::

## Snapshots, spend caps, and `signedDelta` {#snapshots}

Account reads (`accountField` and `accountData`) are live: reading a balance before a CPI and again after it returns the before and after values. `step.snapshot(name, value)` (an alias for `step.let`) evaluates once and holds the value in a typed register for the rest of the run with zero accounts and zero rent.

### Maximum lamport spend {#maximum-lamport-spend}

Snapshot a signer's balance before a CPI and revert if the balance fell by more than `maximumSpend`.

::: code-group

<<< @/../clients/js/examples/docs/maximum-lamport-spend.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/maximum-lamport-spend.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#maximum-lamport-spend [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#maximum-lamport-spend [Rust · Run]

:::

### Exact lamport delta {#exact-lamport-delta}

Require distinct sender and recipient slots, snapshot `sender`'s balance before transferring, and require the exact debit afterward.

::: code-group

<<< @/../clients/js/examples/docs/exact-lamport-delta.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/exact-lamport-delta.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#exact-lamport-delta [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#exact-lamport-delta [Rust · Run]

:::

### Exact signed deltas (`signedDelta`)

Unsigned subtraction (`before - after`) reverts if an account gained balance instead of losing it. When a CPI might either credit or debit an account, use `expression.signedDelta(after, before, 'i64' | 'i128')` (`OP_SIGNED_DELTA`), which computes exact signed `after - before` without underflow:

```ts
step.snapshot('before', expression.accountData(account.fixed('vault'), 64, 'u64'));
// ... CPI that may credit or debit vault ...
step.let('delta', expression.signedDelta(expression.accountData(account.fixed('vault'), 64, 'u64'), expression.snapshot('before'), 'i128'));
step.require(expression.greaterThanOrEqual(expression.variable('delta'), expression.i128(-50_000n)), 'boundedNetLoss');
```

See [Exact token debit](/examples/token-accounts#exact-token-debit) for the SPL Token equivalent at byte offset 64.

## PDA and ATA assertions {#pda-and-ata-assertions}

`assertPda` and `assertAta` prove that a caller-supplied account matches the [PDA](/reference/glossary#pda) or [ATA](/reference/glossary#ata) derived from your seeds. They only compare addresses; they never grant signing authority (see [Signing](/guide/trust-model#signing)).

### Canonical position account {#canonical-position-account}

Verify that a position account matches the canonical PDA derived from `owner` and `positionId`.

::: code-group

<<< @/../clients/js/examples/docs/canonical-position-account.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/canonical-position-account.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#canonical-position-account [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#canonical-position-account [Rust · Run]

:::

### Assert an associated token account {#assert-an-associated-token-account}

`assertAta` derives the canonical ATA for `[owner, tokenProgram, mint]` and fails unless `associatedTokenAccount` matches.

::: code-group

<<< @/../clients/js/examples/docs/assert-recipient-ata.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/assert-recipient-ata.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#assert-recipient-ata [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#assert-recipient-ata [Rust · Run]

:::

### Supplying the bump (compute cost)

Ballista derives PDAs via `sol_sha256` and `sol_curve_validate_point` instead of Solana's 1,500 CU `find_program_address` syscall, reducing derivation cost to **~300 CU per bump attempt**.

Passing a `bump` (`0..=255`) switches from `OP_DERIVE_PDA` (canonical search `255 -> 1`, 5,000 static WC-CU) to `OP_CREATE_PDA` (single derivation, ~300 CU, 600 static WC-CU):

```ts
assertPda({
  account: account.fixed('position'),
  program: account.fixed('protocolProgram'),
  seeds: [
    expression.bytes(new TextEncoder().encode('position')),
    expression.accountField(account.fixed('owner'), 'key'),
    expression.input('positionId'),
  ],
  bump: expression.input('positionBump'), // computed off chain, 0..=255
});
```

A caller-supplied bump proves the address derives from `(seeds, bump)`, not that `bump` is canonical. Supplying a bump is safe for ATAs (the Associated Token Program only initializes canonical ATAs) or when every seed is constant and you hard-code the canonical bump. Otherwise omit `bump` so `OP_DERIVE_PDA` proves canonicity.

## Stateless Merkle allowlists {#merkle-allowlists}

Gate who can run a template, and bind per-caller limits or roles, with **zero rent and zero on-chain state** using `OP_SHA256` and `OP_VERIFY_MERKLE`. An allowlist of 10 or 1,000,000 callers costs only one 32-byte Merkle root embedded in the template.

### Allowlist callers with `merkleAllowlist` {#listed-callers-only}

This template runs a guarded call only when the signing `caller` presents a valid SHA-256 Merkle proof against `ALLOWLIST_ROOT`.

::: code-group

<<< @/../clients/js/examples/docs/listed-callers-only.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/listed-callers-only.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#listed-callers-only [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#listed-callers-only [Rust · Run]

:::

`merkleAllowlist` hashes a domain separator (`BVM2LEAF` by default) plus the member key (`OP_SHA256`) so leaf preimages cannot collide with 64-byte internal nodes, then walks the caller's proof up to `root` (`OP_VERIFY_MERKLE`).

### Commit per-caller parameters in the leaf

Pass `leafParts` (TypeScript) or `merkle_allowlist_parts` (Rust) to commit `(actor, callerCap)` (or a role, mint, or discount tier) into each leaf:

::: code-group

```ts [TypeScript]
merkleAllowlist({
  leafParts: [
    data.literal(new TextEncoder().encode('BVM2CAP1')),
    data.encode('pubkey', expression.accountKey('actor')),
    data.encode('u64', expression.input('callerCap')),
  ],
  root: ALLOWLIST_ROOT,
  proof: expression.input('allowlistProof'),
  label: 'callerInAllowlist',
});
```

<<< @/../clients/rust/examples/docs_rust_reference.rs#allowlist [Rust]

:::

Because the leaf binds `callerCap` to `actor`, a caller cannot inflate their cap without breaking the proof. See [Allowlisted capped swaps](/examples/protocols/daily-cap) for a full Jupiter template using this pattern.

### Building proofs off chain

Both SDKs ship matching tree builders (`buildMerkleTree` in TypeScript, `build_merkle_tree` in Rust):

| Mode | Proof entry size | Max depth | Hash step |
| --- | ---: | ---: | --- |
| `'sorted'` (default) | 32 bytes (`sibling`) | 32 levels | `sha256(min(h, sib) \|\| max(h, sib))` |
| `'positional'` | 33 bytes (`[side, sibling]`) | 31 levels | `side=0`: `sha256(sib \|\| h)`; `side=1`: `sha256(h \|\| sib)` |

```ts
import { buildMerkleTree, hashMerkleLeaf, addressBytes } from '@jac0xb/ballista';

const leaves = allowedAddresses.map((addr) => hashMerkleLeaf(addressBytes(addr)));
const tree = buildMerkleTree(leaves, 'sorted');
// Pin `tree.root` in your template; pass `tree.proofFor(callerIndex)` as the `proof` input.
```

::: warning Pin the root as a template constant
`merkleAllowlist` rejects any `root` derived from a caller input, account read, or variable. A caller-chosen root would let anyone submit a 0-level proof (`leaf == root`) and bypass the check.
:::

Malformed proofs never panic: if `proof.len()` is not a multiple of 32 (sorted) or 33 (positional), exceeds max depth, or has a `side > 1` byte, `OP_VERIFY_MERKLE` returns `false` and `step.require` reverts with `RequirementFailed` (`6018`).
