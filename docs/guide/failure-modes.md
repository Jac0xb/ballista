# Failure modes and recovery

What can go wrong when uploading or running a `BVM2` template, and how to recover cleanly.

## A run fails part way through

**What happens:** Nothing persists. A run is atomic. If any `require`, CPI, arithmetic check, `GUARD_SIGNER_GROUP` scan, or Lighthouse post-condition fails, Solana rolls back every state change in the transaction. The fee payer still pays the transaction fee.

**Recover:** Decode the error code and logs (`explainRunError` / `compiled.explain_error`), inspect which program and stack height failed, fix the inputs or accounts, and retry. See [Errors and events](/guide/errors-and-events).

## `RunChecked` rejects a template

**What happens:** Before step 0 executes, `RunChecked` fails with `HashMismatch` (`6008`) if the stored payload hash differs from `expected_payload_hash`, or `CapabilityMismatch` (`6009`) if the template's `CapabilityManifest` lacks any bit in `required_cap_flags`.

**Recover:** Fetch and inspect the template account (`decodeTemplateAccount` / `inspectTemplate`), verify why its hash or capability bits changed (for example, a closable template was recreated or lacks `CAP_IMMUTABLE` / `CAP_NO_UNSCANNED_GROUPS`), and update the template or expected hash only after reviewing its disassembly.

## A Lighthouse post-condition fails

**What happens:** A malformed trailer fails before step 0 with `InvalidPostCondition` (`6031`, context `0..15` or `0xFFFF`). A violated balance, debit, owner, authority, or data assertion fails after execution with `PostConditionFailed` (`6032`, context `0..15`), reverting the entire run.

**Recover:** Check the failing assertion index (`context`). Verify that `acct_idx` indexes `runtime_accounts` (`0` = first account after `template` on `Run`/`RunChecked`, or `0` = first account on `RunInline`), and confirm whether slippage, fees, or an unauthorized `SPL::Approve`/`SetAuthority` triggered the guard.

## `StrictReadonlyViolation` or `SignerGroupViolation`

**What happens:**
- **`StrictReadonlyViolation` (`6029`):** A CPI tried to pass a writable account whose address aliases `template_pda`, `grant_pda` (during `RunAsGrant`), or a declared `STRICT_READONLY` slot.
- **`SignerGroupViolation` (`6030`):** `GUARD_SIGNER_GROUP` found an unauthorized writable group member matching an external signer's or `vaultSigner`'s key, token owner/delegate/close authority, or mint/freeze authority — or detected an unsorted/duplicate group when `requireSortedUnique` was set.

**Recover:** Inspect the caller's account list and route accounts. Never disable `GUARD_SIGNER_GROUP` to silence an unexpected violation; verify why a signer- or vault-controlled account appeared inside the forwarded group.

## A `PolicyVault` grant is compromised, stuck, or expired

**What happens:**
- A delegate key leaks, a policy template no longer matches an upgraded protocol, or a scheduled grant (`ready_slot` / `expiry_ts`) is no longer needed.
- Attempting to run a revoked, expired, unready, or exhausted grant fails before step 0 with `GrantRevoked` (`6037`), `GrantExpired` (`6038`), `GrantNotReady` (`6039`), or `GrantExhausted` (`6040`).

**Recover:**
1. **Stop the delegate immediately:** Call `RevokeGrant` (`disc = 10`) or `CloseGrant` (`disc = 11`) as `owner` (closing zeroes all grant data and returns 100% of rent).
2. **Rescue vault assets unconditionally:** Call [`VaultOwnerInvoke`](/guide/policy-vaults#vaultownerinvoke-mandatory-unconditional-escape-hatch) (`disc = 13`) as `owner` to sweep native SOL, SPL/Token-2022 tokens, Kamino obligations, or Orca positions out of `vault_pda`. `VaultOwnerInvoke` works regardless of template or grant state.
3. **Sweep expired grant rent:** After `expiry_ts`, anyone can call `CloseGrant` (`11`) to return 100% of rent strictly to `grant.owner`.

## The transaction runs too many instructions

**What happens:** Solana caps a transaction at 64 total instructions (including every nested CPI). The 65th fails with Solana's `MaxInstructionTraceLengthExceeded`, not a Ballista code.

**Recover:** Count nested `invoke` lines from simulation logs, reduce batch rows or `repeat` count, or split across transactions. See [Instruction trace](/reference/limits#instruction-trace).

## A call nests too deep

**What happens:** Solana allows at most 5 call frames (`CallDepth` on frame 6). A top-level Ballista run occupies frame 1; a nested Ballista CPI occupies frame 2.

**Recover:** Replace nested Ballista CPIs with [compile-time module inlining](/guide/composition) (`step.inline` / `step::inline`) so composed workflows run flat in Frame 1 with zero extra CPI frames.

## The template has a bug

**What happens:** Finalized bytecode can never be edited in place.

- **Closable template (`immutable: false`, default):** Call `CloseTemplate` (`disc = 5`) as `creator` to close the account and reclaim 100% of its rent, then upload the fixed version (at a new `templateId` or the same ID once closed).
- **Immutable template (`immutable: true`):** `CloseTemplate` fails with `TemplateImmutable` (`6005`), and the rent stays locked permanently. Upload the fixed version under a new `templateId` (`findFreeTemplateId`), update callers, and tell third parties to switch.

Unfinished uploads (`state == UPLOADING`) can always be cancelled with `CancelTemplate` (`disc = 4`) to recover 100% of rent. For small workflows, test and even run in production with zero-rent [`RunInline`](/guide/inline-and-trailers).

## The creator key is compromised

**What happens:**
- **`IMMUTABLE` finalized templates:** The attacker cannot modify or close them.
- **Closable finalized templates:** The attacker can close them with `CloseTemplate` and upload malicious bytecode at the same PDA. Callers using `RunChecked` (pinning `expectedPayloadHash` or `CAP_IMMUTABLE`) reject the swapped template automatically.
- **Unfinished uploads & free IDs:** The attacker can cancel pending uploads or publish new templates under the compromised creator address.

**Recover:** Stop using the compromised key, publish under a new creator key with `immutable: true` for public templates, and pin `expectedPayloadHash` with `RunChecked`.

## A called protocol changes its layout

**What happens:** Templates encode exact discriminators, offsets, and CPI account orders. If a callee program upgrades and changes its struct layout or instruction ABI, `AccountConstraint` v2 discriminator pins, `minDataLength`, `revalidateAccount`, or `require` checks reject the run safely—or the callee rejects the instruction.

**Recover:** Close obsolete closable templates (or publish a fresh `templateId`), update offsets/discriminators against the callee's new IDL, and verify on localnet before switching callers.
