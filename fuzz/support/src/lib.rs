//! Shared code for the Ballista `BVM2` verifier fuzz targets in `fuzz/fuzz_targets`.
//!
//! - [`model`]: an owned `BVM2` payload model, decoded strictly by byte offset.
//! - [`ceiling`]: the CPI privilege-ceiling & worst-case CPI expansion pass, checked on its own.
//! - [`checker`]: an independent reference checker for all 42 `BVM2` opcodes (including Phase 2
//!   `PolicyVault` / `Grant` / `OP_DUTCH_BOUNTY` extensions), 4 typed register banks,
//!   `carry_limit_*`, `IF`/`ELSE`, complete 5-table reference coverage, clock-taint laundering
//!   guard, Strict Vault Gate, static WC-CU, and `CapabilityManifest`.
//! - [`harness`]: the properties each fuzz target asserts.
//! - [`gen`] and [`mutate`]: structure-aware `BVM2` program generation and mutation.
//! - [`negative`]: single-rule breaks on accepted programs, which `verify` must reject with the
//!   exact error.
//! - [`structured`]: the `structured` target's input format.
//!
//! It has no libFuzzer dependency, so `cargo test` runs its tests on stable.

pub mod ceiling;
pub mod checker;
pub mod gen;
pub mod harness;
pub mod model;
pub mod mutate;
pub mod negative;
pub mod structured;
