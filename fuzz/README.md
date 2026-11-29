# Verifier fuzzing (`BVM2` + Lighthouse v2)

Coverage-guided fuzzing of `ProgramView::parse`, `ProgramView::verify`, `TemplateAccount::parse`,
`BallistaInstruction::parse`, and `PostConditionTrailer::parse` in `ballista-common`.

This is a cargo-fuzz crate in its own Cargo workspace, so the release build and its lock file stay
untouched. The shared code is in `support/`, which has no libFuzzer dependency and tests on stable.

## Stable checks (no nightly needed)

```sh
cargo test --offline --manifest-path fuzz/support/Cargo.toml
cargo check --offline --manifest-path fuzz/support/Cargo.toml --all-targets
```

They replay all 90 real `BVM2` templates, verify bidirectional parity between `ProgramView::verify`
and the independent reference checker (including `CapabilityManifest` and static WC-CU), verify
every single-rule negative mutation, and pin complete 5-table reference coverage (`cpis`,
`cpi_accounts`, `data_segments`, `consts_u64`, `pubkeys`, including dead `0xFF`/`0xFE`
`CpiAccountRecord` entries).

## Targets

| Target | Input | Asserts |
| --- | --- | --- |
| `parse` | Raw bytes tried as `BVM2` payload, v3 template account, instruction data (`0..=8`), and Lighthouse v2 post-condition trailer | No panic. `parse_finalized` agrees with `parse`, and `model::Program` decodes and re-encodes every accepted payload byte for byte. |
| `verify` | Raw `BVM2` payload | No panic. Direct verification and staged v3 `TemplateAccountHeader` finalization agree. `CapabilityManifest` bounds & `TEMPLATE_FLAG_IMMUTABLE` parity hold, `disassemble` succeeds, and every error decodes cleanly. |
| `structured` | Program from `ballista_common::template::generate`, `support/src/gen.rs` (all 37 opcodes), or a real `BVM2` seed, plus 0–4 structure-aware mutations | Runs `parse`, `verify`, `differential`, and one single-rule negative mutation. |
| `differential` | Raw `BVM2` payload with structure-aware custom mutator | Runs `ceiling::check`, `checker::check` (exact `CapabilityManifest` + WC-CU + 5-table reference coverage), and one negative mutation. |

## Seeds

```sh
python3 fuzz/scripts/seeds.py
```

Rebuilds `fuzz/seeds/` from every `BVM2` payload in `fixtures/` and `clients/rust/tests/fixtures/`.

## Triage examples

```sh
cargo run --release --manifest-path fuzz/support/Cargo.toml --example explain -- [--structured] FILE
cargo run --release --manifest-path fuzz/support/Cargo.toml --example checker_audit -- TARGET DIR...
cargo run --release --manifest-path fuzz/support/Cargo.toml --example corpus_stats -- TARGET DIR...
```
