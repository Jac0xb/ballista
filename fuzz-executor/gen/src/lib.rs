//! Generators and a reference model for fuzzing the Ballista `BVM2` executor and template lifecycle.
//!
//! The crate depends only on `ballista-common`. Callers inject PDA derivation, so it pins no Solana
//! runtime crate and compiles both for the Mollusk suite (where it is a dev-dependency of
//! `tests/ballista`) and for the native libFuzzer target.
//!
//! - [`source`] turns a seed or libFuzzer's bytes into a stream of choices.
//! - [`template`] builds `BVM2` templates that verify by construction, exercising typed register
//!   banks (`w64`, `w128`, `pk`, `bytes`), `carry_limit_*` loop partitioning, `IF`/`ELSE`/`ENDIF`,
//!   `BREAK_IF`, `SIGNED_DELTA`, `REVALIDATE_ACCOUNT`, `READ_BYTES`/`SLICE_BYTES`,
//!   `CAPTURE_RETURN_DATA`, `SHA256`, `VERIFY_MERKLE`, `GUARD_SIGNER_GROUP`, 2-owner & discriminator
//!   account constraints, `DYNAMIC_WRITABLE`, `STRICT_READONLY`, narrow inputs, PDAs, introspection,
//!   outputs, and CPIs to the System program, probe program, Token program, and Ballista itself.
//! - [`scenario`] builds the accounts, run data, and surrounding instructions for one run, with
//!   duplicates, aliasing, and deliberate mutations.
//! - [`model`] is an independent interpreter of the `BVM2` wire format that predicts a run's CPIs,
//!   outputs, and exact failures.

pub mod model;
pub mod scenario;
pub mod source;
pub mod template;

pub use source::{ByteSource, Gen, SplitMix64};
