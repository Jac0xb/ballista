//! The `structured` target's input: a near-valid `BVM2` program, then structure-aware mutations.
//!
//! The first byte picks where the program comes from (`mode % 4`):
//!
//! - `0`: `GeneratedProgram::from_choices` in `ballista-common`, which verifies by construction;
//! - `1`: this crate's [`gen`](crate::gen), which exercises all 42 `BVM2` opcodes, CPIs, PDAs,
//!   introspection, `GUARD_SIGNER_GROUP`, `IF`/`ELSE`, `VERIFY_MERKLE`, `AccountConstraint` v2,
//!   and Phase 2 `PolicyVault` / `Grant` / `OP_DUTCH_BOUNTY` features;
//! - `2`: a real `BVM2` template, as a little-endian `u16` length and that many bytes;
//! - `3`: `GeneratedVaultProgram::from_choices` in `ballista-common` (Phase 2 vault policy).
//!
//! The bytes after that drive zero to four rounds of [`mutate`](crate::mutate). The result goes
//! through `parse` and `verify`, then, if it verifies, the CPI ceiling pass, reference checker,
//! `CapabilityManifest` parity check, and one [negative mutation](crate::negative).

use arbitrary::Unstructured;
use ballista_common::template::generate::{GeneratedProgram, GeneratedVaultProgram};

use crate::{
    gen, harness,
    model::Program,
    mutate::{self, Input, Source},
};

/// Builds the program `data` describes, and a number that picks which rule to break if it
/// verifies.
pub fn build(data: &[u8]) -> Option<(Vec<u8>, usize)> {
    let (&mode, rest) = data.split_first()?;
    let kind = mode % 4;
    let (base, rest) = match kind {
        2 => {
            let (len, rest) = rest.split_first_chunk::<2>()?;
            let len = (u16::from_le_bytes(*len) as usize).min(rest.len());
            let (template, rest) = rest.split_at(len);
            (Some(template.to_vec()), rest)
        }
        _ => (None, rest),
    };
    let mut unstructured = Unstructured::new(rest);
    let mut source = Input(&mut unstructured);
    let mut bytes = match (kind, base) {
        (0, _) => {
            let count = source.below(96);
            let choices: Vec<u32> = (0..count).map(|_| source.word() as u32).collect();
            GeneratedProgram::from_choices(&choices).bytes
        }
        (1, _) => gen::program(&mut source)?,
        (3, _) => {
            let count = source.below(48);
            let choices: Vec<u32> = (0..count).map(|_| source.word() as u32).collect();
            GeneratedVaultProgram::from_choices(&choices).bytes
        }
        (_, base) => base?,
    };
    let rounds = source.below(5);
    if rounds > 0 {
        if let Ok(mut program) = Program::decode(&bytes) {
            for _ in 0..rounds {
                mutate::mutate(&mut program, &mut source);
            }
            bytes = program.encode();
        }
    }
    let choice = source.word() as usize;
    Some((bytes, choice))
}

pub fn run(data: &[u8]) {
    let Some((bytes, choice)) = build(data) else {
        return;
    };
    harness::parse(&bytes);
    if harness::verify(&bytes).is_none() {
        return;
    }
    if let Some(violation) = harness::differential(&bytes) {
        harness::note_known(&violation);
    }
    harness::negative(&bytes, choice);
}
