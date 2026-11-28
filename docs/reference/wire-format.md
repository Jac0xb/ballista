# Wire format

Binary specification of Ballista `BVM2` (bytecode version 2) + Lighthouse v2: instruction layouts (`0..=8`), `TemplateAccountHeader` v3 (128 bytes) + `CapabilityManifest` (48 bytes), the 10-section `BVM2` payload, the 37-opcode compact 4-byte ISA, caller-attached post-condition trailers, `BEV2` run events, and deterministic disassembly.

`common/src/instruction.rs`, `common/src/template/{account,wire,trailer,disassemble}.rs`, and `common/src/kernel.rs` are the Rust sources of truth. All multi-byte integers are **little-endian**.

## Instructions (`0..=8`) {#instructions}

| Disc | Constant | Accounts | Wire data after 1-byte discriminator |
| ---: | --- | --- | --- |
| `0` | `IX_CREATE_TEMPLATE` | `[creator(s,w), template(w), system(ro,exec)]` | `template_id: u16 \| flags: u8 \| payload_hash: [u8;32] \| payload: [u8; 1..=10240]` |
| `1` | `IX_BEGIN_TEMPLATE` | `[creator(s,w), template(w), system(ro,exec)]` | `template_id: u16 \| flags: u8 \| payload_len: u32 \| payload_hash: [u8;32]` (39 B exact) |
| `2` | `IX_WRITE_TEMPLATE_CHUNK` | `[creator(s,w), template(w)]` | `offset: u32 \| bytes: [u8; 1..=10240]` |
| `3` | `IX_FINALIZE_TEMPLATE` | `[creator(s,w), template(w)]` | empty |
| `4` | `IX_CANCEL_TEMPLATE` | `[creator(s,w), template(w)]` | empty (`state == UPLOADING` only; refunds rent) |
| `5` | `IX_CLOSE_TEMPLATE` | `[creator(s,w), template(w)]` | empty (`state == FINALIZED` & non-immutable only; refunds rent) |
| `6` | `IX_RUN` | `[template(ro), ...runtime_accounts]` (`1..=64`) | `run_flags: u8 \| run_data[0..=1536]` (`run_inputs \| [trailer]`) |
| `7` | `IX_RUN_CHECKED` | `[template(ro), ...runtime_accounts]` (`1..=64`) | `run_flags: u8 \| expected_payload_hash: [u8;32] \| required_cap_flags: u32 \| run_data[0..=1536]` |
| `8` | `IX_RUN_INLINE` | `[...runtime_accounts]` (`0..=64`, no template account) | `run_flags: u8 \| program_len: u16 \| program_bytes[1..=4096] \| run_data[0..=1536]` |

Flag masks (any unknown non-zero bit fails with `InvalidInstructionData`, `6000`):
- **Creation flags (`CreateTemplate`, `BeginTemplate`):** bit `0` = `TEMPLATE_FLAG_IMMUTABLE` (`0x01`).
- **Run flags (`Run`, `RunChecked`, `RunInline`):** bit `0` = `RUN_FLAG_HAS_TRAILER` (`0x01`). When clear, `run_data.len() <= 1,024` and `InputReader` must consume every byte. When set, `run_data.len() <= 1,536`, `InputReader` consumes `<= 1,024` bytes, and `run_data[consumed..]` (`1..=512` bytes) parses as a complete `PostConditionTrailer`.

## Template account v3 (128-byte header) {#template-account}

A stored template lives at PDA `["template", creator[32], template_id_le[2]]` and holds a **128-byte `TemplateAccountHeader` v3** (80-byte base header + 48-byte `CapabilityManifest`), followed immediately by `payload`:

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

### `CapabilityManifest` (48 bytes, header offset `80..128`) {#capability-manifest}

| Rel | Abs | Size | Field | Semantics |
| ---: | ---: | ---: | --- | --- |
| `0` | `80` | `4` | `cap_flags_le` | `u32` LE bitmask (safety bits `0..=11`, effect bits `16..=23`) |
| `4` | `84` | `4` | `worst_case_vm_cu_le` | Static worst-case VM CU (`<= 400,000`) |
| `8` | `88` | `1` | `max_expanded_cpis` | Worst-case dynamic CPIs (`0..=64`) |
| `9` | `89` | `1` | `max_cpi_accounts` | Max accounts in any CPI (`64` if any CPI forwards a group) |
| `10` | `90` | `1` | `max_signer_slots` | Worst-case runtime signer slots (`<= 64`) |
| `11` | `91` | `1` | `max_writable_slots` | Worst-case writable/dynamic-writable slots (`<= 64`) |
| `12` | `92` | `1` | `pinned_callee_count` | Distinct address-pinned CPI callee programs (`0` if unpinned or 0 CPIs) |
| `13` | `93` | `1` | `reserved` | `0` |
| `14` | `94` | `2` | `max_cpi_data_len_le` | Max `CpiDescriptor.max_data_len` (`0..=4,096`) |
| `16` | `96` | `32` | `callee_set_hash` | `[0x00;32]` (0 CPIs), `[0xFF;32]` (unpinned callee), or `SHA-256("BVM2_CALLEES" \|\| sorted_unique_callees...)` |

**`cap_flags` bits:**
- Safety (`0..=11`): `0` `CAP_ALL_PROGRAMS_PINNED`, `1` `CAP_ALL_READS_PINNED`, `2` `CAP_ALL_READS_DISCRIMINATED`, `3` `CAP_NO_SELF_REENTRY`, `4` `CAP_NO_CLOCK_BRANCH`, `5` `CAP_NO_CLOCK`, `6` `CAP_NO_UNSCANNED_GROUPS`, `7` `CAP_NO_SIGNER_DELEGATION`, `8` `CAP_NO_DYNAMIC_WRITABLE`, `9` `CAP_STRICT_READONLY_COMPLETE`, `10` `CAP_ZERO_CPI`, `11` `CAP_IMMUTABLE`.
- Effects (`16..=23`): `16` `CAP_FORWARDS_UNSCANNED_GROUP`, `17` `CAP_DELEGATES_SIGNER_TO_CPI`, `18` `CAP_USES_INTROSPECTION`, `19` `CAP_USES_CLOCK`, `20` `CAP_USES_EMIT`, `21` `CAP_USES_RETURN_DATA`, `22` `CAP_HAS_BATCH`, `23` `CAP_HAS_GROUPS`. Reserved bits (`12..=15`, `24..=31`) are `0`.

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
| `0` | `1` | `flags` | `SIGNER = 1<<0`, `WRITABLE = 1<<1`, `EXECUTABLE = 1<<2`, `DYNAMIC_WRITABLE = 1<<3`, `STRICT_READONLY = 1<<4` (at most one of `{WRITABLE, DYNAMIC_WRITABLE, STRICT_READONLY}`) |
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
- **`CpiAccountRecord` (2 B):** `0: account`, `1: flags` (subset of `SIGNER | WRITABLE | DYNAMIC_WRITABLE`, never both `WRITABLE` and `DYNAMIC_WRITABLE`). Every entry must be covered by a `CpiDescriptor`.
- **`DataSegment` (6 B):** `0: kind`, `1: register (0xFF for literal)`, `2..4: offset_le`, `4..6: len_le`. Kinds: `0=LITERAL`, `1=U8`, `2=U16`, `3=U32`, `4=I32`, `5=U64`, `6=I64`, `7=U128`, `8=I128`, `9=PUBKEY`, `10=BOOL`, `11=BYTES`. Every entry must be referenced.
- **`PubkeyRecord` (32 B):** Raw 32-byte key. Every entry must be referenced by an `AccountConstraint` or `OP_CONST(PUBKEY)`.

## Compact 4-byte variable-word ISA (`1..=37`) {#opcodes}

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
| `6` | `OP_MUL_DIV` | `2` | `B4` | `w0=[6, flags, dst, a]`, `w1=[b, c, 0, 0]`. Bit `0`=`ROUND_UP`, bit `1`=`IS_U128`. Exact `(a*b)/c` via native `mul64` (zero `__multi3`). |
| `7` | `OP_POW10` | `1` | `B4` | `[7, flags, dst, exp_w64]`. `flags=0`: `u128` (`exp <= 38`); `flags=1`: `u64` (`exp <= 19`). |
| `8` | `OP_SIGNED_DELTA` | `1` | `R3` | `(dst, after, before, mode)`: `0=U64_TO_I64`, `1=U64_TO_I128`, `2=I64_TO_I128`, `3=U128_TO_I128`. Computes `after - before`. |
| `9` | `OP_CMP_64` | `1`/`2` | `R3` | Writes `bool` to `w64[dst]`. `sub` bits `0..2`=`cc (0..5: EQ..GTE)`, bit `3`=`SIGNED`, bit `4`=`BOOL`, bit `5`=`IMM_RHS`. |
| `10` | `OP_CMP_128` | `1`/`2` | `R3` | Writes `bool` to `w64[dst]`. Compares `w128` (`sub` bit `3`=`SIGNED`, bit `5`=`IMM_RHS`). |
| `11` | `OP_EQ_FIXED` | `1` | `R3` | Writes `bool` to `w64[dst]`. `sub` bit `0`: `0=pk, 1=bytes`; bit `1`: `0=EQ, 1=NE`. |
| `12` | `OP_SELECT` | `2` | `B4` | `w0=[12, bank, dst, cond_w64]`, `w1=[if_true, if_false, 0, 0]`. |
| `13` | `OP_REQUIRE` | `1` | `B4` | `[13, cond_w64, 0, 0]`. Fails with `RequirementFailed(pc)` if `0`. |
| `14` | `OP_IF` | `1` | `B4` | `[14, cond_w64, skip_lo, skip_hi]`, `skip >= 3`, depth `<= 4`. If `0`, `pc += skip`; target `pc + skip - 1` is matching `OP_ELSE` or `OP_ENDIF`. |
| `15` | `OP_ELSE` | `1` | `B4` | `[15, 0, skip_lo, skip_hi]`, `skip >= 3`. Unconditionally `pc += skip`; target `pc + skip - 1` is `OP_ENDIF`. |
| `16` | `OP_ENDIF` | `1` | `B4` | `[16, 0, 0, 0]`. Joins branch register environments statically; runtime no-op. |
| `17` | `OP_FOREACH` | `1` | `B4` | `[17, 0, body_lo, body_hi]` (`body_words >= 1`). Non-nested, total loops `<= 8`. |
| `18` | `OP_REPEAT` | `2` | `B4` | `w0=[18, count_w64, max_passes, 0]`, `w1=[body_lo, body_hi, 0, 0]` (`max_passes 1..=255`). |
| `19` | `OP_BREAK_IF` | `1` | `B4` | `[19, cond_w64, 0, 0]`. Inside loop only; jumps to `loop.body_end` if non-zero. |
| `20` | `OP_ACCOUNT_META` | `1` | `B4` | `[20, sub, dst, arg]`: `0=KEY`, `1=OWNER`, `2=LAMPORTS`, `3=DATA_LEN`, `4=IS_EMPTY`, `5=IS_WRITABLE`, `6=LOOP_INDEX`, `7=GROUP_LEN`. |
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
| `34` | `OP_INVOKE` | `1` | `B4` | `[34, cpi_idx, cond_w64_or_ff, 0]`. Checks template/`STRICT_READONLY` writable aliases, dispatches via tiered `invoke_bounded::<8/16/32/64>` with `&[]`. |
| `35` | `OP_GUARD_SIGNER_GROUP` | `3` | `B4` | `w0=[35, flags, group_idx, signer_acct]`, `w1=allowed_lo:u32`, `w2=allowed_hi:u32`. Bit `0`=`REQUIRE_SORTED_UNIQUE`, bit `1`=`ALLOW_SIGNER_WRITABLE`. |
| `36` | `OP_EMIT` | `2` | `B4` | `w0=[36, 0, seg_len, 0]`, `w1=[seg_start:u16, 0, 0]`. Logs 2-slice `sol_log_data(&[origin, bytes])`. |
| `37` | `OP_SET_RETURN_DATA` | `2` | `B4` | `w0=[37, 0, seg_len, 0]`, `w1=[seg_start:u16, 0, 0]`. Outside loops, at most once per path, no later `INVOKE`. |

## Run data & caller-attached post-condition trailer {#run-data}

```text
run_inputs (<= 1,024 B): group_lengths[u8; group_count] | fixed_inputs | row_inputs × iterations
trailer    (<=   512 B, iff RUN_FLAG_HAS_TRAILER): count:u8 (1..=16) | PostCondition[count]
```

Runtime accounts follow the order: fixed accounts, batch rows, then account-group members in declaration order. `PostCondition` records (`acct_idx` indexes `runtime_accounts` `0..runtime_accounts.len()`):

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
"BEV2" (4B) | version=2 (1B) | origin (1B: 0=stored, 1=inline) | iterations (1B) | expanded (1B) | executed (u64 LE, 8B) | origin_id ([u8; 32])
```

`origin_id` holds `template.address()` when `origin == 0` and `[0u8; 32]` when `origin == 1`.

Each `OP_EMIT` logs a **2-slice** `sol_log_data(&[origin, bytes])`: slice 0 is `template.address()` (32 bytes) on `Run`/`RunChecked` or ASCII `"INLINE"` (6 bytes) on `RunInline`, and slice 1 is the emitted payload (starting with `>= 4` literal bytes outside `"BEV"`).

## Deterministic disassembler format {#disassembler}

`common/src/template/disassemble.rs` (`disassemble`) and `clients/js/src/disassemble.ts` (`disassembleTemplate`) emit byte-identical UTF-8 with `\n` endings:

1. Header comment: `; BVM2 v2 flags=0xXX banks(w64=N/carry=C, w128=N/carry=C, pk=N/carry=C, bytes=N/carry=C) batch(stride=S, min=A, max=B) groups=G`
2. Optional manifest comment: `; MANIFEST caps=0xXXXXXXXX wc_cu=N max_cpis=N max_cpi_accts=N callees=K hash=<64-hex>`
3. Always all six section headers: `ACCOUNTS:` (`aN`/`rN`, pipe-separated flags `S|W|DW|SRO|X`), `INPUTS:` (`iN`/`riN`), `CONSTS:` (`cN = 0x...`), `PUBKEYS:` (`pkN = <base58>`), `CODE:` (`  {pc:04}: {indent}{MNEMONIC}` using `wN`/`qN`/`kN`/`bN`), and `CPIS:` (`cpiN: prog=... group=... max_data=... accounts=[...] segments=[...]`).

## Zero-copy architecture

`ProgramView::parse_finalized` slices directly into template account memory with zero copies. `InputReader` streams inputs in place using compact `u16` offsets. `Scratch` allocates zero CPI buffers when `cpis.is_empty()`, sizes CPI buffers to exact `max_cpi_accounts` and `max_cpi_data_len` otherwise, allocates `output` and `return_bufs` lazily, and needs **no loop snapshot buffer**.
