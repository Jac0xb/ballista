# Certora Solana Prover Specifications (`BVM2`)

> **Status (`BVM2` — PolicyVaults, Grants, Dutch Bounties, Protocol Creation Fees, Lighthouse v2, Pinocchio Handler Closure):**
> - **92 CVLR rules** targeting both `ballista-common`'s isolated `#![forbid(unsafe_code)]` Security Kernel / pure math / guard / trailer / parser modules AND the real on-chain Pinocchio handlers in `ballista::processor::{fee, grant, guard, trailer}` (linked via the shadow `rlib` crate `certora/ballista-lib` with `features = ["no-entrypoint", "spec-api"]`, keeping `programs/ballista/Cargo.toml` at `crate-type = ["cdylib"]` so the release binary retains `-C lto=fat`).
> - **Verified locally (offline, `RUSTFLAGS="-D warnings"`):**
>   - `cargo check --offline --manifest-path certora/Cargo.toml` — **PASS (0 warnings)**
>   - `cargo check --offline --manifest-path certora/Cargo.toml -p ballista-specs --features certora` — **PASS (0 warnings)**
>   - `cargo test --offline --manifest-path certora/Cargo.toml --features rt` — **25/25 passed (0 warnings)** (`18` `ballista-specs` RT/unit tests + `4` `.conf` invariant tests + `3` `cvlr-pinocchio` tests)
>   - `certora/build-sbf.sh` (`cargo certora-sbf --tools-version v1.53`) — **PASS (0 warnings, 0 4 KiB SBF stack overflows, 92/92 rule symbols emitted)**
>   - `cargo +certora-solana build --offline --release --manifest-path certora/Cargo.toml -p ballista-specs --features certora --target sbpf-solana-solana` — **PASS (0 warnings, 0 4 KiB SBF stack overflows)**
>   - `python3 certora/scan-stack-copies.py` — **0 violations across all 92 rules**
> - **Honest cloud prover note:** `certoraSolanaProver` (`8.20.3`) is installed locally, but **no Certora Cloud proving jobs have been submitted yet** (cloud verification requires `CERTORAKEY` and network access outside the offline sandbox). Run the exact `v1.53` commands below to verify on Certora Cloud and record report URLs here.

## Architecture & Guarantees for Certora

1. **Shadow `rlib` Crate (`certora/ballista-lib`):** Compiles `../../programs/ballista/src/lib.rs` with `features = ["no-entrypoint", "spec-api"]` as an `rlib` without touching `programs/ballista/Cargo.toml`, letting `ballista-specs` verify the exact production Pinocchio handler glue code (`validate_init_fee_config_checked`, `update_fee_config_checked`, `prepare_creation_fee_checked`, `revoke_grant_checked`, `close_grant_checked`, `validate_vault_owner_invoke_checked`, `guard_signer_group`, `parse_and_snapshot_with_hasher`, `verify_post_conditions_with_hasher`) while preserving fat LTO on the deployed `ballista.so`.
2. **True SVM Duplicate-Account Pointer Aliasing (`cvlr-pinocchio`):** Every `AccountSlot<DATA>` lives on the heap (`alloc_mut_ref_havoced`, keeping rule stack frames `< 1 KiB`). `maybe_alias_slot` and `maybe_alias_any_2` let symbolic `AccountView`s point to the **exact same `RuntimeAccount` memory** (shared `borrow_state`, `lamports`, `owner`, `data`), modeling real Solana duplicate-account aliasing across `payer`/`fee_config`/`treasury`, `owner`/`grant_pda`/`rent_recipient`, `vault_pda`/CPI accounts, `OP_GUARD_SIGNER_GROUP` members, and Lighthouse v2 trailer accounts.
3. **Isolated `#![forbid(unsafe_code)]` Core (`ballista-common`):** Directly verifies `common/src/kernel.rs`, `common/src/math.rs`, `common/src/guard.rs`, and zero-copy `BVM2` / `GrantAccount` / `FeeConfigAccount` / Lighthouse v2 trailer parsers & evaluators with zero `unsafe` and zero `scan-stack-copies.py` violations across all 92 rules.
4. **Platform Tools `v1.53` + `-solanaAssertOnPanic true` + 4 KiB SBPF v0 Stack Bound:** Every `.conf` file under `certora/ballista-specs/` pins `"cargo_tools_version": "v1.53"`, `"-solanaAssertOnPanic true"`, and `"-solanaStackSize 4096"` (enforced automatically by `tests/confs.rs`).
5. **Reachability & Violating Twins:** Every major safety rule is paired with a `cvlr_satisfy!` reachability check and a deliberately broken twin in `run-twins.conf` that MUST fail with a `(sat)` counterexample.

## Configuration & Rule Partition (92 Total Rules)

| Conf | Rules | Gate Mode | Coverage |
|---|---:|---|---|
| `run.conf` | **37** | `--expect verified` | Primary kernel gating suite (`common/src/kernel.rs` lifecycle immutability, `RunChecked`, CPI privilege ceiling & `ACCOUNT_VAULT_SIGNER`, symbolic `STRICT_READONLY`/`template_pda`/`grant_pda` aliasing, Strict Vault Gate, `CreateGrant`/`RunAsGrant`/`RevokeGrant`/`CloseGrant` anti-rent-theft & self-alias guard, `VaultOwnerInvoke` anti-self-reentry & privilege ceiling, Dutch-bounty full-width edges, `FeeConfig` init/update/freeze irreversibility/cap enforcement & zero-bypass creation fee treasury anti-aliasing), error codes (`6000..=6057` / `6100..=6138`), `BVM2` `ProgramView::parse` (9 sections), `FeeConfigAccount::parse` (7 strict invariants), `AccountConstraint` v2, and `cvlr_satisfy!` reachability checks. |
| `run-candidates.conf` | **25** | `--expect verified` | Native `mul64` vs exact `u128` product, Dutch-bounty ramp bounds & monotonicity + `rule_kernel_dutch_bounty_divlu_normalized_divisor` (`dur >= 1 << 63`, `INV-VM-02`), pure-`match` canonical instruction decode (`38..=42`), `GrantAccount::parse` (7 strict invariants), `PostConditionTrailer::parse_for_accounts` (all 7 Lighthouse v2 kinds), **11 Pinocchio handler sound rules + 4 `cvlr_satisfy!` reachability rules** across `rules/{fee_handlers,grant_handlers,guard_trailer_math}.rs` (`processor::{fee,grant,guard,trailer}` + `ballista_common::math::{mul_div_u64,pow10_*,signed_delta_*}`) with duplicate-account pointer aliasing. |
| `run-twins.conf` | **29** | `--expect violated` | Violating twins (**19** kernel/parser/constraint twins + **10** Pinocchio handler twins across `fee_handlers`, `grant_handlers`, and `guard_trailer_math`) that MUST return `Violated` with a `(sat)` counterexample. |
| `run-blocked.conf` | **1** | `--report-only` | Full-symbolic-divisor `divlu` loop probe (`rule_kernel_dutch_bounty_full_symbolic_divisor_divlu`, scoped to `specs/INVARIANTS.md` `INV-VM-02` as an Unbounded Lean 4 / Aristotle Target). |

## Running Verification

### 1. Offline Host Typecheck, Conf Invariants & Runtime Tests (inside sandbox)

```bash
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path certora/Cargo.toml
RUSTFLAGS="-D warnings" cargo check --offline --manifest-path certora/Cargo.toml -p ballista-specs --features certora
RUSTFLAGS="-D warnings" cargo test --offline --manifest-path certora/Cargo.toml --features rt
```

### 2. SBF `v1.53` Build, 4 KiB Stack Frame Check & Stack-Copy Scan

```bash
# Using Certora platform tools v1.53 (checks every frame <= 4 KiB):
certora/build-sbf.sh

# Direct +certora-solana offline SBF build:
cargo +certora-solana build --offline --release \
  --manifest-path certora/Cargo.toml -p ballista-specs --features certora \
  --target sbpf-solana-solana

# Scan all rule_* functions for narrow-store / wide-load stack copies (expect 0 output):
python3 certora/scan-stack-copies.py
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
| `ballista-lib` | Shadow `rlib` manifest pointing at `../../programs/ballista/src/lib.rs` with `no-entrypoint` & `spec-api`, preserving `crate-type = ["cdylib"]` and fat LTO on the release binary. |
| `cvlr-pinocchio` | Nondeterministic Pinocchio account (`AccountSlot`), true duplicate-account aliasing (`maybe_alias_slot`, `maybe_alias_any_2`), and pubkey (`CVT_nondet_pubkey`) helpers for Certora SBF and `--features rt` host tests. |
| `ballista-specs` | 92 CVLR specifications (`rules/{kernel,errors,parser,account_constraint,fee_handlers,grant_handlers,guard_trailer_math,util}.rs`), `.conf` suites (`v1.53` + `-solanaAssertOnPanic true`), and `tests/confs.rs` bookkeeping invariants. |

## Archived Historical `BVM1` Record (obsolete — NOT valid for `BVM2`)

Historical `BVM1` cloud runs at `f1acfa1` (2026-10-03, `certora-cli 8.19.2`, `v1.53`) verified retired `BVM1` rules (`run.conf` 17 verified, `run-candidates.conf` 27 verified, `run-candidates-memcmp.conf` 2 verified, `run-twins.conf` 13 violated, `run-twins-memcmp.conf` 1 violated, `run-blocked.conf` 23/17/12). Those proofs do not apply to `BVM2`.
