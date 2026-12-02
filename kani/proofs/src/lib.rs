//! Kani bounded model checking harnesses and offline property mirrors for Ballista `BVM2`.
//!
//! Every harness targets `ballista-common`'s isolated `#![forbid(unsafe_code)]` Security Kernel
//! (`ballista_common::kernel`), arithmetic (`ballista_common::math`), signer-group guard
//! (`ballista_common::guard`), static verifier (`ballista_common::template::verify`), and
//! zero-copy wire/account/trailer parsers without any `BVM1` dead code or syscall stubs. Under
//! `cargo kani`, `sym::any()` expands directly to `kani::any()` (full symbolic exploration,
//! including arbitrary symbolic `Address` aliasing). Under `cargo test`, every harness also runs
//! offline via deterministic exhaustive and seeded property-test mirrors.

#![forbid(unsafe_code)]

pub mod account;
pub mod guard_trailer;
pub mod kernel;
pub mod ref_interp;
pub mod sym;
pub mod trailer;
pub mod unsafe_contracts;
pub mod verify_soundness;
pub mod wire;
