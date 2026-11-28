# Stateless Merkle allowlists

Gate who can run a template—and carry per-caller limits or metadata—with **zero rent and zero on-chain state** using `BVM2`'s `OP_SHA256` and `OP_VERIFY_MERKLE` opcodes.

## Why permanent registries were removed

`BVM1` offered `RegistryEntry` accounts for per-caller allowlists and spending caps. That design had a fatal Solana economics flaw: every caller opened a permanent, unclosable PDA account owned by Ballista, locking **~0.0011 SOL per user forever** (over 100 SOL permanently burned for 100,000 users) and forcing Ballista to sign `System::CreateAccount` mid-run with extra reentry-guard complexity.

`BVM2` deletes `RegistryEntry` (`OPEN/READ/WRITE_REGISTRY`) and `rateLimit` completely:

- **Zero rent per user:** an allowlist of 10 or 1,000,000 callers costs 0 lamports of rent—only one 32-byte Merkle root pinned in the template's pubkey table.
- **Strictly non-custodial:** Ballista never creates mid-run state accounts or signs CPIs during execution.
- **Atomic updates:** rotating an allowlist means publishing a new template (and closing the old closable template to reclaim 100% of its rent).

If your workflow truly requires mutable on-chain counters or rolling rate limits shared across transactions, store that state in a dedicated external program and have your template call or read it.

## Allowlist callers with `merkleAllowlist`

This template runs a guarded call only when the signing `caller` presents a valid SHA-256 Merkle proof against `ALLOWLIST_ROOT`.

::: code-group

<<< @/../clients/js/examples/docs/listed-callers-only.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/listed-callers-only.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#listed-callers-only [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#listed-callers-only [Rust · Run]

:::

`merkleAllowlist` compiles to two `BVM2` primitives (measured at **2,563 CU** for a full 4-level allowlist run: **369 CU** for 32-byte `OP_SHA256` and **966 CU** for 4-level sorted `OP_VERIFY_MERKLE`, with **0 lamports** of rent):

1. **`OP_SHA256`** hashes a domain separator (`BVM2LEAF` by default) concatenated with the member key (`caller`) so leaf preimages can never collide with 64-byte internal tree nodes.
2. **`OP_VERIFY_MERKLE`** walks the caller-supplied `proof` up to `root` (`<= 32` levels in sorted-pair mode, `<= 31` in positional mode) and returns a `bool` checked by `step.require`.

## Commit per-caller parameters in the leaf

A Merkle leaf does not have to be just a pubkey. Pass `leafParts` (TypeScript) or `merkle_allowlist_parts` (Rust) to commit `(caller, callerCap)`—or a role, mint, or discount tier—into each leaf:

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

Because the leaf binds `callerCap` to `actor`, a caller cannot inflate their own `callerCap` input without breaking the proof. See [Allowlisted capped swaps](/examples/protocols/daily-cap) for a full Jupiter template using this pattern.

## Building proofs off chain

Both SDKs ship matching tree builders (`buildMerkleTree` in TypeScript, `build_merkle_tree` in Rust) supporting both proof modes:

| Mode | Proof entry size | Max depth | Hash step |
| --- | ---: | ---: | --- |
| `'sorted'` (default) | 32 bytes (`sibling`) | 32 levels (4B+ leaves) | `sha256(min(h, sib) \|\| max(h, sib))` |
| `'positional'` | 33 bytes (`[side, sibling]`) | 31 levels (2B+ leaves) | `side=0`: `sha256(sib \|\| h)`; `side=1`: `sha256(h \|\| sib)` |

```ts
import { buildMerkleTree, hashMerkleLeaf, addressBytes } from '@jac0xb/ballista';

const leaves = allowedAddresses.map((addr) => hashMerkleLeaf(addressBytes(addr)));
const tree = buildMerkleTree(leaves, 'sorted');
// Pin `tree.root` in your template; pass `tree.proofFor(callerIndex)` as the `proof` input.
```

::: warning Pin the root as a template constant
`merkleAllowlist` rejects any `root` derived from a caller input, account read, or variable. A caller-chosen root lets anyone forge a 0-level proof (`leaf == root`) and bypass the allowlist.
:::

## Malformed proofs fail cleanly

`OP_VERIFY_MERKLE` never panics on bad proof bytes. If `proof.len()` is not a multiple of 32 (sorted) or 33 (positional), exceeds the maximum depth, or contains a `side > 1` byte in positional mode, the opcode returns `false` and your `step.require` fails cleanly with `RequirementFailed` (`6018`).
