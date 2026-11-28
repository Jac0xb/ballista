# Trust model

Who controls what during a `BVM2` run, what Ballista enforces on chain, and where those guarantees stop.

## Who controls what

- **The template author** defines accounts, inputs, constraints, and steps. Once finalized, bytecode cannot be modified in place. If the template is `IMMUTABLE`, the author can never close or replace it; if closable (default), the author can close it and publish new bytecode at the same PDA—which [`RunChecked`](/guide/capabilities) blocks by pinning `expectedPayloadHash`.
- **The caller / transaction builder** chooses every input, every unconstrained account, every account-group member, and any sibling instructions in the same transaction. Treat the transaction builder as untrusted unless the template pins or checks the field—or the wallet attaches a [Lighthouse v2 post-condition trailer](/guide/inline-and-trailers).
- **The called programs (and their upgrade authorities)** decide what each CPI does. Ballista cannot stop an upgradeable callee from changing behavior later; pin callees whose code and upgrade authority you trust, and check outcomes after the CPI.
- **Ballista** verifies the bytecode, enforces constraints and post-conditions, executes the steps, and holds no custody or signing authority of its own.
- **Ballista's pre-release upgrade authority** can still upgrade the devnet build (`BLSTAm...`). Production mainnet releases will be audited and deployed immutable with no upgrade authority; see [Deployments](#deployments).

## Static verification gates {#finalization-checks}

Every `BVM2` payload passes these linear-time gates in `ProgramView::verify` before `CreateTemplate` / `FinalizeTemplate` stamps its `CapabilityManifest`—or before `RunInline` executes instruction 0:

<FinalizationGates />

Verification computes `CapabilityManifest` deterministically, including whether every CPI program and account read is pinned (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`). Use [`RunChecked`](/guide/capabilities) to require those bits on chain.

On every run, Ballista validates every fixed and batch-row account against its `AccountConstraint` v2 (signer, writable, executable, exact address, owner A/B, minimum length, 1–8 byte discriminator), streams and validates `run_inputs`, snapshots any caller-attached post-conditions, runs the bytecode, and verifies every post-condition before committing.

## Privileges & `STRICT_READONLY` {#privileges}

A CPI can pass a declared account as `signer`, `writable`, or `dynamicWritable` only if its `AccountConstraint` allows it and the outer transaction granted it.

- **Slot vs address aliasing:** Because Solana lets a transaction pass the same pubkey in two slots, a read-only slot and a separate writable slot (or group member) could alias the same address. In `BVM2`:
  - **`ACCOUNT_STRICT_READONLY`** closes this inside `invoke_cpi`: before executing any CPI, Ballista checks every writable CPI meta against the template address and every `STRICT_READONLY` runtime account address, failing with `StrictReadonlyViolation` (`6029`). Meanwhile, `validate_account` never rejects transaction-wide `is_writable` on `STRICT_READONLY` slots, so sibling instructions (such as `Pyth::post_update + Run` or `Kamino::refresh_reserve + Run`) compose cleanly.
  - **`OP_GUARD_SIGNER_GROUP`** prevents writable account-group members from draining a signer's SOL, SPL/Token-2022 accounts (checking `owner`, `delegate`, and `close_authority`), or Mint authorities (`mint_authority`, `freeze_authority`), failing with `SignerGroupViolation` (`6030`).
- **Per-call signer scope:** A declared signer can sign any CPI in the template that marks it `signer: true`. Review the template's CPI table (or its [Ballista Studio](/guide/studio) signing report) before signing.

## Signing

Ballista **never signs a template's CPIs**. Every template CPI executes via `invoke_signed_unchecked(..., &[])`.

Ballista uses PDA signing in exactly one place: creating a `TemplateAccount` PDA during `CreateTemplate` or `BeginTemplate`. Consequently:

- Ballista never holds resting user custody.
- `assertPda` (`OP_DERIVE_PDA` / `OP_CREATE_PDA`) only verifies address derivation; it never grants signing authority.
- A template can never act with authority that the transaction's signers do not already possess.

## State

Ballista holds **zero resting user or application state** between runs. The only accounts Ballista creates and owns are `TemplateAccount` PDAs holding verified `BVM2` bytecode.

- Closable templates (`immutable: false`) return 100% of their lamports to `creator` via `CloseTemplate`.
- Immutable templates (`immutable: true`) cannot be closed once finalized.
- Ephemeral `RunInline` runs create no accounts at all.
- For caller allowlists and per-user caps, use zero-rent [stateless Merkle allowlists](/guide/merkle-allowlists).

## Aliased accounts

Unless prevented by `STRICT_READONLY`, `GUARD_SIGNER_GROUP`, or an explicit check, a transaction may pass the same account in two declared slots. Whenever a template assumes two accounts are distinct (such as sender and receiver in `exactLamportDelta` or `takerQuoteAccount != makerQuoteAccount` in `signedQuoteSettlement`), require `notEqual(accountKey(a), accountKey(b))`.

## Pins (address, 2 owners, and 8-byte discriminators) {#pins}

`AccountConstraint` v2 lets a template pin three independent facts on any fixed or batch-row account—checked before step 0 (and re-checkable mid-run via `step.revalidateAccount`):

- **`address`:** Fixes the exact 32-byte pubkey. Always pin CPI callee programs, PDA programs, and known mints/sysvars.
- **`owner` or `owners: [ownerA, ownerB]`:** Fixes one or two allowed owner programs. Two-owner pins let a single slot accept both **SPL Token** and **Token-2022** without `unsafeUnpinned`.
- **`discriminator` (1–8 bytes at any `u16` offset):** Pins an Anchor 8-byte account discriminator (or custom tag) inside `minDataLength`, closing type-confusion attacks where two different account structs owned by the same program share a minimum size.

By default, both SDK compilers refuse unpinned CPI programs and unpinned account reads. `CapabilityManifest` exposes those exact properties on chain (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`), and `RunChecked` enforces them before execution.

## Opting out (`unsafeUnpinned`)

Setting `unsafeUnpinned: true` (TypeScript) or `.unsafe_unpinned()` (Rust) turns off the compiler's pin checks for one slot. It is not stored on chain—instead, omitting pins automatically clears the corresponding `CAP_*` bits in the template's `CapabilityManifest` so wallets, `RunChecked` policies, and [Ballista Studio](/guide/studio) flag it immediately.

## Deployments

Each production release of Ballista will be deployed under its own immutable program ID with no upgrade authority. **No mainnet release exists yet.**

- **Pre-release devnet / localnet program ID:** [`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`](https://explorer.solana.com/address/BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR?cluster=devnet) (unaudited, upgradeable pre-release)
- **Pre-release upgrade authority:** `A9TciQEkWp1uh8ee4DpPyXgi4twSfUuNFe9sGEvjxfsQ`

Because template PDAs derive from the Ballista program ID, every deployment has its own isolated template namespace. Both SDKs accept custom program IDs (`programAddress` in TypeScript; `*_for_program` functions in Rust).
