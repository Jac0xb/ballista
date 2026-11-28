# Rust SDK

The `ballista-sdk` crate (`clients/rust`) authors and composes `BVM2` templates, derives template, `PolicyVault`, `GrantAccount`, `FeeConfig`, and `ProgramData` PDAs, builds all **16 instructions (`0..=15`)** with `bound_params` and optional Lighthouse post-condition trailers, inspects and disassembles bytecode, and decodes `TemplateAccount`, `GrantAccount`, `FeeConfig`, all 97 errors, 48-byte `BEV2` run events (`Stored`, `Inline`, `Grant`), and 2-slice `OP_EMIT` logs.

`ballista_sdk::template` mirrors TypeScript's `defineTemplate` / `defineModule` / `compileTemplate` one to one and compiles to **byte-for-byte identical `BVM2` payloads** (verified by differential tests across all 44 guide templates, all 12 protocol templates, all 3 flagship Policy Vault templates, and the fuzzer corpus).

## Install

`ballista-sdk` is not on crates.io yet. Add it from the repository:

```toml
[dependencies]
ballista-sdk = { git = "https://github.com/Jac0xb/ballista" }
# The SDK's instructions and addresses use solana-program 4.1.0 types.
solana-program = "=4.1.0"
```

Run shipped examples from the repository root:

```bash
cargo run -p ballista-sdk --example docs_templates      # every guide template, compiled
cargo run -p ballista-sdk --example docs_runs           # a run of each
cargo run -p ballista-sdk --example protocol_templates  # all 12 protocol templates
```

## Authoring

`use ballista_sdk::template::prelude::*;` imports the full DSL, helpers, Policy Vault & Grant builders, fee-config helpers, compile-time modules, `PostConditionBuilder`, `Pubkey`, `pubkey!`, and well-known program IDs:

<<< @/../clients/rust/examples/docs_rust_reference.rs#author

- **Template:** `Template::new()`, `.input(name, Type)` (`Bool`, `U8`, `U16`, `U32`, `I32`, `U64`, `I64`, `U128`, `Pubkey`, `Bytes(max)`), `.account(name, ..)`, `.batch(Batch::new(max).min_iterations(n).account(..).input(..))`, `.account_group(name)`, `.emit_event()`, `.step(..)` / `.steps(..)`.
- **Accounts (`account::`):** `signer()`, `vault_signer()`, `writable()`, `readonly()`, `dynamic_writable()`, `strict_readonly()`, `program(address)`, `system_program()`. Chain `.signer()`, `.vault_signer()`, `.writable()`, `.dynamic_writable()`, `.strict_readonly()`, `.address(..)`, `.owner(..)`, `.owners(a, b)`, `.min_data_length(n)`, `.discriminator(bytes)` / `.discriminator_at(offset, bytes)`, `.unsafe_unpinned()`.
- **Steps (`step::`):** `let_`, `snapshot`, `assign`, `require`, `if_`, `if_else`, `if_branch`, `break_if`, `revalidate_account`, `capture_return_data`, `capture_return_data_from`, `guard_signer_group`, `invoke(program)`, `invoke_vault_signed(program)` (`.vault_signer`, `.writable_vault_signer`, `.dynamic_writable_vault_signer`, `.account_with_vault_signer`, `.writable`, `.dynamic_writable`, `.signer`, `.readonly`, `.writable_signer`, `.data`, `.account_group`, `.when`), `write_grant_state`, `for_each`, `repeat(count, max)`, `emit`, `set_return_data`, `inline(module, options)`. Chain `.label("name")` on any step.
- **Data (`data::`):** `literal`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `i128`, `pubkey`, `bool`, `bytes`.
- **Expressions (`expr::`):** `input`, `row_input`, `var`, `lamports`, `account_key`, `account_data`, `account_data_bytes`, `is_writable`, `read_bytes`, `slice_bytes`, `bytes_length`, `return_data`, `sha256`, `verify_merkle`, `pda`, `clock_slot`, `clock_unix_timestamp`, `clock_epoch`, `loop_index`, `account_group_length`, `signed_delta`, `neg`, `abs`, `power_of_ten`, `power_of_ten_u64`, introspection (`instruction_*`), grant expressions (`read_bound_param`, `read_bound_param_bytes`, `read_grant_state`, `dutch_bounty`, `dutch_bounty_with_ready_slot`, `grant_owner`, `grant_delegate`, `grant_caller`, `grant_ready_slot`, `grant_expiry_ts`, `grant_runs_used`, `grant_max_runs`), operators `+ - * / % & | ^ << >>`, and methods `.eq`, `.ne`, `.lt`, `.lte`, `.gt`, `.gte`, `.and`, `.or`, `.not`, `.min`, `.max`, `.mul_div`, `.mul_div_ceil`, `.cast_u64/i64/u128/i128`.
- **Helpers & compile-time modules:** `system_transfer`, `token_transfer`, `vault_system_transfer`, `vault_token_transfer`, `grant_daily_limit`, `assert_pda`, `assert_ata`, `create_associated_token_account`, `ensure_associated_token_account`, `ed25519_signature`, `merkle_allowlist` / `merkle_allowlist_parts` / `build_merkle_tree`, `TemplateModule`, `InlineModuleOptions`, `inline_module`, `pyth_price_adapter`, `orca_position_adapter`, `jupiter_route_adapter`.

### Compiling, inspecting & disassembling

`template.compile()` (closable), `template.compile_immutable()` (`TEMPLATE_FLAG_IMMUTABLE`, required for `PolicyVault` templates), or `template.compile_with_flags(flags)` lowers to `BVM2`, runs `ballista_common`'s verifier, and returns `CompiledTemplate`:

- `bytes`, `hash`, `manifest: CapabilityManifest`, `stats: CompileStats`, `source_map`
- `is_vault_eligible(cap_flags)`, `missing_vault_eligibility_caps(cap_flags)`, `check_strict_vault_gate(cap_flags)`, `decode_missing_vault_capabilities(mask)`
- `compiled.explain_error(code)` and `explain_run_error(code, &compiled, options)`
- `inspect_template(&bytes)` and `disassemble_template(&bytes, Some(&manifest))` (or `ballista_common::template::{disassemble, format_manifest}`)

### Output, introspection & stateless Merkle allowlists

`emit` logs an attributed 2-slice `Program data:` record, `set_return_data` returns bytes to the caller, and `emit_event` logs the 48-byte `BEV2` run event:

<<< @/../clients/rust/examples/docs_rust_reference.rs#output

Introspection reads sibling instructions through an account pinned to `INSTRUCTIONS_SYSVAR_ID`:

<<< @/../clients/rust/examples/docs_rust_reference.rs#introspection

Zero-rent stateless Merkle allowlists commit `(caller, callerCap)` against a pinned root (`OP_SHA256` + `OP_VERIFY_MERKLE`):

<<< @/../clients/rust/examples/docs_rust_reference.rs#allowlist

## Addresses and hashing

<<< @/../clients/rust/examples/docs_rust_reference.rs#addresses

- `find_template_pda(creator, template_id)` / `find_template_pda_for_program` derive `TemplateAccount` PDAs.
- `find_policy_vault_pda(owner, policy_template, salt)` / `find_policy_vault_address` derive zero-rent `PolicyVault` PDAs (`["vault", owner, policy_template, salt_le]`).
- `find_grant_pda(vault_pda, grant_id)` / `find_grant_address` derive `GrantAccount` PDAs (`["grant", vault_pda, grant_id_le]`).
- `find_fee_config_pda()` / `find_fee_config_address(program_id)` derive the singleton `FeeConfig` PDA (`["fee_config"]`).
- `find_program_data_pda()` / `find_program_data_address(program_id)` derive the BPF Loader Upgradeable v3 `ProgramData` PDA (`BPF_LOADER_UPGRADEABLE_PROGRAM_ID`).
- `template_hash(payload)` computes `SHA-256(payload)`.
- `encode_bound_params(&[BoundParamField])` / `BoundParamsBuilder` encode `0..=1,024 B` bound parameters; `hash_bound_params` / `try_hash_bound_params` compute `SHA-256` (`EMPTY_BOUND_PARAMS_HASH` when empty).
- `compute_dutch_bounty(min, max, ready_slot, duration_slots, current_slot)` mirrors `OP_DUTCH_BOUNTY` natively.
- `anchor_discriminator(name)` (`global:<name>`) and `anchor_account_discriminator(name)` (`account:<Name>`) return 8-byte Anchor discriminators.

## Calling your own program

<<< @/../clients/rust/examples/docs_rust_reference.rs#own-program

## Lifecycle instructions (`0..=5`)

<<< @/../clients/rust/examples/docs_rust_reference.rs#upload

| Function | Instruction |
| --- | --- |
| `create_template_instruction(creator, id, immutable, payload)` | Create, verify, stamp `CapabilityManifest`, and finalize in one instruction (`<= 926 B` legacy without treasury; appends readonly `fee_config`) |
| `create_template_instruction_with_fee(creator, id, immutable, payload, treasury)` | Same as above with optional writable `treasury` (`<= 893 B` legacy / `891 B` v0 when `Some(treasury)`) |
| `begin_template_instruction(creator, id, immutable, len, hash)` | Start chunked upload (`state = UPLOADING`, 0 fee) |
| `write_template_chunk_instruction(creator, template, offset, bytes)` | Append chunk sequentially (`<= 1,023 B` legacy, 0 fee) |
| `finalize_template_instruction(creator, template)` | Verify hash + bytecode, stamp manifest, set `FINALIZED` (`270 B` legacy; appends `SYSTEM_PROGRAM_ID` + readonly `fee_config`) |
| `finalize_template_instruction_with_fee(creator, template, treasury)` | Same as above with optional writable `treasury` (`303 B` legacy when `Some(treasury)`) |
| `cancel_template_instruction(creator, template)` | Cancel `UPLOADING` template and refund 100% of rent (0 fee) |
| `close_template_instruction(creator, template)` | Close non-immutable `FINALIZED` template and refund 100% of rent (0 fee; fails `TemplateImmutable`, `6005`, if `immutable = true`) |

Every builder has a `*_for_program` variant.

## Runs (`6..=8`) & Lighthouse trailers

<<< @/../clients/rust/examples/docs_rust_reference.rs#run

`CompiledTemplate` provides named builders (all permanently 0 protocol fee):

- `compiled.run(template)`: `Run` (`6`) or `.checked_instruction(required_cap_flags)` (`RunChecked`, `7`)
- `compiled.run_inline()`: `RunInline` (`8`, ephemeral zero-rent execution with `.inline_instruction()`)
- `compiled.run_as_grant(template, grant_pda, vault_pda, caller)`: `RunAsGrant` (`12`, fluent builder with `.bound_params(...)`, `.public_delegate(true)`, `.rent_recipient(owner)`, `.account(...)`, `.input(...)`, `.post_condition(...)` / `.trailer(...)`)

Chain `.input(name, val)`, `.account(name, pubkey)`, `.account_writable(name, pubkey, writable)` (for `dynamic_writable` slots), `.row(Row::new()...)` / `.rows(...)`, `.group(name, metas)`, and `.post_condition(spec)` / `.trailer(builder)` using `PostConditionBuilder` (`sol_min_delta`, `sol_max_debit`, `token_min_delta`, `token_max_debit`, `token_authority_unchanged`, `account_owner_is`, `account_data_eq`).

Low-level raw builders (`run_instruction`, `run_checked_instruction`, `run_inline_instruction`, plus `*_with_trailer` and `*_for_program` variants) accept raw `Vec<AccountMeta>` and `RunInputs`.

## PolicyVault & Grant instructions (`9..=13`)

| Function | Parameters / Instruction |
| --- | --- |
| `create_grant(&CreateGrantParams)` | `CreateGrant` (`9`): `CreateGrantParams::private(owner, template, delegate)` or `::public(owner, template)`, chaining `.payer`, `.salt`, `.grant_id`, `.auto_close_on_exhaust`, `.state_len`, `.initial_state`, `.max_runs`, `.expiry_ts`, `.ready_slot`, `.bound_params`, `.fee_treasury(treasury)`. Appends readonly `fee_config` automatically. |
| `revoke_grant(owner, grant_pda)` | `RevokeGrant` (`10`): idempotently sets `GRANT_FLAG_REVOKED` (0 fee) |
| `close_grant(authority, grant_pda, rent_recipient)` | `CloseGrant` (`11`): owner anytime, or anyone after `expiry_ts` strictly to `grant.owner` (0 fee) |
| `run_as_grant(&RunAsGrantParams)` | `RunAsGrant` (`12`): low-level builder (or prefer `compiled.run_as_grant(...)`; 0 fee) |
| `vault_owner_invoke(&VaultOwnerInvokeParams)` | `VaultOwnerInvoke` (`13`): unconditional owner escape hatch in passthrough or `.explicit_masks(writable_mask, signer_mask)` mode (0 fee) |

Every builder has `*_instruction` and `*_for_program` variants.

## Protocol creation fee instructions (`14..=15`)

`init_fee_config` and `update_fee_config` validate parameters client-side against `ballista_common::kernel::validate_fee_config_params` (caps, freeze-flag biconditional, non-bricking authority, valid treasury) before emitting instructions:

<<< @/../clients/rust/examples/docs_guides.rs#fee-config

| Function | Parameters / Instruction |
| --- | --- |
| `init_fee_config(&InitFeeConfigParams)` | `InitFeeConfig` (`14`): `InitFeeConfigParams::new(upgrade_authority, authority, treasury)` or `::frozen(upgrade_authority, treasury)`, chaining `.payer`, `.upgrade_authority_writable`, `.template_fee_lamports`, `.grant_fee_lamports`, `.fees`, `.freeze_authority` |
| `update_fee_config(&UpdateFeeConfigParams)` | `UpdateFeeConfig` (`15`): `UpdateFeeConfigParams::new(authority, new_treasury, template_fee, grant_fee)` or `::freeze(...)`, chaining `.new_authority`, `.new_treasury`, `.fees`, `.freeze_authority` |

Both builders also expose `*_instruction`, `*_for_program`, and `*_instruction_for_program` variants. Re-exported constants include `IX_INIT_FEE_CONFIG`, `IX_UPDATE_FEE_CONFIG`, `FEE_UPDATE_FLAG_FREEZE_AUTHORITY`, `DEFAULT_TEMPLATE_FEE_LAMPORTS`, `DEFAULT_GRANT_FEE_LAMPORTS`, `MAX_TEMPLATE_FEE_LAMPORTS`, and `MAX_GRANT_FEE_LAMPORTS`.

## Reading `BEV2` events & 2-slice `OP_EMIT` logs {#reading-a-runs-output}

<<< @/../clients/rust/examples/docs_rust_reference.rs#run-output

- `program_data(logs)` tracks invoke stack height and invocation index.
- `line.ballista_output(&ballista_sdk::ID)` distinguishes `BallistaOutput::RunEvent(RunEvent)` (48-byte `BEV2`, with `RunOrigin::Stored` / `RunOrigin::Inline` / `RunOrigin::Grant` and `grant_address: Option<Pubkey>`) from `BallistaOutput::Emit(EmitEvent)` (2-slice `[origin, data]` with 32 B template, 6 B `"INLINE"`, or 64 B `template || grant_pda`).

## Decoding failures

<<< @/../clients/rust/examples/docs_rust_reference.rs#decode-failure

Use `failed_invocation(logs)` (`FailedInvocation { program, height, invocation }`), `decode_ballista_failure(code, logs, &ID)`, and `explain_run_error(code, &compiled, ExplainRunErrorOptions { logs: Some(logs), expected_height: 1, .. })` so callee errors and nested Ballista runs are never misattributed. `explain_run_error` also decodes `VaultPolicyNotEligible` (`6138`) `missing_capabilities`, `GrantRequired` (`6045`), and fee errors `6052..=6057`.

## Zero-copy account decoding {#borrowed-decoding}

<<< @/../clients/rust/examples/docs_rust_reference.rs#template-account

- `TemplateAccount::parse` reads the 128-byte v3 header (including `CapabilityManifest`) and payload in place without copying.
- `decode_grant_account(&data)` (`GrantAccount::parse`) reads the 200-byte v1 `GrantAccountHeader` + `0..=128 B` inline `state` in place and enforces all 7 strict header invariants.
- `decode_fee_config_account(&data)` (`FeeConfigAccount::parse`) reads the exact 88-byte v1 `FeeConfigHeader` in place and enforces all 7 strict invariants.

## Sharing TypeScript-compiled payloads {#sharing-compiler-artifacts}

Both compilers emit identical `BVM2` bytes; save `compiled.bytes` from TypeScript or Rust and upload, verify, inspect, disassemble, or run them from either language.
