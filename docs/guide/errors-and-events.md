# Errors and events

How to decode `BVM2` + Phase 2 error codes, distinguish outer vs nested Ballista failures, and parse `BEV2` run events and attributed 2-slice `OP_EMIT` logs. [Error codes](/reference/errors) lists all 91 codes (`6000..=6051` runtime, `6100..=6138` verifier).

## Decoding errors

Every Ballista custom error packs `kind | (context << 16)`:

- Low 16 bits: error kind (`6000..=6051` runtime, `6100..=6138` verifier).
- High 16 bits: context — for VM execution errors (including `BoundParamsOutOfRange`, `GrantStateOutOfBounds`, `InvalidDutchBounty`, and opcode-level `GrantRequired`), the **word program counter (`pc`)** in the 4-byte-aligned code stream; for `VaultPolicyNotEligible` (`6138`), the missing `CAP_VAULT_ELIGIBLE` bitmask; for six runtime errors, an account index, fixed/row input index, CPI account total, or post-condition index (`0..15` or `0xFFFF`).

::: code-group

<<< @/../clients/js/examples/sdk/decode-errors.ts#decode [TypeScript]

<<< @/../clients/rust/examples/docs_errors.rs#decode [Rust]

:::

`explainRunError` (TypeScript) and `compiled.explain_error` / `explain_run_error` (Rust) map word `pc` through `compiled.sourceMap` to the exact step path and label, and decode fixed/row inputs (`InvalidRunInputs`), runtime accounts (`AccountConstraintFailed`), CPI totals (`CpiAccountLimitExceeded`), and Lighthouse trailer indices (`InvalidPostCondition` / `PostConditionFailed`). Both TypeScript decoders accept `number` or `bigint`.

## Which program (and stack height) failed {#which-program-failed}

Called programs pass their custom errors through unchanged, and Anchor programs also start at `6000`. Worse, in a nested Ballista CPI (`height > 1`), the inner template has its own `sourceMap`!

`failedInvocation(logs)` tracks the full invoke stack and returns `{ program, height, invocation }`. Passing `{ logs, expectedHeight }` (default `expectedHeight = 1`) to `explainRunError` ensures:

1. A non-Ballista error returns `undefined` instead of misdecoding an Anchor error.
2. A deeper nested Ballista failure (`height > expectedHeight`) is reported as a nested failure instead of being misattributed to the outer template's `sourceMap`.

<<< @/../clients/js/examples/sdk/simulate-run.ts#simulate [TypeScript]

## Run events (`BEV2`) and template-attributed `OP_EMIT` {#run-events}

`BVM2` gives indexers and clients three ways to read outputs:

1. **`BEV2` run event (48 bytes, single slice):** Enabled with `emitEvent: true`. Logs `BEV2`, version `2`, `origin` (`0` = stored template, `1` = `RunInline`, `2` = `RunAsGrant`), batch `iterations`, `expanded` invokes reached, `executed` 64-bit bitmask, and 32-byte `origin_id` (`template` address if `0`, zeros if `1`, or `grant_pda` if `2` — letting indexers correlate grants even after `AUTO_CLOSE_ON_EXHAUST`).
2. **Attributed `OP_EMIT` (2 slices: `[origin, payload]`):** `step.emit` calls `sol_log_data(&[origin, bytes])`, where slice 0 is the **32-byte template address** (on `Run`/`RunChecked`), 6-byte ASCII **`"INLINE"`** (on `RunInline`), or **64-byte `template[32] || grant_pda[32]`** (on `RunAsGrant`), and slice 1 is your tagged payload (starting with a 4+ byte literal tag outside `"BEV"`). Because every `OP_EMIT` carries its own origin slice, indexers can attribute events accurately even if Solana's 10 KiB log cap truncates the trailing `BEV2` line or `AUTO_CLOSE_ON_EXHAUST` closes `grant_pda`.
3. **Return data (`step.setReturnData`):** Sets up to 1,024 bytes of program return data at the end of a run (at most once, outside loops, with no later CPI).

::: code-group

<<< @/../clients/js/examples/sdk/report-outputs.ts#template [Template]

<<< @/../clients/js/examples/sdk/simulate-run.ts#events [Read the logs]

<<< @/../clients/js/examples/sdk/simulate-run.ts#return-data [Read the return data]

:::

In TypeScript, `decodeBallistaProgramData(line.fields)` dispatches 1-slice `BEV2` events (`decodeRunEvent`) and 2-slice `OP_EMIT` records (`decodeEmitEvent`). In Rust, `line.ballista_output(&ballista_sdk::ID)` returns `BallistaOutput::RunEvent(RunEvent)` or `BallistaOutput::Emit(EmitEvent)`.

See [Output](/reference/language#output) and [Wire format](/reference/wire-format#run-event) for exact byte layouts.
