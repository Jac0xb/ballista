# Trust & capabilities

Who controls what during a Ballista run, what the on-chain verifier proves, how `CapabilityManifest` and `RunChecked` expose those guarantees to signers, how `FeeConfig` authority is bounded, and where PDA signing occurs.

## Who controls what

- **The template author** defines accounts, inputs, constraints, and steps. Once finalized, bytecode never changes in place. If created `immutable: true` (mandatory for all [`PolicyVault`](/guide/policy-vaults) templates), the author can never close or replace it. If closable (the default for non-vault templates), the author can close it and upload new bytecode at the same PDA; [`RunChecked`](#run-checked) blocks that swap by pinning `expectedPayloadHash`.
- **The vault owner (for `PolicyVault`s)** is one single pubkey (EOA, hardware wallet, or Squads v4 Vault PDA). The owner funds the zero-rent `PolicyVault` PDA, creates, revokes, or closes grants, and keeps the unconditional `VaultOwnerInvoke` escape hatch.
- **The caller, delegate, or transaction builder** chooses runtime inputs, unconstrained accounts, account-group members, and sibling instructions. Treat callers as untrusted unless the template pins the field, commits it via `grant.bound_params_hash`, or attaches a [Lighthouse post-condition trailer](/guide/template-lifecycle#post-condition-trailers).
- **Called programs (and their upgrade authorities)** decide what each CPI does. Ballista cannot prevent an upgradeable callee from changing behavior later; pin callees you trust and verify post-CPI outcomes.
- **The fee config authority (for `FeeConfig`)** can update flat SOL creation fees only within hard-coded protocol caps (`<= 0.1 SOL` per template, `<= 0.02 SOL` per grant), rotate `authority` or `treasury`, or permanently freeze `FeeConfig` (`authority = [0; 32]`). It can never charge execution fees, touch vault funds, close `FeeConfig`, or close any template or grant.
- **Ballista** verifies bytecode, stamps `CapabilityManifest`, enforces the Strict Vault Gate, validates constraints and post-conditions, executes steps, collects active creation fees, and signs PDAs strictly in the four categories listed under [Signing](#signing).
- **Pre-release upgrade authority:** The current build (`BLSTAm...`) is unaudited, upgradeable, and not on mainnet. Production mainnet releases will be audited and deployed immutable with no upgrade authority; see [Deployments](#deployments).

## Static verification gates {#finalization-checks}

Every `BVM2` payload passes these linear-time gates in `ProgramView::verify` before `CreateTemplate` or `FinalizeTemplate` stamps its `CapabilityManifest`, or before `RunInline` executes step 0:

<FinalizationGates />

On every run, Ballista validates every fixed and batch-row account against its `AccountConstraint`, streams and validates `run_inputs` (plus `sha256(bound_params)` on `RunAsGrant`), snapshots caller-attached post-conditions, executes the bytecode, flushes dirty `grant.state` (on `RunAsGrant`), and verifies every post-condition before committing.

## `CapabilityManifest` {#capability-manifest}

Before signing a transaction that runs someone else's template, a wallet or multisig needs fast answers to five questions: which programs it can call, whether it can re-enter Ballista, whether it branches on the clock, whether it forwards unscanned writable groups, and whether the creator can replace it later.

Every finalized `TemplateAccountHeader` (128 bytes) stores a 48-byte `CapabilityManifest` at bytes `80..128` computed deterministically by `common/src/kernel.rs`:

| Field | Size | Meaning |
| --- | ---: | --- |
| `cap_flags` | `u32` | Safety guarantee bits (`0..=12`) and effect presence bits (`16..=26`) |
| `worst_case_vm_cu` | `u32` | Static worst-case Ballista VM compute bound (`<= 400,000`) |
| `max_expanded_cpis` | `u8` | Worst-case dynamic CPI count across all loops and branches (`0..=64`) |
| `max_cpi_accounts` | `u8` | Max accounts passed to any CPI (`64` if any CPI forwards a group) |
| `max_signer_slots` | `u8` | Worst-case external runtime signer slots (`ACCOUNT_SIGNER`, `0..=64`) |
| `max_writable_slots` | `u8` | Worst-case declared writable / dynamic-writable slots (`0..=64`) |
| `pinned_callee_count` | `u8` | Distinct address-pinned CPI callee programs (`0` if unpinned or 0 CPIs) |
| `max_cpi_data_len` | `u16` | Largest worst-case instruction data across all CPIs (`0..=4,096`) |
| `callee_set_hash` | `[u8; 32]` | Deterministic commitment over sorted unique pinned CPI program IDs |

### Safety guarantee bits (`0..=12`) and effect bits (`16..=26`)

| Bit | Constant | Guarantee when set |
| ---: | --- | --- |
| 0 | `CAP_ALL_PROGRAMS_PINNED` | Every CPI program and PDA program pins an exact `address` |
| 1 | `CAP_ALL_READS_PINNED` | Every `READ_ACCOUNT` target pins an `address` or `owner_a` |
| 2 | `CAP_ALL_READS_DISCRIMINATED` | Every `READ_ACCOUNT` target pins an `address` or `1..=8` byte `discriminator` |
| 3 | `CAP_NO_SELF_REENTRY` | Zero CPIs, or all callees pinned and none equals Ballista's program ID |
| 4 | `CAP_NO_CLOCK_BRANCH` | No `OP_CLOCK` or `OP_DUTCH_BOUNTY` value (including via `grant.state`) feeds `IF`, `BREAK_IF`, `REPEAT`, or a CPI `when` guard |
| 5 | `CAP_NO_CLOCK` | Template contains zero `OP_CLOCK` and zero `OP_DUTCH_BOUNTY` instructions |
| 6 | `CAP_NO_UNSCANNED_GROUPS` | Every signer- or vault-signer-delegating group CPI is dominated by `GUARD_SIGNER_GROUP` (without `ALLOW_SIGNER_WRITABLE`) |
| 7 | `CAP_NO_SIGNER_DELEGATION` | No CPI passes any external `ACCOUNT_SIGNER` as a signer |
| 8 | `CAP_NO_DYNAMIC_WRITABLE` | No `DYNAMIC_WRITABLE` slots and no forwarded account groups |
| 9 | `CAP_STRICT_READONLY_COMPLETE` | Every non-writable declared account sets `STRICT_READONLY` |
| 10 | `CAP_ZERO_CPI` | Template makes zero CPIs |
| 11 | `CAP_IMMUTABLE` | Template was created with `TEMPLATE_FLAG_IMMUTABLE` and can never be closed |
| 12 | `CAP_VAULT_ELIGIBLE` | All six Strict Vault Gate requirements hold (`CAP_IMMUTABLE \| CAP_ALL_PROGRAMS_PINNED \| CAP_ALL_READS_PINNED \| CAP_NO_SELF_REENTRY \| CAP_NO_CLOCK_BRANCH \| CAP_NO_UNSCANNED_GROUPS`, mask `0x085B`) |

Informational effect bits (`16..=26`): `16` `CAP_FORWARDS_UNSCANNED_GROUP`, `17` `CAP_DELEGATES_SIGNER_TO_CPI`, `18` `CAP_USES_INTROSPECTION`, `19` `CAP_USES_CLOCK`, `20` `CAP_USES_EMIT`, `21` `CAP_USES_RETURN_DATA`, `22` `CAP_HAS_BATCH`, `23` `CAP_HAS_GROUPS`, `24` `CAP_USES_VAULT_SIGNING`, `25` `CAP_USES_GRANT_STATE`, `26` `CAP_USES_DUTCH_BOUNTY`.

If any bit in `24..=26` is set, `ProgramView::verify` rejects finalization with **`VaultPolicyNotEligible` (`6138`)** unless all six `CAP_VAULT_ELIGIBLE` requirements hold. Decode the missing mask with `decodeMissingVaultCapabilities` (TypeScript) or `decode_missing_vault_capabilities` (Rust).

`callee_set_hash` is `[0x00; 32]` for 0 CPIs, `[0xFF; 32]` if any CPI callee is unpinned, or `SHA-256("BVM2_CALLEES" || sorted_unique_callees...)` when every CPI callee is address-pinned.

## Enforce guarantees on chain with `RunChecked` {#run-checked}

`Run` (`disc = 6`) runs whatever finalized payload sits at the template PDA. `RunChecked` (`disc = 7`) removes closable-template swap risk and enforces safety bits on chain before step 0:

1. Checks `header.payload_hash == expected_payload_hash` (else `HashMismatch`, `6008`).
2. Checks `(header.manifest.cap_flags & required_cap_flags) == required_cap_flags` (else `CapabilityMismatch`, `6009`).

::: code-group

```ts [TypeScript]
import { capabilityFlag } from '@jac0xb/ballista';
import { buildKitRunCheckedInstruction } from '@jac0xb/ballista/kit';

const SAFE_POLICY =
  capabilityFlag.allProgramsPinned |
  capabilityFlag.noSelfReentry |
  capabilityFlag.noClockBranch |
  capabilityFlag.noUnscannedGroups |
  capabilityFlag.immutable;

const ix = buildKitRunCheckedInstruction({
  compiled,
  templateAddress,
  expectedPayloadHash: compiled.hash,
  requiredCapFlags: SAFE_POLICY,
  accounts,
  inputs,
});
```

<<< @/../clients/rust/examples/docs_guides.rs#run-checked [Rust]

:::

A template is **Squads-ready** when its manifest sets `CAP_ALL_PROGRAMS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`, `CAP_NO_UNSCANNED_GROUPS`, and `CAP_IMMUTABLE`. Both SDKs expose byte-identical disassembly (`inspectTemplate` / `disassembleTemplate` in TypeScript; `inspect_template` / `disassemble_template` in Rust), and [Ballista Studio](/guide/studio) generates plain-English signing reports from raw bytecode, `GrantAccount`, or `FeeConfig` hex.

## Privileges, `STRICT_READONLY`, and aliasing {#privileges}

A CPI can pass a declared account as `signer`, `vaultSigner`, `writable`, or `dynamicWritable` only if its `AccountConstraint` and active instruction allow it:

- **`ACCOUNT_VAULT_SIGNER` (`1 << 5`):** Fixed slots only, mutually exclusive with `SIGNER` and `EXECUTABLE`. Valid only on `OP_INVOKE_VAULT_SIGNED` inside `RunAsGrant` (rejected outside `RunAsGrant` with `GrantRequired`, `6045`), and verified equal to the active `vault_pda`.
- **`ACCOUNT_STRICT_READONLY` and `authorize_vault_cpi`:** Before any CPI, Ballista checks every writable CPI meta against `template_pda`, `grant_pda` (during `RunAsGrant`, reinforced by an active shared borrow), and every `STRICT_READONLY` slot, failing with `StrictReadonlyViolation` (`6029`). `validate_account` never rejects transaction-wide `is_writable` on `STRICT_READONLY` slots, so sibling instructions like `Pyth::post_update + Run` compose cleanly.
- **`OP_GUARD_SIGNER_GROUP`:** Blocks writable account-group members from draining either an external `ACCOUNT_SIGNER` or an `ACCOUNT_VAULT_SIGNER`'s SOL, SPL/Token-2022 accounts, or Mint authorities (`SignerGroupViolation`, `6030`).
- **Aliased accounts:** Unless prevented by `STRICT_READONLY`, `GUARD_SIGNER_GROUP`, or an explicit check, a transaction may pass the same address in two declared slots. Whenever a template assumes two accounts are distinct (such as sender and receiver), require `notEqual(accountKey(a), accountKey(b))`.

## Signing {#signing}

Ballista uses PDA signing strictly in **four categories**, and nowhere else:

1. **Creating a `TemplateAccount` PDA** (`["template", creator, template_id_le]`) in `CreateTemplate` and `BeginTemplate`.
2. **Creating a `GrantAccount` PDA** (`["grant", vault_pda, grant_id_le]`) in `CreateGrant`.
3. **`PolicyVault` CPI signing** (`["vault", owner, policy_template, salt_le, vault_bump]`):
   - in `RunAsGrant` via `OP_INVOKE_VAULT_SIGNED` (gated by `CAP_VAULT_ELIGIBLE` and valid grant authorization), and
   - in `VaultOwnerInvoke` (`disc = 13`) when `owner` signs the transaction, refusing `target_program == BALLISTA_ID` (`SelfReentryForbidden`, `6047`) and Ballista-owned vaults (`InvalidVaultAccount`, `6046`).
4. **Creating the singleton `FeeConfig` PDA** (`["fee_config", bump]`) in `InitFeeConfig` (`disc = 14`), authorized strictly by the BPF Loader Upgradeable v3 `ProgramData` upgrade authority.

Every plain `OP_INVOKE` runs via `invoke_bounded(..., &[])` with **zero PDA signer seeds**. `assertPda` only checks address derivation and never grants signing authority.

## Pins and `unsafeUnpinned` {#pins}

`AccountConstraint` pins three independent facts on any fixed or batch-row account, checked before step 0 and re-checkable mid-run with `step.revalidateAccount`:

- **`address`:** Exact 32-byte pubkey. Always pin CPI callees, PDA programs, and known mints or sysvars.
- **`owner` or `owners: [ownerA, ownerB]`:** One or two allowed owner programs (for example `[TOKEN_PROGRAM, TOKEN_2022_PROGRAM]`).
- **`discriminator` (1–8 bytes at any `u16` offset):** Pins an Anchor 8-byte account discriminator (or custom tag) inside `minDataLength`, preventing type confusion between different structs owned by the same program.

Both SDK compilers refuse unpinned CPI programs and unpinned account reads by default. Setting `unsafeUnpinned: true` (TypeScript) or `.unsafe_unpinned()` (Rust) turns off the compiler check for one slot; it is not stored on chain, and omitting pins clears the corresponding `CAP_*` bits in `CapabilityManifest` so `RunChecked`, the Strict Vault Gate, and [Ballista Studio](/guide/studio) flag or reject the template.

## Deployments {#deployments}

Each production release of Ballista will deploy under its own immutable program ID with no upgrade authority. **No mainnet release exists yet.**

- **Pre-release program ID:** [`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`](https://explorer.solana.com/address/BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR?cluster=devnet) (unaudited, upgradeable pre-release; build from source for localnet or devnet testing)
- **Pre-release upgrade authority:** `A9TciQEkWp1uh8ee4DpPyXgi4twSfUuNFe9sGEvjxfsQ`

Because template, vault, grant, and fee-config PDAs derive from the Ballista program ID, every deployment has its own isolated namespace. Both SDKs accept custom program IDs (`programAddress` in TypeScript; `*_for_program` functions in Rust).
