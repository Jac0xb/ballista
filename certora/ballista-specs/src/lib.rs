//! Certora Solana Prover specifications for Ballista `BVM2`.
//!
//! Each `#[rule]` function compiles into this crate's SBF binary targeting `ballista-common`'s
//! isolated `#![forbid(unsafe_code)]` Security Kernel (`common/src/kernel.rs`) and zero-copy
//! `BVM2` / `GrantAccount` / `FeeConfigAccount` / Lighthouse v2 parsers. Every rule models
//! **full symbolic `Address` equality** (accounts may arbitrarily alias), keeps return structs in
//! whole `u64` words, and pairs safety properties with `cvlr_satisfy!` reachability rules and
//! violating twins.
//!
//! Organisation:
//!
//! - `rules::kernel`: lifecycle immutability, `RunChecked`, CPI privilege ceiling &
//!   `ACCOUNT_VAULT_SIGNER`, symbolic account aliasing (`STRICT_READONLY`, `template_pda`,
//!   `grant_pda`), Strict Vault Gate, `CreateGrant` / `RunAsGrant` / `RevokeGrant` / `CloseGrant`
//!   (anti-rent-theft & self-alias guard), `VaultOwnerInvoke` (anti-self-reentry & privilege
//!   ceiling), `OP_DUTCH_BOUNTY` (`mul64` + `divlu`), pure-`match` canonical instruction decode,
//!   and SOL-only protocol creation fees (`InitFeeConfig` / `UpdateFeeConfig` / `authorize_creation_fee`).
//! - `rules::errors`: `encode_error`/`decode_error` round-trip and disjoint runtime (`6000..=6057`,
//!   58 codes) vs verifier (`6100..=6138`, 39 codes) error ranges.
//! - `rules::parser`: `BVM2` `ProgramView::parse` (9 sections), `GrantAccount::parse` (7 strict
//!   invariants), `FeeConfigAccount::parse` (7 strict invariants), and
//!   `PostConditionTrailer::parse_for_accounts` (all 7 Lighthouse v2 kinds).
//! - `rules::account_constraint`: `AccountConstraint` v2 (`ACCOUNT_VAULT_SIGNER`, 2-owner pins,
//!   1..=8B discriminator pin, and `ACCOUNT_STRICT_READONLY` tx-wide writability tolerance).
//! - `rules::util`: `pick!`, unconstrained symbolic addresses (`nondet_pubkey`), and word-width
//!   pubkey equality helpers.

#![forbid(unsafe_code)]

pub mod rules;
