<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
const fmt = (n) => n.toLocaleString('en-US');
</script>

# Lifecycle, `RunInline` & post-condition trailers

You can execute a `BVM2` template in two ways: upload it once to a template PDA (closable or immutable), or ship small bytecode ephemerally with zero rent via `RunInline`. On any run (stored, inline, or grant-based), callers can append a Lighthouse post-condition trailer to bound outcomes inside Frame 1.

Upload snippets continue [Getting started](/guide/getting-started) and reuse its `send`, `creator`, `emptyMessage`, `compiled`, and `payload`.

## Closable vs `IMMUTABLE` stored templates

A stored template lives at a [PDA](/reference/glossary#pda) derived from `['template', creator, template_id_le]` (`template_id: 0..=65,535`). Once finalized, its 128-byte header records its verified 48-byte [`CapabilityManifest`](/guide/trust-model#capability-manifest), and its bytecode can never be edited in place.

One creation-time flag (`TEMPLATE_FLAG_IMMUTABLE`, bit 0) controls whether the account can be closed later:

| Mode | Option | After finalization | Best for |
| --- | --- | --- | --- |
| **Closable** (default) | `immutable: false` | Bytecode cannot change, but `creator` can call `CloseTemplate` (`disc = 5`) to close the PDA and reclaim 100% of rent | Devnet/localnet iteration, short-lived campaigns, private keeper templates |
| **Immutable** | `immutable: true` | Bytecode never changes and `CloseTemplate` fails with `TemplateImmutable` (`6005`); sets `CAP_IMMUTABLE` | Public shared workflows, Squads v4 policies, all [`PolicyVault`](/guide/policy-vaults) templates |

::: tip Protect callers of closable templates with `RunChecked`
Because a creator can close a closable template and later publish different bytecode at the same `(creator, template_id)` PDA, callers should use [`RunChecked`](/guide/trust-model#run-checked) to pin `expectedPayloadHash` (and optionally `CAP_IMMUTABLE`).
:::

## Upload (one-shot or chunked) {#upload}

`CreateTemplate` (`disc = 0`) creates the PDA, checks the hash, verifies `BVM2` bytecode, stamps `CapabilityManifest`, collects the creation fee (if active), and finalizes the template in one instruction.

All {{ facts.protocolExamples }} protocol templates ({{ facts.protocolMinBytes }}–{{ facts.protocolMaxBytes }} B) and all three flagship Policy Vault templates ({{ facts.vaultSizes.aiAgentPaymentVault }}–{{ facts.vaultSizes.deferredSquadsSwap }} B) fit inside a single legacy `CreateTemplate` transaction when no `treasury` account is needed (`<= 926 B`). When `FeeConfig` charges a non-zero fee and a `treasury` account is attached (`<= 893 B` legacy / `891 B` v0), all three Policy Vault templates and 11 of 12 protocol templates fit one-shot, while larger payloads (up to `10,240 B`) upload in chunks automatically:

1. **`BeginTemplate` (`disc = 1`)** allocates `128 + payload_len` bytes in state `UPLOADING`, recording `flags`, `payload_len`, and `payload_hash` (`0` protocol fee).
2. **`WriteTemplateChunk` (`disc = 2`)** appends bytes sequentially (`offset == written_len`, `0` protocol fee).
3. **`FinalizeTemplate` (`disc = 3`)** verifies `written_len == payload_len` and `SHA-256(payload) == payload_hash`, runs `ProgramView::verify`, collects the exact same `template_fee_lamports` as `CreateTemplate` (if active), stamps `CapabilityManifest`, and sets state `FINALIZED`.

Each legacy or v0 transaction holds at most `1,232` bytes. With the creator as sole signer and fee payer:

- **`CreateTemplate` max payload:** **926 bytes** legacy without `treasury`, or **893 bytes** legacy (**891 bytes** v0) with `treasury`.
- **`WriteTemplateChunk` max chunk:** **1,023 bytes** legacy (**1,021 bytes** v0).
- **`FinalizeTemplate` tx size:** **270 bytes** legacy without `treasury`, **303 bytes** legacy with `treasury`.

See [Transaction limits](/reference/limits#transaction-ceilings).

::: code-group

<<< @/../clients/js/examples/start/template-lifecycle.ts#upload [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#chunked [Rust]

:::

## Resume, cancel, or close

If a chunked upload stops partway, the account keeps the bytes already written and records `written_len`. Send only the remaining chunks and `FinalizeTemplate`:

::: code-group

<<< @/../clients/js/examples/start/template-lifecycle.ts#resume [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#resume [Rust]

:::

- **Cancel an unfinished upload (`CancelTemplate`, `disc = 4`):** While `state == UPLOADING`, the creator can close the PDA and recover 100% of rent with `0` protocol fee.
- **Close a closable finalized template (`CloseTemplate`, `disc = 5`):** When `state == FINALIZED` and `immutable == false`, the creator zeroes the header, closes the PDA, and recovers 100% of rent (`0` protocol fee; any creation fee already sent to `treasury` is non-refundable).
- **Publish a new version:** Upload under a fresh `templateId` (`findFreeTemplateId` in `@jac0xb/ballista/kit`), or close a closable template first to reuse its ID.

## Protocol creation fees {#protocol-creation-fees}

Ballista charges flat SOL-only creation fees on template creation (`CreateTemplate` / `FinalizeTemplate`) and grant creation (`CreateGrant`). All execution (`Run`, `RunChecked`, `RunInline`, `RunAsGrant`, `VaultOwnerInvoke`), chunk staging (`BeginTemplate`, `WriteTemplateChunk`), canceling, revoking, and closing are **permanently free (`0` protocol fee, `0 CU` added to `Run`/`RunChecked`)**.

Fees live in one singleton, non-closable **`FeeConfig` PDA** (`["fee_config"]`, exact `88 B`, `discriminator = 3`):

| Setting | Default | Hard protocol cap | Charged on |
| --- | ---: | ---: | --- |
| `template_fee_lamports` | `0.01 SOL` (`10,000,000` lamports) | `0.1 SOL` (`100,000,000` lamports) | `CreateTemplate` (`0`), `FinalizeTemplate` (`3`) |
| `grant_fee_lamports` | `0.002 SOL` (`2,000,000` lamports) | `0.02 SOL` (`20,000,000` lamports) | `CreateGrant` (`9`) |

Key behaviors:

- **Zero fee when uninitialized:** Before `InitFeeConfig` (`14`) runs (such as on a fresh local validator), `CreateTemplate`, `FinalizeTemplate`, and `CreateGrant` still require the canonical `fee_config` PDA (read-only, zero write-lock contention across concurrent creators), treat it as `0` fee, and ignore any trailing `treasury` account.
- **No chunked bypass and no fee on failed verify:** `FinalizeTemplate` charges the exact same `template_fee_lamports` as `CreateTemplate`, only *after* chunk completeness, `SHA-256`, and `ProgramView::verify` succeed. A failed creation reverts atomically with `0` fee paid.
- **Supplying `treasury`:** Whenever the active fee is `> 0`, pass the live `FeeConfig.treasury` as the writable trailing account (`feeTreasury` in `@jac0xb/ballista/kit`, `Some(treasury)` / `.fee_treasury(treasury)` in `ballista-sdk`). Fetch it with `fetchFeeConfigAccount` (TypeScript) or `decode_fee_config_account` (Rust). If `payer == treasury`, Ballista skips the redundant net-zero transfer CPI.
- **Upgrade-authority init and permanent freeze:** Only the program's BPF Loader Upgradeable v3 `ProgramData` upgrade authority can call `InitFeeConfig` (`14`). `FeeConfig.authority` can adjust fees within the hard caps or rotate `authority` / `treasury` via `UpdateFeeConfig` (`15`), or permanently freeze the config by setting `FEE_UPDATE_FLAG_FREEZE_AUTHORITY` with `authority = [0; 32]` (`FeeConfigFrozen`, `6055`, blocks all future updates).
- **Treasury rent floor:** Keep `treasury` funded with at least `890,880` lamports (`Rent::minimum_balance(0)`) before activating any non-zero fee below `890,880` lamports so Solana accepts small transfers into it.

::: code-group

```ts [TypeScript]
import {
  DEFAULT_GRANT_FEE_LAMPORTS,
  DEFAULT_TEMPLATE_FEE_LAMPORTS,
} from '@jac0xb/ballista';
import {
  buildKitCreateGrantInstruction,
  buildKitCreateTemplateInstruction,
  buildKitInitFeeConfigInstruction,
  buildKitUpdateFeeConfigInstruction,
} from '@jac0xb/ballista/kit';

// 1. Initialize the singleton FeeConfig PDA (signed by the program upgrade authority).
const initIx = await buildKitInitFeeConfigInstruction({
  upgradeAuthority,
  authority: feeAuthority,
  treasury,
  templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
  grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
});

// 2. Update fees or rotate treasury/authority later (signed by current FeeConfig.authority).
const updateIx = await buildKitUpdateFeeConfigInstruction({
  authority: feeAuthority,
  newTreasury: treasury,
  templateFeeLamports: DEFAULT_TEMPLATE_FEE_LAMPORTS,
  grantFeeLamports: DEFAULT_GRANT_FEE_LAMPORTS,
});

// 3. Pass `feeTreasury` on template and grant creations whenever the active fee is > 0.
const createTplIx = await buildKitCreateTemplateInstruction({
  compiled,
  creator,
  templateId: 7,
  immutable: true,
  feeTreasury: treasury,
});

const createGrantIx = await buildKitCreateGrantInstruction({
  owner,
  templateAddress,
  salt: 0,
  grantId: 0,
  delegate,
  feeTreasury: treasury,
});
```

<<< @/../clients/rust/examples/docs_guides.rs#fee-config [Rust]

:::

## Ephemeral runs with `RunInline` {#run-inline}

`RunInline` (`disc = 8`) executes `BVM2` bytecode carried directly in the instruction data with **no template PDA, no upload transaction, zero rent, and zero protocol fee**:

```text
[8: u8] | [run_flags: u8] | [program_len: u16] | program_bytes[1..=4096] | run_inputs | [trailer]
```

`RunInline` accepts `0..=64` runtime accounts (no template account slot) and runs `program_bytes` through `ProgramView::verify` before step 0 (skipping `callee_set_hash` SHA-256 because no header is stored).

- **Legacy / v0 transactions (`1,232 B` limit):** Templates up to ~250–400 bytes fit alongside their account keys and inputs with zero rent.
- **Version 1 transactions (`4,096 B` limit):** `MAX_INLINE_PAYLOAD_LEN = 4,096` lets full DeFi templates run inline once Solana v1 transactions are active.

::: code-group

```ts [TypeScript]
import { postConditions } from '@jac0xb/ballista';
import { SYSTEM_PROGRAM_ADDRESS, buildKitRunInlineInstruction } from '@jac0xb/ballista/kit';

const ix = buildKitRunInlineInstruction({
  compiled,
  accounts: {
    systemProgram: { address: SYSTEM_PROGRAM_ADDRESS },
    vault: { address: vault.address, signer: vault },
    destination: { address: destination },
  },
  inputs: { reserve: 2_000_000n },
  postConditions: [postConditions.solMaxDebit('vault', 500_000_000n)],
});
```

<<< @/../clients/rust/examples/docs_guides.rs#post-condition-trailer [Rust]

:::

Use **`RunInline`** for one-off workflows, wallet-assembled guards, small templates (`<= 250 B` on v0), or testing without rent. Measured Mollusk cost (`fixtures/cu-ceilings.json`): **{{ fmt(facts.cu.inlineEmpty) }} CU** empty inline run and **{{ fmt(facts.cu.inlineTransfer) }} CU** single-transfer inline run (vs **{{ fmt(facts.cu.emptyRun) }} CU** and **{{ fmt(facts.cu.singleTransfer) }} CU** stored).

Use **stored templates (`CreateTemplate` + `RunChecked`)** when callers repeat the workflow, when a multisig pins a template hash, when a `PolicyVault` requires an immutable template, or when saving transaction bytes on v0 matters.

## Lighthouse post-condition trailers {#post-condition-trailers}

Setting `RUN_FLAG_HAS_TRAILER` (`run_flags = 0x01`) on `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` lets any caller (wallet, aggregator, or keeper) append a compact binary trailer right after `run_inputs`.

Ballista snapshots pre-state **before step 0** and checks post-state **after the template finishes** (after dirty `grant.state` flushes and before `AUTO_CLOSE_ON_EXHAUST` closes `grant_pda`), all inside Frame 1 with zero extra instructions and zero rent.

When `RUN_FLAG_HAS_TRAILER == 0`, the trailer path is never entered (**0 CU overhead**). When active, a single-transfer run with a 2-rule trailer measures **{{ fmt(facts.cu.singleTransferTrailer) }} CU** vs **{{ fmt(facts.cu.singleTransfer) }} CU** without a trailer.

### The 7 post-condition assertions

Every `acct_idx: u8` indexes **`runtime_accounts`** (`0..runtime_accounts.len()`, excluding prefix accounts so indices work identically across `Run`, `RunChecked`, `RunInline`, and `RunAsGrant`). Up to **16** assertions fit in **512 bytes**.

| Kind | Constant | Wire size | Pre-snapshot (before PC 0) | Post-assertion (after template) |
| ---: | --- | ---: | --- | --- |
| `1` | `PC_SOL_MIN_DELTA` | 10 B | `pre = acct.lamports()` | `(post as i128) - (pre as i128) >= min_delta` |
| `2` | `PC_SOL_MAX_DEBIT` | 10 B | `pre = acct.lamports()` | `pre.saturating_sub(post) <= max_debit` |
| `3` | `PC_TOKEN_MIN_DELTA` | 10 B | `0` if empty System-owned ATA, else SPL/Token-2022 `amount` (`64..72`) | SPL/Token-2022 `len >= 165`, `(post as i128) - (pre as i128) >= min_delta` |
| `4` | `PC_TOKEN_MAX_DEBIT` | 10 B | SPL/Token-2022 `len >= 165`, `amount` (`64..72`) | SPL/Token-2022 `len >= 165`, `pre.saturating_sub(post) <= max_debit` |
| `5` | `PC_TOKEN_AUTHORITY_UNCHANGED` | 2 B | SHA-256 of `owner(32..64) \|\| delegate..state(72..109) \|\| delegated_amount..close_authority(121..165)` | Post-run SHA-256 equals pre-snapshot hash |
| `6` | `PC_ACCOUNT_OWNER_IS` | 34 B | Validates `acct_idx < runtime_accounts.len()` | `acct.owner() == expected_owner` |
| `7` | `PC_ACCOUNT_DATA_EQ` | `5 + len` B | Validates `acct_idx` and `1 <= len <= 64` | `data[offset..offset+len] == expected` |

### Why `PC_TOKEN_AUTHORITY_UNCHANGED` matters

A rogue CPI can leave a token balance untouched (passing `PC_TOKEN_MAX_DEBIT`) while calling `SPL::Approve` or `SPL::SetAuthority` to steal future control. `PC_TOKEN_AUTHORITY_UNCHANGED` takes only **2 bytes** and hashes `owner`, `delegate`, `state`, `delegated_amount`, and `close_authority` before and after the run, reverting any zero-debit authority hijack atomically.

### Bounding an untrusted swap in 23 bytes

```ts
import { postConditions } from '@jac0xb/ballista';
import { buildKitRunCheckedInstruction } from '@jac0xb/ballista/kit';

const ix = buildKitRunCheckedInstruction({
  compiled,
  templateAddress,
  accounts,
  inputs,
  postConditions: [
    postConditions.tokenMaxDebit('sourceAta', 1_000_000_000n), // spend at most 1 wSOL
    postConditions.tokenMinDelta('destinationAta', 150_000_000n), // receive at least 150 USDC (even if ATA starts uncreated)
    postConditions.tokenAuthorityUnchanged('sourceAta'), // block SPL::Approve / SetAuthority hijacks
  ],
});
```

### Error reporting

- **Malformed trailer** (0 or >16 assertions, unknown kind, truncated/trailing bytes, out-of-range account index, `len == 0` or `len > 64`) fails before step 0 with `InvalidPostCondition` (`6031`, context `0..15` or `0xFFFF`).
- **Failed assertion** reverts the entire transaction with `PostConditionFailed` (`6032`, context `0..15`). `explainRunError` decodes both automatically.

See [Security & failure modes](/guide/security#failure-modes) for recovery procedures.
