# Trust model

Who controls what during a `BVM2` + Phase 2 run, what Ballista enforces on chain, and where those guarantees stop.

## Who controls what

- **The template author** defines accounts, inputs, constraints, and steps. Once finalized, bytecode cannot change in place. If the template is `IMMUTABLE` (mandatory for all [`PolicyVault`](/guide/policy-vaults) templates), the author can never close or replace it. If closable (default for non-vault templates), the author can close it and publish new bytecode at the same PDA — which [`RunChecked`](/guide/capabilities) blocks by pinning `expectedPayloadHash`.
- **The vault owner (for `PolicyVault`s)** is one single pubkey (EOA, hardware wallet, or Squads v4 Vault PDA). **Ballista is not a multisig.** The owner funds the zero-rent `PolicyVault` PDA, creates grants with `CreateGrant`, revokes them anytime with `RevokeGrant`, closes them anytime with `CloseGrant`, and retains the unconditional `VaultOwnerInvoke` escape hatch.
- **The caller / delegate / transaction builder** chooses runtime inputs, unconstrained accounts, account-group members, and sibling instructions in the same transaction. Treat callers as untrusted unless the template pins the field, commits it via `grant.bound_params_hash`, or attaches a [Lighthouse v2 post-condition trailer](/guide/inline-and-trailers).
- **The called programs (and their upgrade authorities)** decide what each CPI does. Ballista cannot stop an upgradeable callee from changing behavior later; pin callees whose code and upgrade authority you trust, and check outcomes after every CPI.
- **Ballista** verifies bytecode, stamps `CapabilityManifest`, enforces the Strict Vault Gate, checks constraints and post-conditions, executes steps, and signs PDAs strictly in the four places listed under [Signing](#signing).
- **Ballista's pre-release upgrade authority** can still upgrade the devnet build (`BLSTAm...`). Production mainnet releases will be audited and deployed immutable with no upgrade authority; see [Deployments](#deployments).

## Static verification gates {#finalization-checks}

Every `BVM2` payload passes these linear-time gates in `ProgramView::verify` before `CreateTemplate` / `FinalizeTemplate` stamps its `CapabilityManifest` — or before `RunInline` executes instruction 0:

<FinalizationGates />

Verification computes `CapabilityManifest` deterministically, including `CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, `CAP_IMMUTABLE`, and `CAP_VAULT_ELIGIBLE`. Any template using Phase 2 vault, grant, or Dutch-bounty features must satisfy all six `CAP_VAULT_ELIGIBLE` requirements or verification fails with `VaultPolicyNotEligible` (`6138`).

On every run, Ballista validates every fixed and batch-row account against its `AccountConstraint` v2, streams and validates `run_inputs` (plus `sha256(bound_params)` on `RunAsGrant`), snapshots any caller-attached post-conditions, runs the bytecode, flushes dirty `grant.state` (on `RunAsGrant`), and verifies every post-condition before committing.

## Privileges & `STRICT_READONLY` {#privileges}

A CPI can pass a declared account as `signer`, `vaultSigner`, `writable`, or `dynamicWritable` only if its `AccountConstraint` allows it and the active context permits it:

- **`ACCOUNT_VAULT_SIGNER` (`1 << 5`):** Fixed slots only, mutually exclusive with `SIGNER` and `EXECUTABLE`. Valid only on `OP_INVOKE_VAULT_SIGNED` inside `RunAsGrant` (rejected outside `RunAsGrant` with `GrantRequired`, `6045`), and verified equal to the active `vault_pda`.
- **Slot vs address aliasing:** Because Solana lets a transaction pass the same pubkey in two slots, a read-only slot and a separate writable slot (or group member) could alias the same address. In `BVM2` + Phase 2:
  - **`ACCOUNT_STRICT_READONLY` & `authorize_vault_cpi`:** Before executing any CPI, Ballista checks every writable CPI meta against `template_pda`, `grant_pda` (during `RunAsGrant`, reinforced by an active shared borrow), and every `STRICT_READONLY` runtime slot, failing with `StrictReadonlyViolation` (`6029`). Meanwhile, `validate_account` never rejects transaction-wide `is_writable` on `STRICT_READONLY` slots, so sibling instructions (such as `Pyth::post_update + Run`) compose cleanly.
  - **`OP_GUARD_SIGNER_GROUP`:** Prevents writable account-group members from draining either an external `ACCOUNT_SIGNER` or an `ACCOUNT_VAULT_SIGNER`'s SOL, SPL/Token-2022 accounts (`owner`, `delegate`, `close_authority`), or Mint authorities (`mint_authority`, `freeze_authority`), failing with `SignerGroupViolation` (`6030`).
- **Per-call signer scope:** A declared signer (or vault signer) can sign any CPI in the template that marks it `signer: true` (or `vaultSigner: true`). Review the template's CPI table or [Ballista Studio](/guide/studio) signing report before signing or funding a vault.

## Signing {#signing}

Ballista uses PDA signing in **exactly four** places — and nowhere else:

1. **Creating a `TemplateAccount` PDA** (`["template", creator, template_id_le]`) in `CreateTemplate` / `BeginTemplate`.
2. **Creating a `GrantAccount` PDA** (`["grant", vault_pda, grant_id_le]`) in `CreateGrant`.
3. **Vault-signed policy CPIs (`OP_INVOKE_VAULT_SIGNED` in `RunAsGrant`)** signing strictly with the active `PolicyVault` PDA's seeds (`["vault", owner, policy_template, salt_le, vault_bump]`), gated by `CAP_VAULT_ELIGIBLE` and valid grant authorization.
4. **Owner escape hatch (`VaultOwnerInvoke`, `disc = 13`)** signing strictly with `vault_pda`'s seeds when `owner` signs the transaction, unconditionally refusing `target_program == BALLISTA_ID` (`SelfReentryForbidden`, `6047`) and Ballista-owned vaults (`InvalidVaultAccount`, `6046`).

Every plain `OP_INVOKE` executes via `invoke_bounded(..., &[])` with **zero PDA signer seeds**. `assertPda` (`OP_DERIVE_PDA` / `OP_CREATE_PDA`) only verifies address derivation and never grants signing authority.

## State

Ballista owns two closable PDA account families (never resting user funds in Ballista-owned accounts):

- **`TemplateAccount` PDAs (`["template", creator, template_id_le]`):** Hold verified `BVM2` bytecode. Closable by default (`CloseTemplate` refunds 100% of rent to `creator`); `IMMUTABLE` templates stay permanent. Ephemeral `RunInline` creates no account at all.
- **`GrantAccount` PDAs (`["grant", vault_pda, grant_id_le]`):** Hold a 200-byte header + `0..=128` bytes of inline policy state. 100% closable via `CloseGrant` (owner anytime, or permissionlessly after `expiry_ts` with rent strictly returned to `grant.owner`) or `AUTO_CLOSE_ON_EXHAUST`. All data bytes are zeroed on close.
- **`PolicyVault` PDAs (`["vault", owner, policy_template, salt_le]`):** Always System-owned with **0 bytes of data** and **0 rent lockup**. Each `(owner, policy_template, salt)` triple is isolated from every other vault.
- For caller allowlists and per-user caps with zero accounts, use [stateless Merkle allowlists](/guide/merkle-allowlists).

## Aliased accounts

Unless prevented by `STRICT_READONLY`, `GUARD_SIGNER_GROUP`, or an explicit check, a transaction may pass the same account in two declared slots. Whenever a template assumes two accounts are distinct (such as sender and receiver in `exactLamportDelta` or `takerQuoteAccount != makerQuoteAccount` in `signedQuoteSettlement`), require `notEqual(accountKey(a), accountKey(b))`.

## Pins (address, 2 owners, and 8-byte discriminators) {#pins}

`AccountConstraint` v2 lets a template pin three independent facts on any fixed or batch-row account — checked before step 0 (and re-checkable mid-run via `step.revalidateAccount`):

- **`address`:** Fixes the exact 32-byte pubkey. Always pin CPI callee programs, PDA programs, and known mints/sysvars.
- **`owner` or `owners: [ownerA, ownerB]`:** Fixes one or two allowed owner programs. Two-owner pins let a single slot accept both **SPL Token** and **Token-2022** without `unsafeUnpinned`.
- **`discriminator` (1–8 bytes at any `u16` offset):** Pins an Anchor 8-byte account discriminator (or custom tag) inside `minDataLength`, closing type-confusion attacks where two different account structs owned by the same program share a minimum size.

By default, both SDK compilers refuse unpinned CPI programs and unpinned account reads. `CapabilityManifest` exposes those exact properties on chain (`CAP_ALL_PROGRAMS_PINNED`, `CAP_ALL_READS_PINNED`, `CAP_ALL_READS_DISCRIMINATED`), and `RunChecked` or the Strict Vault Gate enforces them before execution.

## Opting out (`unsafeUnpinned`)

Setting `unsafeUnpinned: true` (TypeScript) or `.unsafe_unpinned()` (Rust) turns off the compiler's pin checks for one slot. It is not stored on chain — instead, omitting pins clears the corresponding `CAP_*` bits in `CapabilityManifest`, causing `RunChecked`, the Strict Vault Gate (`CAP_VAULT_ELIGIBLE`), and [Ballista Studio](/guide/studio) to flag or reject the template immediately.

## Deployments {#deployments}

Each production release of Ballista will be deployed under its own immutable program ID with no upgrade authority. **No mainnet release exists yet.**

- **Pre-release devnet / localnet program ID:** [`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`](https://explorer.solana.com/address/BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR?cluster=devnet) (unaudited, upgradeable pre-release)
- **Pre-release upgrade authority:** `A9TciQEkWp1uh8ee4DpPyXgi4twSfUuNFe9sGEvjxfsQ`

Because template, vault, and grant PDAs derive from the Ballista program ID, every deployment has its own isolated namespace. Both SDKs accept custom program IDs (`programAddress` in TypeScript; `*_for_program` functions in Rust).
