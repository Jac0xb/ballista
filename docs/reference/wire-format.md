# Wire format

Binary specification of Ballista `BVM2`, Lighthouse post-condition trailers, Policy Vaults, and `FeeConfig`: all 16 instruction layouts (`0..=15`), `TemplateAccountHeader` v3 (128 B) + `CapabilityManifest` (48 B), `PolicyVault` PDA (0 B) + `GrantAccountHeader` v1 (200 B + `0..=128 B` state), `FeeConfigHeader` v1 (88 B), the 10-section `BVM2` payload, the 42-opcode compact 4-byte ISA, caller-attached post-condition trailers, `BEV2` run events, 2-slice `OP_EMIT`, and deterministic disassembly.

`common/src/instruction.rs`, `common/src/template/{account,wire,trailer,disassemble}.rs`, and `common/src/kernel.rs` are the Rust sources of truth. All multi-byte integers are **little-endian**.

## Instructions (`0..=15`) {#instructions}

| Disc | Constant | Accounts | Wire data after 1-byte discriminator |
| ---: | --- | --- | --- |
| `0` | `IX_CREATE_TEMPLATE` | 4 or 5: `[creator(s,w), template(w), system(ro,exec), fee_config(ro), treasury?(w iff fee>0)]` | `template_id: u16 \| flags: u8 \| payload_hash: [u8;32] \| payload: [u8; 1..=10240]` |
| `1` | `IX_BEGIN_TEMPLATE` | `[creator(s,w), template(w), system(ro,exec)]` | `template_id: u16 \| flags: u8 \| payload_len: u32 \| payload_hash: [u8;32]` (39 B exact) |
| `2` | `IX_WRITE_TEMPLATE_CHUNK` | `[creator(s,w), template(w)]` | `offset: u32 \| bytes: [u8; 1..=10240]` |
| `3` | `IX_FINALIZE_TEMPLATE` | 4 or 5: `[creator(s,w), template(w), system(ro,exec), fee_config(ro), treasury?(w iff fee>0)]` | empty |
| `4` | `IX_CANCEL_TEMPLATE` | `[creator(s,w), template(w)]` | empty (`state == UPLOADING` only; refunds rent, 0 fee) |
| `5` | `IX_CLOSE_TEMPLATE` | `[creator(s,w), template(w)]` | empty (`state == FINALIZED` & non-immutable only; refunds rent, 0 fee) |
| `6` | `IX_RUN` | `[template(ro), ...runtime_accounts]` (`1..=64`) | `run_flags: u8 \| run_data[0..=1536]` (`run_inputs \| [trailer]`) |
| `7` | `IX_RUN_CHECKED` | `[template(ro), ...runtime_accounts]` (`1..=64`) | `run_flags: u8 \| expected_payload_hash: [u8;32] \| required_cap_flags: u32 \| run_data[0..=1536]` |
| `8` | `IX_RUN_INLINE` | `[...runtime_accounts]` (`0..=64`, no template account) | `run_flags: u8 \| program_len: u16 \| program_bytes[1..=4096] \| run_data[0..=1536]` |
| `9` | `IX_CREATE_GRANT` | 6 or 7: `[owner(s), payer(s,w), template(ro), grant_pda(w), system(ro,exec), fee_config(ro), treasury?(w iff fee>0)]` | `CreateGrantHeader` (90 B) `\|` `initial_state` (`0` B for zero-init, or exact `state_len` B) |
| `10` | `IX_REVOKE_GRANT` | Exact 2: `[owner(s), grant_pda(w)]` | empty (idempotently sets `GRANT_FLAG_REVOKED`) |
| `11` | `IX_CLOSE_GRANT` | Exact 3: `[authority(s), grant_pda(w), rent_recipient(w)]` | empty (`owner` anytime, or anyone when `expiry_ts > 0 && now > expiry_ts && rent_recipient == owner`; zeroes data & refunds rent) |
| `12` | `IX_RUN_AS_GRANT` | `[template(ro), grant_pda(w), vault_pda(ro/w), caller(s if !PUBLIC), [rent_recipient(w) iff AUTO_CLOSE], ...runtime_accounts]` (`<= 64`) | `run_flags: u8 \| bound_params_len: u16 \| bound_params[0..=1024] \| run_data[0..=1536]` |
| `13` | `IX_VAULT_OWNER_INVOKE` | `[owner(s), vault_pda(ro/w), target_program(exec), ...cpi_accounts]` (`3..=64`) | `VaultOwnerInvokeHeader` (36 B) `\|` `[writable_mask: u64 \| signer_mask: u64 (16 B iff flags & 1 != 0)]` `\|` `cpi_data[0..=4096]` |
| `14` | `IX_INIT_FEE_CONFIG` | Exact 5: `[upgrade_authority(s), payer(s,w), program_data(ro), fee_config(w), system(ro,exec)]` | `FeeConfigIxHeader` (81 B exact; total instruction data 82 B) |
| `15` | `IX_UPDATE_FEE_CONFIG` | Exact 2: `[authority(s), fee_config(w)]` | `FeeConfigIxHeader` (81 B exact; total instruction data 82 B) |

Flag masks (any unknown non-zero bit fails with `InvalidInstructionData`, `6000`):
- **Creation flags (`CreateTemplate`, `BeginTemplate`):** bit `0` = `TEMPLATE_FLAG_IMMUTABLE` (`0x01`).
- **Run flags (`Run`, `RunChecked`, `RunInline`, `RunAsGrant`):** bit `0` = `RUN_FLAG_HAS_TRAILER` (`0x01`). When clear, `run_data.len() <= 1,024` and `InputReader` must consume every byte. When set, `run_data.len() <= 1,536`, `InputReader` consumes `<= 1,024` bytes, and `run_data[consumed..]` (`1..=512` bytes) parses as a complete `PostConditionTrailer`.
- **Grant creation flags (`CreateGrant`):** `GRANT_CREATE_FLAGS_MASK = 0x03` (`bit 0 = AUTO_CLOSE_ON_EXHAUST`, `bit 1 = PUBLIC_DELEGATE`; `bit 2 = REVOKED` forbidden at create).
- **`VaultOwnerInvoke` flags:** `VAULT_OWNER_INVOKE_FLAGS_MASK = 0x01` (`bit 0 = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS`: selects explicit `writable_mask` + `signer_mask` over passthrough mode).
- **Fee config flags (`InitFeeConfig`, `UpdateFeeConfig`):** `FEE_UPDATE_FLAGS_MASK = 0x01` (`bit 0 = FEE_UPDATE_FLAG_FREEZE_AUTHORITY`: must be set **iff** `authority == [0; 32]`, permanently freezing updates).

### `CreateGrantHeader` (90 bytes after disc `9`)

| Offset | Size | Field | Validation |
| ---: | ---: | --- | --- |
| `0` | `2` | `salt_le` | `u16` LE |
| `2` | `2` | `grant_id_le` | `u16` LE |
| `4` | `1` | `flags` | `flags & !0x03 == 0` |
| `5` | `1` | `state_len` | `0..=128` |
| `6` | `4` | `max_runs_le` | `u32` LE (`> 0` required if `AUTO_CLOSE_ON_EXHAUST` set) |
| `10` | `8` | `expiry_ts_le` | `i64` LE (`>= 0`; `0` = no expiry) |
| `18` | `8` | `ready_slot_le` | `u64` LE (`0` = immediately ready) |
| `26` | `32` | `delegate` | `[u8; 32]` (`[0; 32]` **iff** `PUBLIC_DELEGATE` set) |
| `58` | `32` | `bound_params_hash` | `SHA-256(bound_params)` (`EMPTY_BOUND_PARAMS_HASH` for empty) |
| `90` | `0` or `state_len` | `initial_state` | Empty for zero-init, or exact `state_len` bytes |

### `VaultOwnerInvokeHeader` (36 bytes after disc `13`)

| Offset | Size | Field | Validation |
| ---: | ---: | --- | --- |
| `0` | `32` | `policy_template` | `[u8; 32]` (vault derivation seed; account need not exist) |
| `32` | `2` | `salt_le` | `u16` LE |
| `34` | `1` | `vault_bump` | `u8` (canonical `vault_pda` bump) |
| `35` | `1` | `flags` | `0` = passthrough, `1` = explicit `(writable_mask: u64, signer_mask: u64)` at bytes `36..52` |
| `36` (or `52`) | `0..=4096` | `cpi_data` | Raw instruction data forwarded verbatim to `target_program` (`target_program != BALLISTA_ID`) |

### `FeeConfigIxHeader` (81 bytes after disc `14` or `15`)

| Offset | Size | Field | Validation |
| ---: | ---: | --- | --- |
| `0` | `1` | `flags` | `flags & !0x01 == 0`; bit `0` (`FEE_UPDATE_FLAG_FREEZE_AUTHORITY`) set **iff** `authority == [0; 32]` |
| `1` | `32` | `authority` | `[u8; 32]` (`new_authority`, rejected if equal to `fee_config` or `BALLISTA_ID`) |
| `33` | `32` | `treasury` | `[u8; 32]` (`new_treasury`, must be `!= [0; 32]`, `!= fee_config`, `!= BALLISTA_ID`) |
| `65` | `8` | `template_fee_lamports_le` | `u64` LE (`<= 100,000,000`) |
| `73` | `8` | `grant_fee_lamports_le` | `u64` LE (`<= 20,000,000`) |

## On-chain accounts {#template-account}

All four Ballista PDA families use disjoint constant prefix seeds, distinct discriminators, and disjoint sizes:

- **`TemplateAccount`:** `["template", creator[32], template_id_le[2], bump]` (`disc = 1`, `>= 129 B`).
- **`PolicyVault`:** `["vault", owner[32], policy_template[32], salt_le[2], vault_bump]`: System-owned, **0 bytes of data**, **0 rent lockup**; holds native SOL, ATAs, Kamino obligations, and Orca positions directly. Ballista rejects any Ballista-owned `vault_pda` (`InvalidVaultAccount`, `6046`).
- **`GrantAccount`:** `["grant", vault_pda[32], grant_id_le[2], grant_bump]` (`disc = 2`, `200..=328 B`, 100% closable).
- **`FeeConfig`:** `["fee_config", bump]` (`disc = 3`, exact `88 B`, read-only on creation paths, permanently non-closable).

### `TemplateAccountHeader` v3 (128 bytes)

```text
┌──────────────────────── template account (PDA) ────────────────────────┐
│ base header (80 B) │ CapabilityManifest (48 B) │ BVM2 payload (<=10KiB) │
└────────────────────────────────────────────────────────────────────────┘
```

| Offset | Size | Field | Constraint |
| ---: | ---: | --- | --- |
| `0` | `1` | `discriminator` | `1` |
| `1` | `1` | `version` | `3` |
| `2` | `1` | `state` | `0` uploading, `1` finalized |
| `3` | `1` | `bump` | Canonical PDA bump |
| `4` | `1` | `flags` | Bit `0` = `TEMPLATE_FLAG_IMMUTABLE`, bits `1..7` = `0` |
| `5` | `1` | `reserved0` | `0` |
| `6` | `2` | `template_id_le` | `u16` LE |
| `8` | `32` | `creator` | Creator pubkey |
| `40` | `4` | `payload_len_le` | `u32` LE (`1..=10,240`) |
| `44` | `4` | `written_len_le` | `u32` LE (`0..=payload_len`) |
| `48` | `32` | `payload_hash` | `SHA-256(payload)` |
| `80` | `48` | `manifest` | `CapabilityManifest` (zeroed while `state == 0`, populated at finalize) |

### `CapabilityManifest` (48 bytes, template header offset `80..128`) {#capability-manifest}

| Rel | Abs | Size | Field | Semantics |
| ---: | ---: | ---: | --- | --- |
| `0` | `80` | `4` | `cap_flags_le` | `u32` LE bitmask (safety bits `0..=12`, effect bits `16..=26`) |
| `4` | `84` | `4` | `worst_case_vm_cu_le` | Static worst-case VM CU (`<= 400,000`) |
| `8` | `88` | `1` | `max_expanded_cpis` | Worst-case dynamic CPIs (`0..=64`) |
| `9` | `89` | `1` | `max_cpi_accounts` | Max accounts in any CPI (`64` if any CPI forwards a group) |
| `10` | `90` | `1` | `max_signer_slots` | Worst-case external `ACCOUNT_SIGNER` slots (`<= 64`) |
| `11` | `91` | `1` | `max_writable_slots` | Worst-case writable/dynamic-writable slots (`<= 64`) |
| `12` | `92` | `1` | `pinned_callee_count` | Distinct address-pinned CPI callee programs (`0` if unpinned or 0 CPIs) |
| `13` | `93` | `1` | `reserved` | `0` |
| `14` | `94` | `2` | `max_cpi_data_len_le` | Max `CpiDescriptor.max_data_len` (`0..=4,096`) |
| `16` | `96` | `32` | `callee_set_hash` | `[0x00;32]` (0 CPIs), `[0xFF;32]` (unpinned callee), or `SHA-256("BVM2_CALLEES" \|\| sorted_unique_callees...)` |

**`cap_flags` bits (`CAP_FLAGS_MASK = 0x07FF_1FFF`):**
- Safety (`0..=12`, `CAP_SAFETY_MASK = 0x0000_1FFF`): `0` `CAP_ALL_PROGRAMS_PINNED`, `1` `CAP_ALL_READS_PINNED`, `2` `CAP_ALL_READS_DISCRIMINATED`, `3` `CAP_NO_SELF_REENTRY`, `4` `CAP_NO_CLOCK_BRANCH`, `5` `CAP_NO_CLOCK`, `6` `CAP_NO_UNSCANNED_GROUPS`, `7` `CAP_NO_SIGNER_DELEGATION`, `8` `CAP_NO_DYNAMIC_WRITABLE`, `9` `CAP_STRICT_READONLY_COMPLETE`, `10` `CAP_ZERO_CPI`, `11` `CAP_IMMUTABLE`, **`12` `CAP_VAULT_ELIGIBLE`** (set iff `(cap_flags & 0x085B) == 0x085B`: `CAP_IMMUTABLE | CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS`).
- Effects (`16..=26`, `CAP_EFFECT_MASK = 0x07FF_0000`): `16` `CAP_FORWARDS_UNSCANNED_GROUP`, `17` `CAP_DELEGATES_SIGNER_TO_CPI`, `18` `CAP_USES_INTROSPECTION`, `19` `CAP_USES_CLOCK`, `20` `CAP_USES_EMIT`, `21` `CAP_USES_RETURN_DATA`, `22` `CAP_HAS_BATCH`, `23` `CAP_HAS_GROUPS`, **`24` `CAP_USES_VAULT_SIGNING`**, **`25` `CAP_USES_GRANT_STATE`**, **`26` `CAP_USES_DUTCH_BOUNTY`**. Reserved bits (`13..=15`, `27..=31`) are `0`.
- **Strict Vault Gate:** Whenever `(cap_flags & CAP_VAULT_FEATURE_MASK) != 0` (`bits 24..=26`), `verify()` rejects any template missing any bit of `CAP_VAULT_ELIGIBLE_REQUIREMENTS` (`0x085B`) with `VaultPolicyNotEligible(missing_mask)` (`6138`).

### `GrantAccountHeader` v1 (200 bytes, 8-byte aligned) + inline `state` {#grant-account}

```text
┌────────────────────────── grant account (PDA) ──────────────────────────┐
│ GrantAccountHeader v1 (200 B, disc=2, ver=1) │ inline state (0..=128 B) │
└─────────────────────────────────────────────────────────────────────────┘
```

| Offset | Size | Field | Type / Invariant |
| ---: | ---: | --- | --- |
| `0` | `1` | `discriminator` | `2` (`GRANT_ACCOUNT_DISCRIMINATOR`) |
| `1` | `1` | `version` | `1` (`GRANT_ACCOUNT_VERSION`) |
| `2` | `1` | `bump` | Canonical `grant_pda` bump |
| `3` | `1` | `vault_bump` | Canonical `vault_pda` bump |
| `4` | `1` | `flags` | `flags & !0x07 == 0`: bit `0` `AUTO_CLOSE_ON_EXHAUST`, bit `1` `PUBLIC_DELEGATE`, bit `2` `REVOKED` |
| `5` | `1` | `state_len` | `0..=128`; `data.len() == 200 + state_len` |
| `6` | `2` | `salt_le` | `u16` LE (vault salt) |
| `8` | `2` | `grant_id_le` | `u16` LE (grant ID under `vault_pda`) |
| `10` | `6` | `reserved0` | `[0; 6]` (aligns all pubkeys and 64-bit fields to 8 bytes) |
| `16` | `32` | `owner` | Single vault & grant owner (EOA, hardware wallet, or Squads Vault PDA) |
| `48` | `32` | `policy_template` | Immutable `CAP_VAULT_ELIGIBLE` template PDA |
| `80` | `32` | `template_payload_hash` | Pinned `SHA-256(payload)` copied at `CreateGrant` |
| `112` | `32` | `delegate` | `[0; 32]` **iff** `PUBLIC_DELEGATE` is set |
| `144` | `32` | `bound_params_hash` | `SHA-256(bound_params)` (`EMPTY_BOUND_PARAMS_HASH` = `e3b0c442...` when empty) |
| `176` | `4` | `max_runs_le` | `u32` LE (`0` = unlimited; `> 0` required when `AUTO_CLOSE_ON_EXHAUST` set) |
| `180` | `4` | `runs_used_le` | `u32` LE (`0` at create, incremented by `1` per `RunAsGrant`; `<= max_runs` when `max_runs > 0`) |
| `184` | `8` | `expiry_ts_le` | `i64` LE (`>= 0`; `0` = no expiry) |
| `192` | `8` | `ready_slot_le` | `u64` LE (`0` = immediately ready) |
| `200` | `state_len` | `state` | `0..=128` B inline mutable policy state (zeroed on close) |

`GrantAccount::parse` / `decodeGrantAccount` enforces all 7 strict invariants: header size & disc/version, valid flags & zero `reserved0`, `state_len <= 128` & exact account length, `expiry_ts >= 0`, `AUTO_CLOSE_ON_EXHAUST => max_runs > 0`, `PUBLIC_DELEGATE <=> delegate == [0; 32]`, and `max_runs > 0 => runs_used <= max_runs`.

### `FeeConfigHeader` v1 (exact 88 bytes, 8-byte aligned) {#fee-config}

```text
┌─────────────────────────── fee config (PDA) ───────────────────────────┐
│ FeeConfigHeader v1 (88 B, disc=3, ver=1, non-closable, read-only runs) │
└────────────────────────────────────────────────────────────────────────┘
```

| Offset | Size | Field | Type / Invariant |
| ---: | ---: | --- | --- |
| `0` | `1` | `discriminator` | `3` (`FEE_CONFIG_ACCOUNT_DISCRIMINATOR`) |
| `1` | `1` | `version` | `1` (`FEE_CONFIG_ACCOUNT_VERSION`) |
| `2` | `1` | `bump` | Canonical `["fee_config"]` bump (`1..=255`) |
| `3` | `1` | `flags` | `0` (`FEE_CONFIG_FLAGS_MASK = 0`) |
| `4` | `4` | `reserved0` | `[0; 4]` |
| `8` | `32` | `authority` | Update authority (EOA or Squads Vault PDA), or `[0; 32]` when permanently frozen |
| `40` | `32` | `treasury` | SOL fee recipient (`!= [0; 32]`, `!= fee_config`, `!= BALLISTA_ID`) |
| `72` | `8` | `template_fee_lamports_le` | `u64` LE (`<= 100,000,000`) |
| `80` | `8` | `grant_fee_lamports_le` | `u64` LE (`<= 20,000,000`) |

`FeeConfigAccount::parse` / `fee_config_header_mut` / `decodeFeeConfigAccount` enforce all 7 strict invariants identically: exact 88-byte length, `disc == 3`, `version == 1`, `flags == 0`, `reserved0 == [0; 4]`, `treasury != [0; 32]`, and both fee values within their hard caps. On creation paths, a canonical `["fee_config"]` PDA owned by System Program with `data_len == 0` resolves to `Uninitialized` (`0` fee); any other owner, non-empty System account, wrong PDA, or corrupt header fails closed with `InvalidFeeConfig` (`6052`).

## `BVM2` payload layout (10 contiguous sections) {#payload}

Every record has 1-byte alignment and zero padding (`zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned}`):

```text
Offset 0                : ProgramHeader       (48 B × 1)
Offset 48               : AccountConstraint[] (16 B × (fixed_account_count + batch_stride))
Offset off_inputs       : InputDescriptor[]   ( 4 B × (fixed_input_count + row_input_count))
Offset off_consts       : ConstU64[]          ( 8 B × const_u64_count)
Offset off_code         : CodeWord[]          ( 4 B × code_word_count)
Offset off_cpis         : CpiDescriptor[]     (12 B × cpi_count)
Offset off_cpi_accounts : CpiAccountRecord[]  ( 2 B × cpi_account_count)
Offset off_segments     : DataSegment[]       ( 6 B × data_segment_count)
Offset off_pubkeys      : PubkeyRecord[]      (32 B × pubkey_count)
Offset off_blob         : blob                ( 1 B × blob_len)
```

### `ProgramHeader` (48 bytes)

| Offset | Size | Field | Constraints |
| ---: | ---: | --- | --- |
| `0` | `4` | `magic` | `*b"BVM2"` |
| `4` | `1` | `version` | `2` |
| `5` | `1` | `flags` | Bit `0` = `PROGRAM_FLAG_EMIT_EVENT`, bits `1..7` = `0` |
| `6` | `1` | `fixed_account_count` | `0..=64` |
| `7` | `1` | `batch_stride` | `0..=16` |
| `8` | `1` | `batch_min_iterations` | `0` if `batch_stride == 0`, else `<= batch_max_iterations` |
| `9` | `1` | `batch_max_iterations` | `0` if `batch_stride == 0`, else `>= 1` and `fixed + stride * max <= 64` |
| `10` | `1` | `fixed_input_count` | `fixed + row <= 32` |
| `11` | `1` | `row_input_count` | `0..=8`; `0` if `batch_stride == 0`; `fixed + row * max <= 256` |
| `12` | `1` | `account_group_count` | `0..=8` |
| `13..17` | `4` | `regs_w64`, `regs_w128`, `regs_pk`, `regs_bytes` | `<= 64`, `<= 32`, `<= 32`, `<= 32` |
| `17..21` | `4` | `carry_limit_w64`, `carry_limit_w128`, `carry_limit_pk`, `carry_limit_bytes` | Each `<= regs_*` (partitions root/carried from loop-local scratch) |
| `21` | `1` | `const_u64_count` | `0..=128` |
| `22` | `1` | `cpi_count` | `0..=64` |
| `23` | `1` | `pubkey_count` | `0..=128` |
| `24` | `2` | `code_word_count_le` | `1..=1,024` |
| `26` | `2` | `cpi_account_count_le` | `u16` LE |
| `28` | `2` | `data_segment_count_le` | `u16` LE |
| `30` | `2` | `blob_len_le` | `u16` LE |
| `32..48` | `16` | `off_inputs_le` .. `off_blob_le` | 8 precomputed `u16` LE section offsets; `off_blob + blob_len == data.len()` |

`ProgramView::parse_finalized(data)` validates monotonic offsets and casts every slice in O(1).

### `AccountConstraint` v2 (16 bytes)

| Offset | Size | Field | Rules |
| ---: | ---: | --- | --- |
| `0` | `1` | `flags` | `SIGNER = 1<<0`, `WRITABLE = 1<<1`, `EXECUTABLE = 1<<2`, `DYNAMIC_WRITABLE = 1<<3`, `STRICT_READONLY = 1<<4`, **`VAULT_SIGNER = 1<<5`** (`ACCOUNT_FLAGS_MASK = 0x3F`). At most one of `{WRITABLE, DYNAMIC_WRITABLE, STRICT_READONLY}`. `VAULT_SIGNER` is fixed-only and mutually exclusive with `SIGNER` and `EXECUTABLE`. |
| `1` | `1` | `address_index` | `< pubkey_count` or `0xFF` (`NO_INDEX`) |
| `2` | `1` | `owner_a_index` | `< pubkey_count` or `0xFF` |
| `3` | `1` | `owner_b_index` | `0xFF`, or (`owner_a != 0xFF && owner_b < pubkey_count && owner_b != owner_a`) |
| `4` | `4` | `min_data_len_le` | `u32` LE |
| `8` | `2` | `disc_offset_le` | `u16` LE (`0` if `disc_len == 0`) |
| `10` | `2` | `disc_blob_offset_le` | `u16` LE (`0` if `disc_len == 0`) |
| `12` | `1` | `disc_len` | `0` or `1..=8` (`disc_blob_offset + disc_len <= blob_len` and `disc_offset + disc_len <= min_data_len`) |
| `13` | `3` | `reserved` | `[0; 3]` |

Account references in instructions and CPIs are 1 byte: `< 0x80` selects fixed slot `ref`; `0x80 | j` selects batch-row slot `j` (inside `FOREACH` only).

### `InputDescriptor` v2 (4 bytes) {#inputs-table-and-cpi-descriptors}

`0: input_type (1..=10)`, `1: reserved (0)`, `2..4: max_len_le` (`1..=1024` for `INPUT_BYTES`, else `0`).

| Code | Constant | Wire width | Bank / `RegType` |
| ---: | --- | ---: | --- |
| `1` | `INPUT_BOOL` | 1 B (`0` or `1`) | `w64` / `Bool` |
| `2` | `INPUT_U8` | 1 B | `w64` / `U64` (zext) |
| `3` | `INPUT_U16` | 2 B | `w64` / `U64` (zext) |
| `4` | `INPUT_U32` | 4 B | `w64` / `U64` (zext) |
| `5` | `INPUT_I32` | 4 B | `w64` / `I64` (sext) |
| `6` | `INPUT_U64` | 8 B | `w64` / `U64` |
| `7` | `INPUT_I64` | 8 B | `w64` / `I64` |
| `8` | `INPUT_U128` | 16 B | `w128` / `U128` |
| `9` | `INPUT_PUBKEY` | 32 B | `pks` / `Pubkey` |
| `10` | `INPUT_BYTES` | `2 + len` B (`u16` LE len) | `slices` / `Bytes(max_len)` |

### `ConstU64`, `CpiDescriptor`, `CpiAccountRecord`, `DataSegment`, `PubkeyRecord`

- **`ConstU64` (8 B):** `u64` LE constant pool entry. Every entry must be referenced.
- **`CpiDescriptor` (12 B):** `0: program_account`, `1: account_group (0xFF or < group_count)`, `2..4: account_start_le`, `4: account_len (<= 64)`, `5: segment_len`, `6..8: segment_start_le`, `8..10: max_data_len_le (<= 4096)`, `10..12: reserved ([0;2])`. Every entry must be invoked.
- **`CpiAccountRecord` (2 B):** `0: account`, `1: flags` (`CPI_ACCOUNT_FLAGS_MASK = 0x2B`: subset of `SIGNER | WRITABLE | DYNAMIC_WRITABLE | VAULT_SIGNER`; never both `WRITABLE` and `DYNAMIC_WRITABLE`, never both `SIGNER` and `VAULT_SIGNER`; `VAULT_SIGNER` valid only on `OP_INVOKE_VAULT_SIGNED`). Every entry must be covered by a `CpiDescriptor`.
- **`DataSegment` (6 B):** `0: kind`, `1: register (0xFF for literal)`, `2..4: offset_le`, `4..6: len_le`. Kinds: `0=LITERAL`, `1=U8`, `2=U16`, `3=U32`, `4=I32`, `5=U64`, `6=I64`, `7=U128`, `8=I128`, `9=PUBKEY`, `10=BOOL`, `11=BYTES`. Every entry must be referenced.
- **`PubkeyRecord` (32 B):** Raw 32-byte key. Every entry must be referenced by an `AccountConstraint` or `OP_CONST(PUBKEY)`.

## Compact 4-byte variable-word ISA (`1..=42`) {#opcodes}

Code is an array of 4-byte LE `u32` words (`1..=1,024` words). `pc` is the **word index** of word 0 (`w0`). Every instruction is **1, 2, or 3 words** (4, 8, or 12 bytes), decoded via pure `match` in `common/src/kernel.rs` (zero global lookup tables).

- **Byte framing (`B4`):** `w0 = [op, f1, f2, f3]`.
- **Register-3 framing (`R3`):** `op: u8 (0..8) | dst: u6 (8..14) | a: u6 (14..20) | b: u6 (20..26) | sub: u6 (26..32)`.
- **`ALU_FLAG_IMM_RHS = 0x20`:** When set on `ALU_64`, `ALU_128`, `CMP_64`, or `CMP_128`, the instruction is 2 words, `b == 0`, and `w1: u32` holds the RHS immediate (zero-extended for unsigned, sign-extended from `i32` for signed).
- **Canonical rule:** Every unused byte/bit must be `0`, except documented optional indices which must be `0xFF`.

Unified `ReadKind` (`0..=10`): `0=BOOL`, `1=U8`, `2=U16`, `3=U32`, `4=I32`, `5=U64`, `6=I64`, `7=U128`, `8=I128`, `9=PUBKEY`, `10=BYTES`.
Bank tags: `0=w64`, `1=w128`, `2=pk`, `3=bytes`.

| Op | Name | Words | Format | Fields & semantics |
| ---: | --- | ---: | --- | --- |
| `1` | `OP_LOAD_INPUT` | `1` | `B4` | `[1, dst, input_ref, 0]`. `0x80` bit = row input (`FOREACH` only). |
| `2` | `OP_CONST` | `1`/`2` | `B4` | `[2, kind, dst, arg]`: `0=BOOL` (`1W`), `1=U64`/`2=I64` (`1W`, `consts_u64[arg]`), `3=PUBKEY` (`1W`, `pubkeys[arg]`), `4=U128`/`5=I128`/`6=BYTES` (`2W`, `w1=[off:u16, len:u16]`). |
| `3` | `OP_MOVE` | `1` | `B4` | `[3, bank, dst, src]`. Copies `src -> dst` in `bank (0..=3)`. |
| `4` | `OP_ALU_64` | `1`/`2` | `R3` | `sub & 0x1F (0..=25)`: `0..6` `ADD..MAX_U64`, `7..11` `SHL/SHR/AND/OR/XOR_U64`, `12..18` `ADD..MAX_I64`, `19..21` `BOOL_AND/OR/NOT`, `22..23` `CAST_U64_I64/I64_U64`, `24..25` `NEG_I64/ABS_I64`. |
| `5` | `OP_ALU_128` | `1`/`2` | `R3` | `sub & 0x1F (0..=30)`: `0..11` unsigned 128-bit ops, `12..18` signed `i128` ops, `19..28` checked casts between `w64`/`w128`, `29..30` `NEG_I128/ABS_I128`. |
| `6` | `OP_MUL_DIV` | `2` | `B4` | `w0=[6, flags, dst, a]`, `w1=[b, c, 0, 0]`. Bit `0`=`ROUND_UP`, bit `1`=`IS_U128`. Exact `(a*b)/c` via native `mul64`. |
| `7` | `OP_POW10` | `1` | `B4` | `[7, flags, dst, exp_w64]`. `flags=0`: `u128` (`exp <= 38`); `flags=1`: `u64` (`exp <= 19`). |
| `8` | `OP_SIGNED_DELTA` | `1` | `R3` | `(dst, after, before, mode)`: `0=U64_TO_I64`, `1=U64_TO_I128`, `2=I64_TO_I128`, `3=U128_TO_I128`. Computes `after - before`. |
| `9` | `OP_CMP_64` | `1`/`2` | `R3` | Writes `bool` to `w64[dst]`. `sub` bits `0..2`=`cc (0..5: EQ..GTE)`, bit `3`=`SIGNED`, bit `4`=`BOOL`, bit `5`=`IMM_RHS`. |
| `10` | `OP_CMP_128` | `1`/`2` | `R3` | Writes `bool` to `w64[dst]`. Compares `w128` (`sub` bit `3`=`SIGNED`, bit `5`=`IMM_RHS`). |
| `11` | `OP_EQ_FIXED` | `1` | `R3` | Writes `bool` to `w64[dst]`. `sub` bit `0`: `0=pk, 1=bytes`; bit `1`: `0=EQ, 1=NE`. |
| `12` | `OP_SELECT` | `2` | `B4` | `w0=[12, bank, dst, cond_w64]`, `w1=[if_true, if_false, 0, 0]`. |
| `13` | `OP_REQUIRE` | `1` | `B4` | `[13, cond_w64, 0, 0]`. Fails with `RequirementFailed(pc)` if `0`. |
| `14` | `OP_IF` | `1` | `B4` | `[14, cond_w64, skip_lo, skip_hi]`, `skip >= 3`, depth `<= 4`. If `0`, `pc += skip`; target `pc + skip - 1` is matching `OP_ELSE` or `OP_ENDIF`. |
| `15` | `OP_ELSE` | `1` | `B4` | `[15, 0, skip_lo, skip_hi]`, `skip >= 3`. Unconditionally `pc += skip`; target `pc + skip - 1` is `OP_ENDIF`. |
| `16` | `OP_ENDIF` | `1` | `B4` | `[16, 0, 0, 0]`. Joins branch register environments statically (including `grant_state_clock_tainted`); runtime no-op. |
| `17` | `OP_FOREACH` | `1` | `B4` | `[17, 0, body_lo, body_hi]` (`body_words >= 1`). Non-nested, total loops `<= 8`. |
| `18` | `OP_REPEAT` | `2` | `B4` | `w0=[18, count_w64, max_passes, 0]`, `w1=[body_lo, body_hi, 0, 0]` (`max_passes 1..=255`). |
| `19` | `OP_BREAK_IF` | `1` | `B4` | `[19, cond_w64, 0, 0]`. Inside loop only; jumps to `loop.body_end` if non-zero. |
| `20` | `OP_ACCOUNT_META` | `1` | `B4` | `[20, sub, dst, arg]`: `0=KEY`, `1=OWNER`, `2=LAMPORTS`, `3=DATA_LEN`, `4=IS_EMPTY`, `5=IS_WRITABLE`, `6=LOOP_INDEX`, `7=GROUP_LEN`; **`8..=14` (`arg = 0`, `RunAsGrant` only)**: `8=GRANT_OWNER(pk)`, `9=GRANT_DELEGATE(pk)`, `10=GRANT_CALLER(pk)`, `11=GRANT_READY_SLOT(u64)`, `12=GRANT_EXPIRY_TS(i64)`, `13=GRANT_RUNS_USED(u64, pre-increment)`, `14=GRANT_MAX_RUNS(u64)`. |
| `21` | `OP_READ_ACCOUNT` | `2` | `B4` | `w0=[21, sub_flags, dst, acct_ref]`, `w1=[off:u16, len:u16]`. `kind=0..=10`, bit `7`=`DYN_OFFSET`, bit `6`=`DYN_LEN` (`BYTES` only). Static `off + width/len <= min_data_len`; `BYTES` requires `STRICT_READONLY` (or zero-CPI non-writable). |
| `22` | `OP_REVALIDATE_ACCOUNT` | `1` | `B4` | `[22, acct_ref, 0, 0]`. Re-runs `validate_account` mid-run. |
| `23` | `OP_READ_BYTES` | `2` | `B4` | `w0=[23, sub_flags, dst, src_bytes]`, `w1=[off:u16, 0, 0]`. Scalar `kind 0..=9`; OOB → `BytesOutOfRange(pc)`. |
| `24` | `OP_SLICE_BYTES` | `2` | `B4` | `w0=[24, flags, dst_bytes, src_bytes]`, `w1=[off:u16, len:u16]`. Bit `0`=`DYN_OFFSET`, bit `1`=`DYN_LEN`. Zero-copy slice. |
| `25` | `OP_BYTES_LEN` | `1` | `B4` | `[25, dst_w64, src_bytes, 0]`. Writes slice length as `u64`. |
| `26` | `OP_CAPTURE_RETURN_DATA` | `1` | `B4` | `[26, dst_bytes, expected_prog_or_ff, 0]`. Calls `sol_get_return_data` (`<= 1,024 B`), checks `last_invoked` or pinned executable program, stores exact slice in `scratch.return_bufs`. |
| `27` | `OP_SHA256` | `2` | `B4` | `w0=[27, dst_pk, seg_len, 0]`, `w1=[seg_start:u16, 0, 0]`. `1 <= seg_len <= 32`, max `1,024` encoded bytes. |
| `28` | `OP_VERIFY_MERKLE` | `2` | `B4` | `w0=[28, flags, dst_w64, leaf_pk]`, `w1=[root_pk, proof_bytes, 0, 0]`. Bit `0`: `0=SORTED_PAIR` (`N×32B`, `N<=32`), `1=POSITIONAL` (`N×33B`, `N<=31`). |
| `29` | `OP_DERIVE_PDA` | `2` | `B4` | `w0=[29, 0, dst_pk, prog_acct]`, `w1=[seg_start:u16, seg_len:u8, 0]`. Canonical bump search `255..=1` (~300 CU/bump). |
| `30` | `OP_CREATE_PDA` | `2` | `B4` | `w0=[30, 0, dst_pk, prog_acct]`, `w1=[seg_start:u16, seg_len:u8, bump_w64]`. Single derivation (~300 CU). |
| `31` | `OP_CLOCK` | `1` | `B4` | `[31, sub, dst_w64, 0]`: `0=SLOT(u64)`, `1=UNIX_TIMESTAMP(i64)`, `2=EPOCH(u64)`. Marks `clock_tainted`. |
| `32` | `OP_IX_META` | `2` | `B4` | `w0=[32, sub, dst, sysvar_acct]`, `w1=[ix_reg, pos_reg, 0, 0]`: `0=COUNT`, `1=CURRENT_IDX`, `2=PROGRAM`, `3=ACCT_COUNT`, `4=ACCT_KEY`, `5=ACCT_FLAGS`, `6=DATA_LEN`. |
| `33` | `OP_IX_READ` | `2` | `B4` | `w0=[33, sub_flags, dst, sysvar_acct]`, `w1=[ix_reg, off_reg, len:u16]`. `kind 0..=10`, bit `6`=`DYN_LEN`. |
| `34` | `OP_INVOKE` | `1` | `B4` | `[34, cpi_idx, cond_w64_or_ff, 0]`. Checks template/`grant_pda`/`STRICT_READONLY` writable aliases, dispatches via tiered `invoke_bounded::<8/16/32/64>` with `&[]`. |
| `35` | `OP_GUARD_SIGNER_GROUP` | `3` | `B4` | `w0=[35, flags, group_idx, signer_acct]`, `w1=allowed_lo:u32`, `w2=allowed_hi:u32`. Bit `0`=`REQUIRE_SORTED_UNIQUE`, bit `1`=`ALLOW_SIGNER_WRITABLE`. Accepts both `ACCOUNT_SIGNER` and `ACCOUNT_VAULT_SIGNER`. |
| `36` | `OP_EMIT` | `2` | `B4` | `w0=[36, 0, seg_len, 0]`, `w1=[seg_start:u16, 0, 0]`. Logs 2-slice `sol_log_data(&[origin, bytes])`. |
| `37` | `OP_SET_RETURN_DATA` | `2` | `B4` | `w0=[37, 0, seg_len, 0]`, `w1=[seg_start:u16, 0, 0]`. Outside loops, at most once per path, no later `INVOKE` or `INVOKE_VAULT_SIGNED`. |
| `38` | `OP_INVOKE_VAULT_SIGNED` | `1` | `B4` | `[38, cpi_idx, cond_w64_or_ff, 0]`. Static WC-CU `1,800`. `RunAsGrant` only (`GrantRequired`); CPI must have >= 1 `ACCOUNT_VAULT_SIGNER` record; checks `authorize_vault_cpi`; signs strictly with active `PolicyVault` seeds. |
| `39` | `OP_READ_BOUND_PARAM` | `2` | `B4` | `w0=[39, sub_flags, dst, 0]`, `w1=[off:u16, len:u16]`. Static WC-CU `60`. `kind 0..=10`, bit `7`=`DYN_OFFSET`, bit `6`=`DYN_LEN` (`BYTES` only, `<= 1,024 B`). `RunAsGrant` only; OOB → `BoundParamsOutOfRange(pc)`. |
| `40` | `OP_READ_GRANT_STATE` | `2` | `B4` | `w0=[40, kind, dst, 0]`, `w1=[off:u16, 0, 0]`. Static WC-CU `60`. `kind 0..=9` (no `BYTES`); static `off + width <= 128`; inherits `env.grant_state_clock_tainted`. `RunAsGrant` only; OOB → `GrantStateOutOfBounds(pc)`. |
| `41` | `OP_WRITE_GRANT_STATE` | `2` | `B4` | `w0=[41, kind, src, 0]`, `w1=[off:u16, 0, 0]`. Static WC-CU `70`. `kind 0..=9`; static `off + width <= 128`; propagates `src.tainted` to `env.grant_state_clock_tainted`. `RunAsGrant` only; flushes before post-conditions. |
| `42` | `OP_DUTCH_BOUNTY` | `2` | `B4` | `w0=[42, flags, dst_w64, min_w64]`, `w1=[max_w64, dur_w64, ready_w64, 0]`. Static WC-CU `260`. `flags=0`: uses `grant.ready_slot` (`w1_2=0`, `RunAsGrant` only); `flags=1` (`DUTCH_FLAG_EXPLICIT_READY_SLOT`): `w1_2` register. Overflow-free native `mul64+divlu`; `min > max` → `InvalidDutchBounty(pc)`; `dur == 0` → `max`; `slot <= ready` → `min`; `slot - ready >= dur` → `max`; marks `dst` `clock_tainted`. |

## Run data & caller-attached post-condition trailer {#run-data}

```text
run_inputs (<= 1,024 B): group_lengths[u8; group_count] | fixed_inputs | row_inputs × iterations
trailer    (<=   512 B, iff RUN_FLAG_HAS_TRAILER): count:u8 (1..=16) | PostCondition[count]
```

Runtime accounts follow the order: fixed accounts, batch rows, then account-group members in declaration order (starting after the 1 prefix account on `Run`/`RunChecked`, 0 prefix accounts on `RunInline`, or 4 prefix accounts, or 5 when `AUTO_CLOSE_ON_EXHAUST` is set, on `RunAsGrant`). `PostCondition` records (`acct_idx` indexes `runtime_accounts`):

| Kind | Constant | Layout after 1-byte kind | Size |
| ---: | --- | --- | ---: |
| `1` | `PC_SOL_MIN_DELTA` | `acct_idx: u8 \| min_delta: i64` | 10 B |
| `2` | `PC_SOL_MAX_DEBIT` | `acct_idx: u8 \| max_debit: u64` | 10 B |
| `3` | `PC_TOKEN_MIN_DELTA` | `acct_idx: u8 \| min_delta: i64` | 10 B |
| `4` | `PC_TOKEN_MAX_DEBIT` | `acct_idx: u8 \| max_debit: u64` | 10 B |
| `5` | `PC_TOKEN_AUTHORITY_UNCHANGED` | `acct_idx: u8` | 2 B |
| `6` | `PC_ACCOUNT_OWNER_IS` | `acct_idx: u8 \| expected_owner: [u8; 32]` | 34 B |
| `7` | `PC_ACCOUNT_DATA_EQ` | `acct_idx: u8 \| offset: u16 \| len: u8 (1..=64) \| expected[len]` | `5 + len` B |

## Run event (`BEV2`, 48 bytes) & 2-slice `OP_EMIT` {#run-event}

When `PROGRAM_FLAG_EMIT_EVENT` is set, a successful run logs a 1-slice 48-byte `sol_log_data` record:

```text
"BEV2" (4B) | version=2 (1B) | origin (1B: 0=stored, 1=inline, 2=grant) | iterations (1B) | expanded (1B) | executed (u64 LE, 8B) | origin_id ([u8; 32])
```

`origin_id` holds `template.address()` when `origin == 0`, `[0u8; 32]` when `origin == 1`, and **`grant_pda.address()` when `origin == 2`** (`RUN_EVENT_ORIGIN_GRANT`).

Each `OP_EMIT` logs a **2-slice** `sol_log_data(&[origin, bytes])`: slice 0 is `template.address()` (32 B) on `Run`/`RunChecked`, ASCII `"INLINE"` (6 B) on `RunInline`, or **`template.address()[32] || grant_pda.address()[32]` (64 B, `GRANT_EMIT_ORIGIN_LEN`)** on `RunAsGrant`; slice 1 is the emitted payload (starting with `>= 4` literal bytes outside `"BEV"`).

## Deterministic disassembler format {#disassembler}

`common/src/template/disassemble.rs`, `clients/js/src/disassemble.ts`, and `studio/src/bvm2/disassemble.ts` emit byte-identical UTF-8 with `\n` endings:

1. Header comment: `; BVM2 v2 flags=0xXX banks(w64=N/carry=C, w128=N/carry=C, pk=N/carry=C, bytes=N/carry=C) batch(stride=S, min=A, max=B) groups=G`
2. Optional manifest comment: `; MANIFEST caps=0xXXXXXXXX wc_cu=N max_cpis=N max_cpi_accts=N callees=K hash=<64-hex>`
3. All six section headers: `ACCOUNTS:` (`aN`/`rN`, pipe-separated flags in exact order `S|VS|W|DW|SRO|X`, or `-` when `0`), `INPUTS:` (`iN`/`riN`), `CONSTS:` (`cN = 0x...`), `PUBKEYS:` (`pkN = <base58>`), `CODE:` (`  {pc:04}: {indent}{MNEMONIC}` using `wN`/`qN`/`kN`/`bN`, including `GRANT_{OWNER,DELEGATE,CALLER,READY_SLOT,EXPIRY_TS,RUNS_USED,MAX_RUNS}`, `INVOKE_VAULT_SIGNED`, `READ_BOUND_PARAM_*`, `READ_GRANT_STATE_*`, `WRITE_GRANT_STATE_*`, and `DUTCH_BOUNTY`), and `CPIS:` (`cpiN: prog=... group=... max_data=... accounts=[...] segments=[...]`).

## Zero-copy architecture

`ProgramView::parse_finalized` slices directly into template account memory with zero copies. `InputReader` streams inputs in place using compact `u16` offsets. `Scratch` allocates zero CPI buffers when `cpis.is_empty()`, sizes CPI buffers to exact `max_cpi_accounts` and `max_cpi_data_len` otherwise, allocates `output` and `return_bufs` lazily, and needs no loop snapshot buffer. Vault and grant opcodes (`38..=42`, `META_GRANT_*`) run in an isolated `#[cold] #[inline(never)]` handler so non-grant runs pay zero stack or register-spill penalty.
