# Formal verification with the Certora Solana Prover

> **BVM2 migration required — zero active proofs on `BVM2`.**
> All historical prover results below (`cb2fb2d` and `f1acfa1`, 2026-10-03) verified the retired **`BVM1`** program (`RuntimeValue`, 16-byte instructions, `RegistryEntry`). Those results **do not** apply to `BVM2` + Lighthouse v2. The spec crate (`certora/ballista-specs`) must be migrated to `BVM2` and rerun on Certora before any rule counts as proved on today's code.

## What changed in `BVM2` for formal verification

`BVM2` removes two major Certora prover blockers from `BVM1` and isolates the authorization surface into a dedicated safe module:

1. **Removed `OPERAND_FIELDS` and `UNUSED_OPERAND_BYTES` global byte tables.** At `f1acfa1`, Certora's front end silently pruned the accepting path of `verify_record_header` because `OPERAND_FIELDS` was loaded as an unmarked global byte array (`job 3c3d8186`, `rule_cpi_requests_reach_an_accepted_listed_account`). `BVM2` replaces all global opcode tables with pure-`match` functions (`instruction_word_len`, `verify_instruction_canonical`) inside `common/src/kernel.rs`.
2. **Isolated `#[forbid(unsafe_code)] common/src/kernel.rs`.** Core authorization and validation predicates now live in one pure, allocation-free, zero-`unsafe` security kernel shared by the verifier and executor:
   - `authorize_lifecycle_transition` (`Create`, `Begin`, `WriteChunk`, `Finalize`, `Cancel`, `CloseTemplate` immutability guard)
   - `authorize_run_checked` (`expected_payload_hash` and `required_cap_flags`)
   - `authorize_cpi_account_flags` (`WRITABLE`, `DYNAMIC_WRITABLE`, `STRICT_READONLY`, `SIGNER`)
   - `check_writable_cpi_target` (blocks writable CPI aliases to the template or any `STRICT_READONLY` slot)
   - `check_account_constraint` (2-owner pins + 1..=8-byte Anchor discriminator pins)
   - `instruction_word_len` & `verify_instruction_canonical`
   - `derive_capability_manifest` & static WC-CU checks (`<= 400,000 CU`)
3. **Eliminated `RuntimeValue` (40B tagged enum), `RegistryEntry`, and `__multi3`.** Four untagged typed register banks (`w64`, `w128`, `pks`, `slices`) remove the tagged-enum stack-copy pattern that previously blocked account/typing rules, `RegistryEntry` rules are obsolete because registries were deleted, and `math.rs` routes 64×64→128 products through native `mul64` with zero `__multi3` call sites in `ballista.so`.
4. **Enabled `-solanaAssertOnPanic true` in every `.conf` file.** All six `.conf` files under `certora/ballista-specs/` now pass `-solanaAssertOnPanic true` so any reachable Rust panic in verified code causes a hard counterexample instead of being silently pruned.

## Migration checklist (before re-running Certora)

- Remove all `rule_registry_*` rules and `run-candidates-memcmp.conf` / `run-twins-memcmp.conf` (obsolete after deleting `RegistryEntry`).
- Port existing parser, arithmetic (`ALU_64`, `ALU_128`, `MUL_DIV`, `SIGNED_DELTA`), error-code (`6000..=6033`, `6100..=6137`), account-constraint, and CPI privilege rules from `BVM1` structs to `BVM2` (`ProgramHeader` 48B, `TemplateAccountHeader` v3 128B, `AccountConstraint` v2 16B, typed banks).
- Add new rules + twins + `cvlr_satisfy!` reachability checks targeting `common/src/kernel.rs` directly, plus `GUARD_SIGNER_GROUP`, `PostConditionTrailer` (all 7 kinds), `CloseTemplate` immutability, `RunChecked`, and `RunInline`.
- Re-run all gating confs on Certora with `-solanaAssertOnPanic true` and record the new commit hash and report URLs here.

---

## Workspace layout

This directory is its own Cargo workspace, so nothing here touches the release build, its lock file, or its dependency policy.

| Crate | Purpose |
| --- | --- |
| `cvlr-pinocchio` | Nondeterministic Pinocchio accounts laid out as the SVM runtime lays them out. |
| `ballista-specs` | Certora CVLR rules (`no-entrypoint`, `spec-api`). **Pending migration from `BVM1` to `BVM2`.** |

## Historical `BVM1` prover record (archived — NOT valid for `BVM2`)

Kept below strictly for provenance on what Certora proved and triaged on the retired `BVM1` program before the `BVM2` refactor.

### `BVM1` run at `f1acfa1` (2026-10-03, `certora-cli 8.19.2`)

| Conf | Job | Rules | Historical `BVM1` result |
| --- | --- | --- | --- |
| `run.conf` | [c923c129](https://prover.certora.com/output/5644982/c923c1299f234fcb873180bdd92e203d) | 17 | All verified (`BVM1`) |
| `run-candidates.conf` | [72932216](https://prover.certora.com/output/5644982/72932216439d43178531c49fc0411617) | 27 | All verified (`BVM1`) |
| `run-candidates-memcmp.conf` | [25c562c5](https://prover.certora.com/output/5644982/25c562c5ae484bf0bdb7e0891359788a) | 2 | All verified (`BVM1`, obsolete `RegistryEntry`) |
| `run-twins.conf` | [c46e4f53](https://prover.certora.com/output/5644982/c46e4f538fac4c18804dc60599da2b07) | 13 | All violated (`BVM1`) |
| `run-twins-memcmp.conf` | [8c814058](https://prover.certora.com/output/5644982/8c8140582e8141e88c934001147a046d) | 1 | Violated (`BVM1`, obsolete `RegistryEntry`) |
| `run-blocked.conf` | [3c3d8186](https://prover.certora.com/output/5644982/3c3d81863565421ab2abeb7e6db4827e) | 52 | 23 verified, 17 violated, 12 errors (`BVM1`) |

Key lessons carried forward into `BVM2`:

- **Keep twins and `cvlr_satisfy!` reachability rules.** At `f1acfa1`, `rule_sanity: basic` missed an unsound global-table prune (`OPERAND_FIELDS`); only the separate reachability rules caught it. `BVM2` deleted `OPERAND_FIELDS` completely.
- **Keep `-solanaAssertOnPanic true` enabled** in all confs so panics never hide as silent prunes.
- **Keep `-solanaStackSize 4096`** matching SBPF v0's 4 KiB frame limit (`build-sbf.sh` also rejects any frame over 4 KiB).
- **Avoid sub-word stack copies in spec structs.** Keep rule return structs in whole `u64` words to avoid Certora stack-cell loss.
