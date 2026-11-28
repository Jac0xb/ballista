# Capability manifests, `RunChecked` & signing transparency

Before signing a Solana transaction that runs someone else's template — or funding a [`PolicyVault`](/guide/policy-vaults) — a wallet or multisig needs fast, trustworthy answers to five questions:

1. Which programs can this template call?
2. Can it re-enter Ballista itself?
3. Does it branch on the clock (a classic simulation-evasion trick)?
4. Can it drain caller- or vault-owned accounts through an unguarded account group?
5. Can the creator close or swap this template later?

In `BVM2`, the on-chain verifier answers all five deterministically at upload time, stamps a 48-byte **`CapabilityManifest`** into the template account header, lets callers enforce those guarantees on chain via **`RunChecked`**, and gates all vault policies with **`CAP_VAULT_ELIGIBLE`**.

## What `CapabilityManifest` stores

Every finalized `TemplateAccountHeader` v3 (128 bytes) stores a 48-byte `CapabilityManifest` at bytes `80..128` computed by `common/src/kernel.rs`:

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

### Safety guarantee bits (`0..=12`) vs effect bits (`16..=26`)

Safety bits (`0..=12`) are positive guarantees designed for bitmask matching in `RunChecked` and `CreateGrant`:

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
| 8 | `CAP_NO_DYNAMIC_WRITABLE` | No `DYNAMIC_WRITABLE` account slots and no forwarded account groups |
| 9 | `CAP_STRICT_READONLY_COMPLETE` | Every non-writable declared account sets `STRICT_READONLY` |
| 10 | `CAP_ZERO_CPI` | Template makes zero CPIs (pure assertion / calculation) |
| 11 | `CAP_IMMUTABLE` | Template was created with `TEMPLATE_FLAG_IMMUTABLE` and can never be closed |
| 12 | `CAP_VAULT_ELIGIBLE` | All six Strict Vault Gate requirements hold (`CAP_IMMUTABLE \| CAP_ALL_PROGRAMS_PINNED \| CAP_ALL_READS_PINNED \| CAP_NO_SELF_REENTRY \| CAP_NO_CLOCK_BRANCH \| CAP_NO_UNSCANNED_GROUPS`, mask `0x085B`) |

Informational effect bits (`16..=26`) summarize what features the template uses:

- `16` `CAP_FORWARDS_UNSCANNED_GROUP`
- `17` `CAP_DELEGATES_SIGNER_TO_CPI`
- `18` `CAP_USES_INTROSPECTION`
- `19` `CAP_USES_CLOCK`
- `20` `CAP_USES_EMIT`
- `21` `CAP_USES_RETURN_DATA`
- `22` `CAP_HAS_BATCH`
- `23` `CAP_HAS_GROUPS`
- `24` `CAP_USES_VAULT_SIGNING` — declares `ACCOUNT_VAULT_SIGNER` or executes `OP_INVOKE_VAULT_SIGNED` (`38`)
- `25` `CAP_USES_GRANT_STATE` — executes `OP_READ_BOUND_PARAM` (`39`), `OP_READ_GRANT_STATE` (`40`), `OP_WRITE_GRANT_STATE` (`41`), `META_GRANT_*` (`8..=14`), or `OP_DUTCH_BOUNTY` (`42`) with `flags == 0`
- `26` `CAP_USES_DUTCH_BOUNTY` — executes `OP_DUTCH_BOUNTY` (`42`)

### Strict Vault Gate (`VaultPolicyNotEligible`, `6138`)

If any bit in `CAP_VAULT_FEATURE_MASK` (`CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY`) is set, `ProgramView::verify` rejects the template with **`VaultPolicyNotEligible` (`6138`)** unless all six `CAP_VAULT_ELIGIBLE_REQUIREMENTS` hold. The error's high-16-bit `context` is the exact missing bitmask; decode it with `decodeMissingVaultCapabilities` (TypeScript) or `decode_missing_vault_capabilities` (Rust). See [Policy vaults, grants & intents](/guide/policy-vaults).

### `callee_set_hash`

- **0 CPIs:** `callee_set_hash` is `[0x00; 32]` and `pinned_callee_count` is `0`.
- **Any unpinned CPI callee:** `callee_set_hash` is `[0xFF; 32]` and `pinned_callee_count` is `0`.
- **All CPI callees address-pinned:** Ballista collects unique 32-byte callee addresses, sorts them lexicographically, and computes `SHA-256("BVM2_CALLEES" || sorted[0] || ... || sorted[k-1])`.

## Enforce guarantees on chain with `RunChecked`

`Run` (`disc = 6`) runs whatever finalized payload sits at the template PDA. If a template was created closable (`immutable: false`), the creator could close it and recreate a different template at the same PDA.

`RunChecked` (`disc = 7`) removes that TOCTOU risk and lets policies enforce safety bits on chain before instruction 0 executes:

1. Checks `header.payload_hash == expected_payload_hash` (else `HashMismatch`, `6008`).
2. Checks `(header.manifest.cap_flags & required_cap_flags) == required_cap_flags` (else `CapabilityMismatch`, `6009`).

::: code-group

```ts [TypeScript]
import {
  CAP_ALL_PROGRAMS_PINNED,
  CAP_IMMUTABLE,
  CAP_NO_CLOCK_BRANCH,
  CAP_NO_SELF_REENTRY,
  CAP_NO_UNSCANNED_GROUPS,
} from '@jac0xb/ballista';
import { buildKitRunCheckedInstruction } from '@jac0xb/ballista/kit';

const SAFE_POLICY =
  CAP_ALL_PROGRAMS_PINNED |
  CAP_NO_SELF_REENTRY |
  CAP_NO_CLOCK_BRANCH |
  CAP_NO_UNSCANNED_GROUPS |
  CAP_IMMUTABLE;

const ix = buildKitRunCheckedInstruction({
  compiled,
  templateAddress,
  expectedPayloadHash: compiled.hash,
  requiredCapFlags: SAFE_POLICY,
  accounts,
  inputs,
});
```

```rust [Rust]
use ballista_sdk::{
    CAP_ALL_PROGRAMS_PINNED, CAP_IMMUTABLE, CAP_NO_CLOCK_BRANCH,
    CAP_NO_SELF_REENTRY, CAP_NO_UNSCANNED_GROUPS,
};

let safe_policy = CAP_ALL_PROGRAMS_PINNED
    | CAP_NO_SELF_REENTRY
    | CAP_NO_CLOCK_BRANCH
    | CAP_NO_UNSCANNED_GROUPS
    | CAP_IMMUTABLE;

let ix = compiled
    .run_checked(template_address, safe_policy)
    .account("systemProgram", SYSTEM_PROGRAM_ID)
    .account("vault", vault)
    .account("destination", destination)
    .input("reserve", 2_000_000u64)
    .instruction()?;
```

:::

Because `CAP_ALL_PROGRAMS_PINNED` is computed by the on-chain verifier, `RunChecked` moves program-pinning enforcement from SDK convention into an **on-chain check**.

## Squads v4 policy readiness

Multisigs like Squads v4 need deterministic review before members sign a proposal. A template is **Squads-ready** when its manifest satisfies:

- `CAP_ALL_PROGRAMS_PINNED` — no unpinned callee that a transaction builder could swap;
- `CAP_NO_SELF_REENTRY` — no hidden nested Ballista calls;
- `CAP_NO_CLOCK_BRANCH` — no clock-gated branches that could behave differently in simulation vs mainnet;
- `CAP_NO_UNSCANNED_GROUPS` — every signer- or vault-signer-delegating forwarded group is protected by `GUARD_SIGNER_GROUP`;
- `CAP_IMMUTABLE` — the creator can never close and replace the template PDA between proposal creation and execution.

For deferred Squads execution (*"Sign Monday, Swap Wednesday"*), pair a `CAP_VAULT_ELIGIBLE` template with a `PolicyVault` owned by the Squads Vault PDA and attach a [Lighthouse v2 post-condition trailer](/guide/inline-and-trailers) (`PC_TOKEN_MAX_DEBIT`, `PC_TOKEN_MIN_DELTA`, `PC_TOKEN_AUTHORITY_UNCHANGED`).

## Deterministic disassembly & natural-language signing previews

Both SDKs expose a byte-identical deterministic disassembler and inspector:

- TypeScript: `inspectTemplate(bytes)` and `disassembleTemplate(bytes, manifest?)`
- Rust: `inspect_template(&bytes)` and `disassemble_template(&bytes, manifest.as_ref())` (or `ballista_common::template::disassemble`)

For human signers and wallet UIs, [Ballista Studio](/guide/studio) compiles any raw `BVM2` hex/base64 payload, 128-byte `TemplateAccount`, or 200..=328-byte `GrantAccount` into an **Action-First Natural Language Signing Report** highlighting what moves funds, pinned callees, `VAULT ELIGIBLE` status, worst-case VM CU, Squads readiness (`READY` / `CAUTION` / `UNSAFE`), and decoded Lighthouse post-condition bounds.
