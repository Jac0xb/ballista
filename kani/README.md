# Kani proofs

> **BVM2 migration required — zero active Kani proofs on `BVM2`.**
> The historical run below (`bcb85f8`, 80 passed / 16 timed out / 1 OOM) checked the retired **`BVM1`** program (`RuntimeValue`, 16-byte instructions, `RegistryEntry`, legacy `GROUP_*`). Those results **do not** apply to `BVM2` + Lighthouse v2. Harnesses under `kani/proofs/` must be migrated to `BVM2` and re-run before claiming bounded model-checking coverage on today's code.

## What changed in `BVM2` for Kani

Bounded model checking with [Kani](https://model-checking.github.io/kani/) benefits directly from the `BVM2` refactor:

- **`#[forbid(unsafe_code)] common/src/kernel.rs`:** All pure authorization, lifecycle-transition, `RunChecked`, account-constraint, CPI-flag, `STRICT_READONLY`, canonical-decode, and manifest predicates are now isolated in one allocation-free, zero-`unsafe` module that Kani can verify directly without mock accounts or SBF shims.
- **Four untagged typed banks (`w64`, `w128`, `pk`, `bytes`):** Replacing `BVM1`'s 40-byte `RuntimeValue` enum and 2.5 KiB loop `snapshot` cuts state-space explosion dramatically in executor and loop-carry harnesses.
- **Native `mul64` in `math.rs`:** Eliminates `__multi3` compiler-rt calls across `full_product` and `mul_div_u128`.
- **Deleted subsystems:** `proofs/src/registry.rs` and `proofs/src/group.rs` (`GroupFilter`) are obsolete because `RegistryEntry` and legacy `GROUP_ANY`/`GROUP_COUNT`/`GROUP_LENGTH` were removed.

## Migration plan

1. Delete obsolete `proofs/src/registry.rs` and `GroupFilter` harnesses in `proofs/src/group.rs`.
2. Add direct harnesses for `ballista_common::kernel::*` (`authorize_lifecycle_transition`, `authorize_run_checked`, `authorize_cpi_account_flags`, `check_writable_cpi_target`, `check_account_constraint`, `instruction_word_len`, `verify_instruction_canonical`).
3. Port `wire.rs` (48B `ProgramHeader`, 128B `TemplateAccountHeader` v3, 16B `AccountConstraint` v2, 4B `InputDescriptor` v2, `PostConditionTrailer`), `math.rs` (`ALU_64`, `ALU_128`, `SIGNED_DELTA`), `muldiv.rs`, `encoding.rs` (streaming `InputReader`), `lifecycle.rs` (including `CloseTemplate` vs `TEMPLATE_FLAG_IMMUTABLE`), `executor.rs` (4 typed banks + `carry_limit_*` + `IF`/`ELSE`/`BREAK_IF`), and `pda.rs` to `BVM2`.
4. Add harnesses for `GUARD_SIGNER_GROUP`, `VERIFY_MERKLE`, and all 7 Lighthouse v2 post-conditions (`trailer.rs`).
5. Re-run `cargo kani -p ballista-kani -Z stubbing -j` and record fresh commit-stamped pass/timeout/cover tables here.

## Workspace layout

This directory is its own Cargo workspace so the release build, its lock file, and its dependency policy stay untouched. `ballista-lib` compiles `programs/ballista` as an `rlib` with `spec-api`, and `proofs` holds the harnesses behind `cfg(kani)`.

```bash
# Kani 0.67: cargo install --locked kani-verifier --version 0.67.0 && cargo kani setup
cd kani
cargo kani -p ballista-kani -Z stubbing -j
```

## Historical `BVM1` summary (archived — NOT valid for `BVM2`)

At retired `BVM1` commit `bcb85f8` (Kani 0.67, 30-minute CPU timeout per harness):

- **Passed (80):** `u64`/`i64`/`u128` arithmetic, shifts, bitwise ops, casts, and division error bounds; 16 of 21 `mul_div` divisor classes; `BVM1` wire parser (`<= 10,240` bytes); `BVM1` record/read widths and sign-extension; retired `RegistryEntry` header/field checks; PDA seed preimages and bump search (`255..=1`); single-step executor frame proofs for non-multiply/non-loop opcodes; `BVM1` account-schema validation and `CancelTemplate` rent refund. (Later, 3 `GroupFilter` harnesses also passed on `BVM1`.)
- **Timed out (16) or OOM (1):** 5 `mul_div` divisors, `parse_inputs`, `run_inputs`, `FOREACH`/`REPEAT`/consecutive loops, multiply/divide/output/PDA/introspection frames, CPI cache, chunk writes, and finalized-template immutability.
- **Model limits that still matter when migrating to `BVM2`:** Kani harnesses run on host (syscalls stubbed/no-op), do not model aliased accounts unless constructed explicitly, and require windowed operands or fixed divisor classes for full-width multiplier/divider equivalence.
