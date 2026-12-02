# Kani Formal Verification (`BVM2`)

> **Status (`BVM2` Phase 4 — PolicyVaults, Grants, Dutch Bounties, Protocol Creation Fees, Lighthouse v2, BVM2 Reference Semantics, Static Verifier Soundness, Guard & Unsafe Contracts):**
> - **Host CBMC verification (`Kani 0.68.0` / `CBMC 6.11.0`):** **52 / 52 harnesses `VERIFICATION:- SUCCESSFUL`** (`58,039` checks, **`0` failures**, **`0` timeouts**, `9m 11s` total wall time at `-j 8` on Apple Silicon).
> - **Local offline host mirrors:** **29 / 29** deterministic mutant-killer + randomized/exhaustive property mirrors pass under `RUSTFLAGS="-D warnings" cargo test --offline --manifest-path kani/Cargo.toml` (`0` errors, `0` warnings).
> - **Formal-spec mutation audit:** `scripts/critic/spec_mutants.py --dirty` killed **38 / 38** security mutants (`0` survived, `0` patch misses).
> - **CI automation:** `.github/workflows/kani.yml` runs `offline-mirrors` plus a 4-shard pinned Kani `0.68.0` `cbmc-proofs` matrix covering all 52 harnesses on every PR touching `common/`, `programs/ballista/`, or `kani/`.

## Symbolic Account Aliasing & Dual-Mode Design

Every `BVM2` harness uses `crate::sym::*` (`#![forbid(unsafe_code)]`, zero direct `kani::assume!` calls):

- Under **`cargo kani`**, `sym::any()` / `sym::any_address()` expand directly to unconstrained `kani::any()` (full symbolic exploration, including arbitrary symbolic `Address` aliasing across `template_pda`, `grant_pda`, `vault_pda`, `fee_config`, `treasury`, `payer`, `owner`, `rent_recipient`, `strict_ro` slots, and CPI metas).
- Under **`cargo test --offline`**, the exact same `#[cfg_attr(kani, kani::proof)]` functions compile and execute with a seeded deterministic SplitMix64 driver (biasing address draws across an alias collision pool plus full 32-byte keys), paired with deterministic boundary & security-mutant regression tests in `#[cfg(test)]`.

## Verified Harness Inventory (52 Harnesses, 58,039 CBMC Checks, 0 Failures)

All timings below are from the unified host run (`cargo-kani kani --manifest-path kani/Cargo.toml -p ballista-kani -j 8 --output-format=terse`, Kani `0.68.0`, CBMC `6.11.0`).

### `kani/proofs/src/kernel.rs` (16 Security Kernel Harnesses — `9,881` checks, `0` failed)

| Harness | Checks | Time | Invariant Verified |
|---|---:|---:|---|
| `proof_strict_ro_and_template_block_aliased_writable_cpi` | 922 | 25.7s | Under unconstrained symbolic `Address` aliasing, `check_writable_cpi_target_masked`, `check_writable_cpi_target`, and `authorize_cpi` agree and reject any writable CPI meta aliasing `template_addr` or any `ACCOUNT_STRICT_READONLY` slot (`INV-VM-04`). |
| `proof_vault_cpi_blocks_grant_and_template_write_aliasing` | 774 | 68.1s | Under full symbolic aliasing across a 4-meta CPI call, `check_writable_vault_cpi_target_masked`, `check_writable_vault_cpi_target`, and `authorize_vault_cpi` reject any writable CPI meta aliasing `template_pda`, `grant_pda`, or any `strict_ro_mask` slot (`INV-CUSTODY-08`, `INV-VM-04`). |
| `proof_vault_cpi_signer_only_active_vault` | 850 | 3.9s | `check_account_constraint_flags`, `authorize_cpi_account_flags_ex` / `_static_ex`, `authorize_vault_cpi_signer`, and `check_account_constraint_ex` permit vault signing only for fixed `ACCOUNT_VAULT_SIGNER` slots in `OP_INVOKE_VAULT_SIGNED` inside `RunAsGrant` matching `active_vault_pda` (`INV-CUSTODY-02`). |
| `proof_grant_run_authorization` | 856 | 13.8s | `authorize_grant_run`, `authorize_create_grant`, and `authorize_grant_revoke` enforce revocation, expiry, ready-slot, max-runs/`u32::MAX`, template/payload/bound-params hashes, `CAP_VAULT_ELIGIBLE`, delegate auth, and `AUTO_CLOSE` anti-self-alias (`INV-CUSTODY-05`). |
| `proof_grant_close_never_steals_rent` | 609 | 4.8s | `authorize_grant_close` always rejects `rent_recipient == grant_pda` (even for `owner`), and restricts non-owner expiry sweeps strictly to `expiry_ts > 0 && now > expiry_ts && rent_recipient == grant.owner` (`INV-CUSTODY-06`). |
| `proof_vault_owner_invoke_blocks_reentry_and_ballista_vault` | 709 | 3.3s | `authorize_vault_owner_invoke` rejects self-reentry (`SelfReentryForbidden`), Ballista-owned vaults (`InvalidVaultAccount`), non-executable targets, or non-signer owners; `authorize_owner_invoke_account` never escalates privileges (`INV-CUSTODY-03`). |
| `proof_strict_vault_gate_soundness` | 98 | 0.4s | `check_strict_vault_gate` requires all 6 bits in `CAP_VAULT_ELIGIBLE_REQUIREMENTS` whenever any `CAP_VAULT_FEATURE_MASK` bit is set; `derive_capability_manifest` sets `CAP_VAULT_ELIGIBLE` iff all 6 hold (`INV-VERIFY-07`). |
| `proof_lifecycle_and_run_checked` | 194 | 0.5s | `authorize_lifecycle_transition` rejects `Close` on `TEMPLATE_FLAG_IMMUTABLE` or non-finalized templates; `authorize_run_checked` enforces exact payload hash before required capability bits (`INV-CUSTODY-07`). |
| `proof_dutch_bounty_bounds_and_monotonicity` | 130 | 33.0s | `compute_dutch_bounty` never overflows (even when `ready + dur > u64::MAX`), satisfies `min <= b <= max`, and matches exact 128-bit Euclidean cross-multiplication witnesses (`INV-VM-02`). |
| `proof_dutch_bounty_monotonicity` | 81 | 3.3s | `compute_dutch_bounty` is monotonically non-decreasing across ordered slots `s1 <= s2` (`min <= b(s1) <= b(s2) <= max`) (`INV-VM-02`). |
| `proof_mul64_divlu_algebraic` | 85 | 20.3s | Canonical `ballista_common::math::mul64` matches exact 128-bit product and `divlu` satisfies `q * dur <= span * elapsed < (q + 1) * dur` (`INV-VM-02`). |
| `proof_canonical_decode_total_and_no_panic` | 150 | 10.2s | Pure-`match` `instruction_word_len`, `verify_instruction_canonical`, and `static_instruction_cu` never panic across arbitrary `(w0, w1, w2)` bit patterns (`INV-VERIFY-01`). |
| `proof_fee_config_init_requires_upgrade_authority_and_enforces_caps` | 876 | 22.3s | `authorize_init_fee_config`, `authorize_program_upgrade_authority`, and `validate_fee_config_params` enforce BPF Loader v3 upgrade authority, re-init rejection, caps, non-bricking authority, valid treasury, and freeze biconditional (`INV-FEE-03..06`). |
| `proof_fee_config_update_caps_authority_and_freeze_irreversibility` | 1,120 | 14.2s | `authorize_update_fee_config` enforces authority, caps, treasury, non-bricking authority, freeze biconditional, and 2-step freeze irreversibility (`INV-FEE-03`, `INV-FEE-05`, `INV-FEE-06`). |
| `proof_resolve_fee_config_state_fail_closed` | 1,163 | 13.9s | `resolve_fee_config_state` fails closed across arbitrary raw `0..=96 B` accounts, wrong PDAs, non-empty System accounts, wrong owners, corrupt headers, wrong bumps, and aliased treasuries (`INV-FEE-02`). |
| `proof_creation_fee_zero_bypass_and_treasury_aliasing` | 1,264 | 28.1s | `authorize_creation_fee` enforces zero-bypass, defense-in-depth cap upper bounds, full symbolic treasury anti-aliasing (`payer`, `template`, `grant`, `vault`, `fee_config`, `treasury`, `self_id`), self-pay transfer skip, and writable payer (`INV-FEE-01`, `INV-FEE-06`). |

### `kani/proofs/src/{wire,account,trailer}.rs` (11 Zero-Copy Parser Harnesses — `14,788` checks, `0` failed)

| Module | Harness | Checks | Time | Invariant Verified |
|---|---|---:|---:|---|
| `wire.rs` | `proof_program_view_parse_no_panic_and_sections_tile` | 1,801 | 144.5s | `ProgramView::parse` never panics, prioritizes `Truncated > InvalidMagic > UnsupportedVersion`, and tiles all 9 `BVM2` sections (`INV-VERIFY-01`). |
| `wire.rs` | `proof_program_view_parse_refuses_over_cap` | 1,586 | 3.6s | Payloads over `MAX_TEMPLATE_PAYLOAD_LEN` (10,240 B) fail with `PayloadTooLarge(len)` (`INV-VERIFY-01`). |
| `wire.rs` | `proof_parse_finalized_agrees_with_parse` | 1,599 | 139.4s | `ProgramView::parse_finalized` accepts every payload `parse` accepts with pointer-identical slices across all 9 sections (`INV-VERIFY-01`). |
| `wire.rs` | `proof_ballista_instruction_parse_exact_layout_variants_0_to_8` | 1,623 | 118.1s | `BallistaInstruction::parse` across template & run variants (`0..=8`), empty buffers, and discriminators `>= 16` zero-copy frames every field at its exact canonical byte offset (`INV-VERIFY-01`). |
| `wire.rs` | `proof_ballista_instruction_parse_exact_layout_variants_9_to_15` | 1,947 | 129.4s | `BallistaInstruction::parse` across grant, vault, and fee-config variants (`9..=15`) enforces exact 82-byte framing/flags on fee instructions and exact zero-copy field offsets (`INV-VERIFY-01`). |
| `wire.rs` | `proof_word_packers_and_reference_accessors` | 267 | 6.0s | `pack_b4`/`unpack_b4`, `pack_r3`/`unpack_r3`, `encode_error`/`decode_error`, and fixed/row `account_constraint`/`input_descriptor` lookups round-trip cleanly (`INV-VERIFY-01`). |
| `account.rs` | `proof_template_account_parse_and_fast_path` | 2,245 | 432.2s | `TemplateAccountHeader` v3 (128 B) parsing never panics; uploading templates never pass `finalized_unchecked` or `finalized_program` (`INV-CUSTODY-07`). |
| `account.rs` | `proof_grant_account_parse_enforces_all_7_invariants` | 1,461 | 57.9s | `GrantAccount::parse` and `split_grant_account_mut` (200 B + `0..=128 B` state) enforce all 7 invariants and round-trip `GrantAccountHeader::new` (`INV-CUSTODY-05`). |
| `account.rs` | `proof_fee_config_account_parse_enforces_all_invariants` | 982 | 32.1s | `FeeConfigAccount::parse` and `fee_config_header_mut` (88 B) agree identically, enforce all 7 invariants, and round-trip `FeeConfigHeader::new` (`INV-FEE-02`, `INV-FEE-03`). |
| `trailer.rs` | `proof_post_condition_trailer_parse_no_panic_and_exact_round_trip` | 683 | 448.6s | `PostConditionTrailer::parse` / `parse_for_accounts` enforce count `1..=16`, kinds `1..=7`, `AccountDataEq` len `1..=64`, exact EOF, account bounds, and `> 512 B` rejection (`INV-TRAILER-01`). |
| `trailer.rs` | `proof_post_condition_trailer_max_count_16_boundary` | 594 | 18.6s | Exact `MAX_POST_CONDITIONS = 16` boundary accepts 16 records and rejects 17 (`0xFFFF`) (`INV-TRAILER-01`). |

### `kani/proofs/src/ref_interp.rs` (14 Pure BVM2 Reference Semantics & Math Harnesses — `6,790` checks, `0` failed)

| Harness | Checks | Time | Invariant Verified |
|---|---:|---:|---|
| `proof_alu64_linear_bitwise_shift_equivalence` | 270 | 5.2s | All 20 non-mul/div `OP_ALU_64` sub-ops match checked Rust spec (`INV-VM-01`, `INV-VM-02`). |
| `proof_alu64_mul_equivalence` | 274 | 16.1s | `ALU64_MUL_U64` and `ALU64_MUL_I64` match checked multiplication (`INV-VM-01`, `INV-VM-02`). |
| `proof_alu64_div_rem_equivalence` | 453 | 18.7s | `OP_ALU_64` div/rem reject `b == 0` and `i64::MIN / -1` / `% -1` and satisfy exact Euclidean cross-multiplication (`INV-VM-01`, `INV-VM-02`). |
| `proof_alu128_linear_bitwise_casts_equivalence` | 543 | 33.2s | All 25 non-mul/div `OP_ALU_128` sub-ops (linear, bitwise, shifts, min/max, neg/abs, all 10 casts) match 128-bit checked spec (`INV-VM-01`, `INV-VM-02`). |
| `proof_alu128_checked_mul_equivalence` | 181 | 8.8s | `checked_mul_u128` and `checked_mul_i128` match exact 128-bit checked multiplication (`INV-VM-02`). |
| `proof_alu128_div_rem_equivalence` | 404 | 8.7s | `div_rem_u128` and `div_rem_i128` satisfy Euclidean cross-multiplication across fast 64-bit, `2×divlu`, and Knuth-D paths (`INV-VM-02`). |
| `proof_cmp64_cmp128_eq_fixed_select_equivalence` | 1,275 | 17.4s | `OP_CMP_64`, `OP_CMP_128`, `OP_EQ_FIXED` (32 B `Pubkey` & `Bytes`), `OP_SELECT`, and `OP_MOVE` preserve `{0, 1}` bool outputs and exact bank types (`INV-VM-01`). |
| `proof_mul_div_u64_exact_cross_multiplication` | 183 | 27.8s | `ballista_common::math::mul_div_u64` satisfies exact 128-bit Euclidean floor/ceil cross-multiplication and exact overflow boundaries (`INV-VM-02`). |
| `proof_full_product_u128_exact` | 66 | 1.8s | `ballista_common::math::full_product` matches exact 256-bit limb product (`INV-VM-02`). |
| `proof_mul_div_u128_exact_wide_arithmetic` | 227 | 27.1s | `ballista_common::math::mul_div_u128` satisfies exact 256-bit Euclidean floor/ceil witnesses across fast and Knuth-D paths (`INV-VM-02`). |
| `proof_pow10_and_signed_delta_all_modes` | 288 | 2.6s | `pow10_u64` (`0..=19`), `pow10_u128` (`0..=38`), and all 4 `signed_delta_*` modes match exact mathematical semantics with zero wraparound (`INV-VM-02`). |
| `proof_bytes_read_and_slice_ops` | 1,116 | 21.1s | `OP_READ_BYTES` (all 10 scalar `ReadKind`s, `READ_BOOL >= 2` rejection), `OP_SLICE_BYTES`, and `OP_BYTES_LEN` (`INV-VM-01`). |
| `proof_grant_state_bound_param_and_dutch_ops` | 1,290 | 431.9s | `OP_READ/WRITE_GRANT_STATE`, `OP_READ_BOUND_PARAM`, and `OP_DUTCH_BOUNTY` bridge (`INV-VM-01`, `INV-VM-06`). |
| `proof_control_flow_if_else_endif_and_repeat_break_if` | 220 | 0.7s | Structured `IF`/`ELSE`/`ENDIF` targets, `REPEAT` `max_iters` cap, `BREAK_IF` early exit, and `OP_REQUIRE(0)` abort semantics (`INV-VM-01`). |

### `kani/proofs/src/verify_soundness.rs` (6 Bounded Verifier-to-Execution Soundness Harnesses — `21,752` checks, `0` failed)

| Harness | Checks | Time | Invariant Verified |
|---|---:|---:|---|
| `proof_verify_straight_line_def_init_and_type_safety` | 3,664 | 73.8s | `ProgramView::verify() == Ok(m)` on `[OP_CONST(U64\|I64), OP_ALU_64, OP_SELECT]` guarantees `RefRegs` never hits uninitialized reads, type mismatches, or OOB registers, and obeys `executed_cu <= worst_case_vm_cu` (`INV-VERIFY-02`, `INV-VERIFY-05`, `INV-VERIFY-08`). |
| `proof_verify_straight_line_clock_alu128_and_cmp64` | 3,685 | 37.3s | Cross-bank `[OP_CLOCK, OP_ALU_128(CAST_U64_TO_U128), OP_CMP_64]` soundness across 64- and 128-bit banks (`INV-VERIFY-02`, `INV-VERIFY-05`, `INV-VERIFY-08`). |
| `proof_verify_if_else_merge_and_clock_taint_soundness` | 3,810 | 186.5s | `IF`/`ELSE`/`ENDIF` enforces strict intersection merge across both branch paths and clears `CAP_NO_CLOCK_BRANCH` on clock-tainted conditions (`INV-VERIFY-04`, `INV-VERIFY-06`). |
| `proof_verify_repeat_carry_and_scratch_isolation` | 3,741 | 182.8s | `OP_REPEAT` enforces carried pre-initialization and post-loop scratch clearing (`INV-VERIFY-03`, `INV-VERIFY-07`). |
| `proof_verify_repeat_loop_and_vault_eligible_gate` | 3,426 | 274.4s | `OP_REPEAT` `max_expanded_cpis` upper bound and Strict Vault Gate (`CAP_IMMUTABLE`, `CAP_ALL_PROGRAMS_PINNED`, `CAP_NO_SELF_REENTRY`, `CAP_NO_CLOCK_BRANCH`) (`INV-VERIFY-05`, `INV-VERIFY-07`). |
| `proof_verify_repeat_vault_guard_group_gate` | 3,426 | 234.2s | Strict Vault Gate `CAP_NO_UNSCANNED_GROUPS` (`OP_GUARD_SIGNER_GROUP` without `ALLOW_SIGNER_WRITABLE`) on grouped vault-signed CPIs inside `OP_REPEAT` (`INV-VERIFY-05`, `INV-VERIFY-07`). |

### `kani/proofs/src/guard_trailer.rs` (2 Guard & Lighthouse v2 Post-Condition Harnesses — `3,511` checks, `0` failed)

| Harness | Checks | Time | Invariant Verified |
|---|---:|---:|---|
| `proof_guard_signer_group_all_account_types_and_sorted_unique` | 1,371 | 30.7s | `ballista_common::guard` rejects duplicate/unsorted keys and blocks writable SOL/SPL Mint/Token-2022 Mint/SPL Token/Token-2022 Account drains including `close_authority` (`129..165`) (`INV-VM-05`). |
| `proof_lighthouse_v2_all_7_post_conditions` | 2,140 | 33.2s | `ballista_common::template::trailer::{capture_pre_snapshot, evaluate_post_condition}` enforce all 7 Lighthouse v2 variants, overflow-free deltas, `TokenMaxDebit` empty-System rejection, `TokenAuthorityUnchanged` byte sensitivity, `AccountDataEq` overflow checks, and duplicate-account snapshot consistency (`INV-TRAILER-02..05`). |

### `kani/proofs/src/unsafe_contracts.rs` (3 `unsafe` Precondition Harnesses — `1,317` checks, `0` failed)

| Harness | Checks | Time | Invariant Verified |
|---|---:|---:|---|
| `proof_pda_preimage_bounds_and_layout` | 121 | 2.9s | `Preimage<N>` (`N ∈ {54, 96, 128, 566}`) seed-push and `seal`/`create`/`find` length invariants across 17 symbolic pushes (`INV-UNSAFE-02`). |
| `proof_borrow_unchecked_aliasing_precondition` | 946 | 69.2s | `OP_READ_ACCOUNT(READ_BYTES)` `safe_borrow` (`zero_cpi` or `ACCOUNT_STRICT_READONLY` + `strict_ro_mask`) blocks every writable CPI alias under unconstrained 4-slot address aliasing (`INV-UNSAFE-03`). |
| `proof_cpi_staging_init_contract` | 250 | 25.2s | `invoke_cpi_build` `0..total <= 64` staging + tiered `invoke_bounded::<8/16/32/64>` `MaybeUninit<CpiAccount>` fill and `check_borrow_mut()` preconditions (`INV-UNSAFE-04`). |

## Running Verification

### Offline CI Property & Exhaustive Mirrors (runs inside sandbox, no `kani` toolchain required)

```bash
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path kani/Cargo.toml
RUSTFLAGS="-D warnings" cargo test --offline --manifest-path kani/Cargo.toml
```

### Full Symbolic Kani Bounded Model Checking (local host or CI)

```bash
# One-time setup (initializes ~/.kani/kani-0.68.0):
cargo kani setup

# Run all 52 BVM2 harnesses in parallel (~9m at -j 8):
cargo kani --manifest-path kani/Cargo.toml -p ballista-kani -j --output-format=terse

# Run a single symbolic harness:
cargo kani --manifest-path kani/Cargo.toml -p ballista-kani --harness proof_verify_if_else_merge_and_clock_taint_soundness
```

## Archived Historical `BVM1` Summary (obsolete — NOT valid for `BVM2`)

At retired `BVM1` commit `bcb85f8` (Kani 0.67, 30-minute CPU timeout per harness): 80 harnesses passed, 16 timed out, and 1 OOMed on retired `BVM1` (`RuntimeValue`, 16-byte instructions, `RegistryEntry`, zero aliasing checks). Those harnesses were deleted during the `BVM2` migration.
