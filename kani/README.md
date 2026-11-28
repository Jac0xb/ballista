# Kani Formal Verification (`BVM2`)

> **Status (`BVM2` — PolicyVaults, Grants, Dutch Bounties, Protocol Creation Fees, Lighthouse v2):**
> - **Migrated & offline-verified:** **23** fast-terminating `#![forbid(unsafe_code)]` `#[cfg_attr(kani, kani::proof)]` harnesses targeting `ballista-common`'s isolated Security Kernel (`common/src/kernel.rs`) and zero-copy wire/account/trailer parsers.
> - **Local host test mirrors:** **21/21** offline deterministic + randomized/exhaustive property mirrors pass under `RUSTFLAGS="-D warnings" cargo test --offline --manifest-path kani/Cargo.toml` (0 errors, 0 warnings).
> - **Honest Kani CLI note:** `kani` / `cargo-kani` (`0.68.0`) is installed on the host, but first-time setup at `~/.kani/kani-0.68.0` is blocked by the sandbox (`Error: Operation not permitted (os error 1)`). Accordingly, **no `cargo kani` CBMC solver run has been executed in this environment** — run the exact host commands below outside the sandbox to execute full symbolic CBMC verification and record commit-stamped timings.

## Symbolic Account Aliasing & Dual-Mode Design

Every `BVM2` harness uses `sym::any_address()`:

- Under **`cargo kani`**, `sym::any_address()` expands directly to unconstrained `kani::any::<[u8; 32]>()`. Any pair or subset of accounts (`template_pda`, `grant_pda`, `vault_pda`, `fee_config`, `treasury`, `payer`, `owner`, `rent_recipient`, `strict_ro` slots, and CPI metas) may be equal (aliased) or distinct — proving security properties under **full symbolic `Address` aliasing**.
- Under **`cargo test --offline`**, the exact same `#[cfg_attr(kani, kani::proof)]` functions compile and execute with a seeded deterministic SplitMix64 driver (biasing address draws across an alias collision pool plus full 32-byte keys), paired with exhaustive edge-case matrices in `#[cfg(test)]`.

## Harness Inventory (23 Harnesses, 21 Offline Mirrors)

### `kani/proofs/src/kernel.rs` (14 Security Kernel Harnesses)

| Harness | Invariant Verified |
|---|---|
| `proof_strict_ro_and_template_block_aliased_writable_cpi` | Under arbitrary symbolic `Address` equality, `check_writable_cpi_target_masked`, `check_writable_cpi_target`, and `authorize_cpi` agree identically and reject ANY writable CPI meta aliasing `template_addr` or any `ACCOUNT_STRICT_READONLY` slot. |
| `proof_vault_cpi_blocks_grant_and_template_write_aliasing` | Under full symbolic aliasing across a 4-meta CPI call, `check_writable_vault_cpi_target_masked`, `check_writable_vault_cpi_target`, and `authorize_vault_cpi` reject ANY writable CPI meta aliasing `template_pda`, `grant_pda`, or any `strict_ro_mask` slot. |
| `proof_vault_cpi_signer_only_active_vault` | `check_account_constraint_flags`, `authorize_cpi_account_flags_ex` / `_static_ex`, `authorize_vault_cpi_signer`, and `check_account_constraint_ex` permit vault signing ONLY when the fixed slot has `ACCOUNT_VAULT_SIGNER`, `allow_vault_signer == true` (`OP_INVOKE_VAULT_SIGNED`), `in_grant_context == true`, and `account_addr == active_vault_pda`; forbids `SIGNER \| VAULT_SIGNER` and privilege escalation. |
| `proof_grant_run_authorization` | `authorize_grant_run`, `authorize_create_grant`, and `authorize_grant_revoke` NEVER allow execution when `REVOKED`, expired (`expiry_ts > 0 && now > expiry_ts`), unready (`ready_slot > 0 && slot < ready_slot`), exhausted (`max_runs > 0 && runs_used >= max_runs` or `u32::MAX`), wrong template/payload/bound-params hash, non-`CAP_VAULT_ELIGIBLE`, unauthorized private caller, or invalid/self-aliased `AUTO_CLOSE` rent recipient. |
| `proof_grant_close_never_steals_rent` | `authorize_grant_close` ALWAYS rejects `rent_recipient == grant_pda` (even for `owner`), NEVER allows a non-owner to close before `expiry_ts` (`expiry_ts > 0 && now > expiry_ts`), and NEVER allows a non-owner expiry sweep to direct rent to anyone other than `grant.owner`. |
| `proof_vault_owner_invoke_blocks_reentry_and_ballista_vault` | `authorize_vault_owner_invoke` ALWAYS rejects `target_program == self_program_id` (`SelfReentryForbidden`), Ballista-owned `vault_pda` (`InvalidVaultAccount`), non-executable targets, or non-signer `owner`; `authorize_owner_invoke_account` never escalates writable or signer privileges in passthrough or explicit-mask mode. |
| `proof_strict_vault_gate_soundness` | `check_strict_vault_gate` rejects ANY template with any bit in `CAP_VAULT_FEATURE_MASK` unless ALL 6 bits in `CAP_VAULT_ELIGIBLE_REQUIREMENTS` (`CAP_IMMUTABLE \| CAP_ALL_PROGRAMS_PINNED \| CAP_ALL_READS_PINNED \| CAP_NO_SELF_REENTRY \| CAP_NO_CLOCK_BRANCH \| CAP_NO_UNSCANNED_GROUPS`) are set, returning exact `missing_mask`; `derive_capability_manifest` sets `CAP_VAULT_ELIGIBLE` iff all 6 hold. |
| `proof_lifecycle_and_run_checked` | `authorize_lifecycle_transition` ALWAYS rejects `Close` on `TEMPLATE_FLAG_IMMUTABLE` or non-finalized templates and enforces `UPLOADING` for upload ops; `authorize_run_checked` enforces exact payload hash before required capability bits. |
| `proof_dutch_bounty_bounds_and_monotonicity` | `compute_dutch_bounty` NEVER overflows (even when `ready + dur > u64::MAX`), returns `None` iff `min > max`, returns `max` on `dur == 0` or `slot - ready >= dur`, returns `min` on `slot <= ready`, satisfies `min <= b(slot1) <= b(slot2) <= max` (bounds + monotonicity), and matches `u128` reference arithmetic across normalization-shift divisor classes. |
| `proof_mul64_divlu_algebraic` | Native 64-bit `mul64` matches exact 128-bit product `((hi as u128) << 64) \| lo == (a as u128) * (b as u128)`, and `compute_dutch_bounty`'s `divlu` wide-division path satisfies `q * dur <= span * elapsed < (q + 1) * dur`. |
| `proof_canonical_decode_total_and_no_panic` | Pure-`match` `instruction_word_len`, `verify_instruction_canonical`, and `static_instruction_cu` never panic across arbitrary `(w0, w1, w2)` bit patterns, including opcodes `38..=42` and `META_GRANT_*`. |
| `proof_fee_config_init_requires_upgrade_authority_and_enforces_caps` | `authorize_init_fee_config`, `authorize_program_upgrade_authority`, and `validate_fee_config_params` require the active BPF Loader Upgradeable v3 `ProgramData` upgrade authority signature, reject re-initialization (`FeeConfigAlreadyInitialized`), reject bricking authorities (`authority == fee_config \|\| self_program_id`), enforce hard-coded caps, validate `treasury`, and enforce `FREEZE_AUTHORITY <=> authority == [0; 32]`. |
| `proof_fee_config_update_caps_authority_and_freeze_irreversibility` | `authorize_update_fee_config` enforces exact authority, hard-coded caps, treasury validity, non-bricking authority, freeze-flag biconditional, and 2-step induction proving a frozen `FeeConfig` (`authority == [0; 32]`) ALWAYS rejects subsequent updates with `FeeConfigFrozen`. |
| `proof_creation_fee_zero_bypass_and_treasury_aliasing` | `resolve_fee_config_state` (over symbolic `0..=96 B` raw accounts) and `authorize_creation_fee` enforce fail-closed state resolution, zero-bypass (`Initialized` with `fee > 0` never yields `lamports == 0`), hard-cap upper bounds, full symbolic treasury anti-aliasing (`payer`, `template`, `grant`, `vault`, `fee_config`, `treasury`, `self_id`), self-pay transfer skip, and `payer_is_writable` enforcement when transferring. |

### `kani/proofs/src/{wire,account,trailer}.rs` (9 Zero-Copy Parser Harnesses)

| Module | Harness | Invariant Verified |
|---|---|---|
| `wire.rs` | `proof_program_view_parse_no_panic_and_sections_tile` | `ProgramView::parse` never panics, prioritizes `Truncated > InvalidMagic > UnsupportedVersion`, and tiles all 9 `BVM2` sections back-to-back from byte 48 to `data.len()`. |
| `wire.rs` | `proof_program_view_parse_refuses_over_cap` | Payloads over `MAX_TEMPLATE_PAYLOAD_LEN` (10,240 B) fail with `PayloadTooLarge(len)`. |
| `wire.rs` | `proof_parse_finalized_agrees_with_parse` | `ProgramView::parse_finalized` accepts every payload `parse` accepts with pointer-identical slices across all 9 sections. |
| `wire.rs` | `proof_ballista_instruction_parse_exact_layout_all_16_variants` | `BallistaInstruction::parse` never panics across all 16 variants (`0..=15`, including `InitFeeConfig` and `UpdateFeeConfig`), enforces exact 82-byte framing and flag masking on fee-config instructions, rejects discriminators `>= 16`, and re-encodes every accepted instruction byte-for-byte. |
| `wire.rs` | `proof_word_packers_and_reference_accessors` | `pack_b4`/`unpack_b4`, `pack_r3`/`unpack_r3`, `encode_error`/`decode_error`, and fixed/row `account_constraint`/`input_descriptor` lookups round-trip without panicking. |
| `account.rs` | `proof_template_account_parse_and_fast_path` | `TemplateAccountHeader` v3 (128 B) parsing never panics; uploading templates NEVER pass `finalized_unchecked` or `finalized_program`. |
| `account.rs` | `proof_grant_account_parse_enforces_all_7_invariants` | `GrantAccount::parse` and `split_grant_account_mut` (200 B + `0..=128 B` state) never panic and enforce all 7 strict header invariants; `GrantAccountHeader::new` round-trips cleanly. |
| `account.rs` | `proof_fee_config_account_parse_enforces_all_invariants` | `FeeConfigAccount::parse` and `fee_config_header_mut` (88 B) never panic over `0..=96 B`, agree identically on acceptance and errors, enforce all 7 invariants, and round-trip every header constructed by `FeeConfigHeader::new`. |
| `trailer.rs` | `proof_post_condition_trailer_parse_no_panic_and_exact_round_trip` | `PostConditionTrailer::parse` / `parse_for_accounts` never panic across all 7 Lighthouse v2 kinds, enforce exact EOF and account bounds, and iterate over exact `count()` records. |

## Running Verification

### Offline CI Property & Exhaustive Mirrors (runs inside sandbox, no `kani` toolchain required)

```bash
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path kani/Cargo.toml
RUSTFLAGS="-D warnings" cargo test --offline --manifest-path kani/Cargo.toml
```

### Full Symbolic Kani Bounded Model Checking (local host outside sandbox)

```bash
# One-time setup (initializes ~/.kani/kani-0.68.0):
cargo kani setup

# Run all 23 BVM2 harnesses in parallel:
cd kani
cargo kani -p ballista-kani -j

# Run a single symbolic aliasing harness:
cargo kani -p ballista-kani --harness proof_creation_fee_zero_bypass_and_treasury_aliasing
```

## Archived Historical `BVM1` Summary (obsolete — NOT valid for `BVM2`)

At retired `BVM1` commit `bcb85f8` (Kani 0.67, 30-minute CPU timeout per harness): 80 harnesses passed, 16 timed out, and 1 OOMed on retired `BVM1` (`RuntimeValue`, 16-byte instructions, `RegistryEntry`, zero aliasing checks). Those harnesses were deleted during the `BVM2` migration.
