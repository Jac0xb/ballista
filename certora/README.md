# Certora Solana Prover Specifications (`BVM2`)

> **Status (`BVM2` — PolicyVaults, Grants, Dutch Bounties, Protocol Creation Fees, Lighthouse v2):**
> - **Migrated & offline-verified:** **66 CVLR rules** targeting `ballista-common`'s isolated `#![forbid(unsafe_code)]` Security Kernel (`common/src/kernel.rs`) and zero-copy `BVM2` / `GrantAccount` / `FeeConfigAccount` / Lighthouse v2 parsers.
> - **Verified locally (offline, `RUSTFLAGS="-D warnings"`):**
>   - `cargo check --offline --manifest-path certora/Cargo.toml` — **PASS (0 warnings)**
>   - `cargo check --offline --manifest-path certora/Cargo.toml -p ballista-specs --features certora` — **PASS (0 warnings)**
>   - `cargo test --offline --manifest-path certora/Cargo.toml --features rt` — **12/12 passed (0 warnings)** (`6` unit/RT rule tests + `4` `.conf` invariant tests + `2` `cvlr-pinocchio` tests)
>   - `cargo +1.89.0-sbpf-solana-v1.54 build --offline --release --manifest-path certora/Cargo.toml -p ballista-specs --features certora --target sbpf-solana-solana` — **PASS (0 warnings, zero 4 KiB SBF stack frame overflows)**
> - **Honest cloud prover note:** `certoraSolanaProver` (`8.20.3`) is installed locally, but **no Certora cloud proving jobs have been submitted yet** (cloud verification requires `CERTORAKEY` and network access outside the offline sandbox). Run the exact `v1.53` commands below to verify on Certora Cloud and record report URLs here.

## Architecture & Guarantees for Certora

1. **Isolated `#![forbid(unsafe_code)] common/src/kernel.rs`:** Every security authorization decision (`authorize_lifecycle_transition`, `authorize_run_checked`, `authorize_cpi_account_flags_ex`, `authorize_vault_cpi_signer`, `check_writable_cpi_target_masked`, `check_writable_vault_cpi_target_masked`, `authorize_vault_cpi`, `check_strict_vault_gate`, `authorize_create_grant`, `authorize_grant_run`, `authorize_grant_revoke`, `authorize_grant_close`, `authorize_vault_owner_invoke`, `authorize_owner_invoke_account`, `authorize_program_upgrade_authority`, `authorize_init_fee_config`, `authorize_update_fee_config`, `resolve_fee_config_state`, `authorize_creation_fee`, `validate_fee_config_params`, `mul64`, `compute_dutch_bounty`, `instruction_word_len`, `verify_instruction_canonical`, and `check_account_constraint_ex`) is verified directly with zero `unsafe`, zero `RuntimeValue` stack-copy artifacts, and zero `OPERAND_FIELDS` global byte tables.
2. **Full Symbolic `Address` Aliasing:** Every pubkey in `rules/kernel.rs` and `rules/account_constraint.rs` is generated via `nondet_pubkey()` (`CVT_nondet_pubkey`), allowing ANY subset of accounts (`template_pda`, `grant_pda`, `vault_pda`, `fee_config`, `treasury`, `payer`, `owner`, `rent_recipient`, `strict_ro` slots, and CPI metas) to alias arbitrarily.
3. **Platform Tools `v1.53` + `-solanaAssertOnPanic true` + 4 KiB SBPF v0 Stack Bound:** Every `.conf` file under `certora/ballista-specs/` pins `"cargo_tools_version": "v1.53"`, `"-solanaAssertOnPanic true"`, and `"-solanaStackSize 4096"` (enforced automatically by `tests/confs.rs`).
4. **Reachability & Violating Twins:** Every major safety rule is paired with a `cvlr_satisfy!` reachability check and a deliberately broken twin in `run-twins.conf` that MUST fail with a `(sat)` counterexample.

## Configuration & Rule Partition (66 Total Rules)

| Conf | Rules | Gate Mode | Coverage |
|---|---:|---|---|
| `run.conf` | **37** | `--expect verified` | Primary kernel gating suite (lifecycle immutability, `RunChecked`, CPI privilege ceiling & `ACCOUNT_VAULT_SIGNER`, symbolic `STRICT_READONLY`/`template_pda`/`grant_pda` aliasing, Strict Vault Gate, `CreateGrant`/`RunAsGrant`/`RevokeGrant`/`CloseGrant` anti-rent-theft & self-alias guard, `VaultOwnerInvoke` anti-self-reentry & privilege ceiling, Dutch-bounty full-width edges, `FeeConfig` init/update/freeze irreversibility/cap enforcement & zero-bypass creation fee treasury anti-aliasing), error codes (`6000..=6057` / `6100..=6138`), `BVM2` `ProgramView::parse` (9 sections), `FeeConfigAccount::parse` (7 strict invariants), `AccountConstraint` v2, and `cvlr_satisfy!` reachability checks. |
| `run-candidates.conf` | **9** | `--expect verified` | Native `mul64` vs exact `u128` product, Dutch-bounty ramp bounds & monotonicity across normalization-shift divisors, pure-`match` canonical instruction decode (`38..=42`), `GrantAccount::parse` (7 strict invariants), `PostConditionTrailer::parse_for_accounts` (all 7 Lighthouse v2 kinds), and reachability checks. |
| `run-twins.conf` | **19** | `--expect violated` | Violating twins (one per major safety property, including `FeeConfig` init/cap/freeze, aliased template treasury, and over-cap `FeeConfigAccount` parsing) that MUST return `Violated` with a `(sat)` counterexample. |
| `run-blocked.conf` | **1** | `--report-only` | Full-symbolic-divisor `divlu` loop probe (`rule_kernel_dutch_bounty_full_symbolic_divisor_divlu`). |

## Running Verification

### 1. Offline Host Typecheck, Conf Invariants & Runtime Tests (inside sandbox)

```bash
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path certora/Cargo.toml
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path certora/Cargo.toml -p ballista-specs --features certora
RUSTFLAGS="-D warnings" cargo test --offline --manifest-path certora/Cargo.toml --features rt
```

### 2. SBF `v1.53` Build & 4 KiB Stack Frame Check

```bash
# Using Certora platform tools v1.53 (checks every frame <= 4 KiB):
certora/build-sbf.sh

# Or offline check with local Solana v1.54 toolchain:
RUSTC=$(rustup which --toolchain 1.89.0-sbpf-solana-v1.54 rustc) \
  cargo +1.89.0-sbpf-solana-v1.54 build --offline --release \
    --manifest-path certora/Cargo.toml -p ballista-specs --features certora \
    --target sbpf-solana-solana
```

### 3. Full Certora Solana Prover Verification (`v1.53` + `-solanaAssertOnPanic true`, requires `CERTORAKEY`)

```bash
cd certora/ballista-specs

certoraSolanaProver run.conf --wait_for_results all > run.log 2>&1
python3 ../check-results.py run.conf run.log --expect verified

certoraSolanaProver run-candidates.conf --wait_for_results all > candidates.log 2>&1
python3 ../check-results.py run-candidates.conf candidates.log --expect verified

certoraSolanaProver run-twins.conf --wait_for_results all > twins.log 2>&1 || true
python3 ../check-results.py run-twins.conf twins.log --expect violated

certoraSolanaProver run-blocked.conf --wait_for_results all > blocked.log 2>&1 || true
python3 ../check-results.py run-blocked.conf blocked.log --report-only
```

## Workspace Layout

| Crate | Purpose |
|---|---|
| `cvlr-pinocchio` | Nondeterministic Pinocchio account & pubkey (`CVT_nondet_pubkey`) helpers for Certora SBF and `--features rt` host tests. |
| `ballista-specs` | 66 CVLR specifications (`rules/{kernel,errors,parser,account_constraint,util}.rs`), `.conf` suites (`v1.53` + `-solanaAssertOnPanic true`), and `tests/confs.rs` bookkeeping invariants. |

## Archived Historical `BVM1` Record (obsolete — NOT valid for `BVM2`)

Historical `BVM1` cloud runs at `f1acfa1` (2026-10-03, `certora-cli 8.19.2`, `v1.53`) verified retired `BVM1` rules (`run.conf` 17 verified, `run-candidates.conf` 27 verified, `run-candidates-memcmp.conf` 2 verified, `run-twins.conf` 13 violated, `run-twins-memcmp.conf` 1 violated, `run-blocked.conf` 23/17/12). Those proofs do not apply to `BVM2`.
