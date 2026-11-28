<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
</script>

# Errors & events

How to decode Ballista error codes, separate outer vs nested failures, and parse `BEV2` run events and 2-slice `OP_EMIT` logs. [Error codes](/reference/errors) lists all {{ facts.totalErrorCount }} codes ({{ facts.runtimeErrorCount }} runtime, {{ facts.verifierErrorCount }} verifier).

## Decoding errors

Every Ballista custom error packs `kind | (context << 16)`:

- **Low 16 bits (`kind`):** `6000..=6051` for runtime errors, `6100..=6138` for verifier errors.
- **High 16 bits (`context`):** For VM execution errors (including `BoundParamsOutOfRange`, `GrantStateOutOfBounds`, `InvalidDutchBounty`, and opcode-level `GrantRequired`), the word program counter (`pc`) in the 4-byte-aligned code stream. For `VaultPolicyNotEligible` (`6138`), the missing `CAP_VAULT_ELIGIBLE` bitmask. For six runtime errors, an account index, fixed/row input index, CPI account total, or post-condition index (`0..15` or `0xFFFF`).

::: code-group

<<< @/../clients/js/examples/sdk/decode-errors.ts#decode [TypeScript]

<<< @/../clients/rust/examples/docs_errors.rs#decode [Rust]

:::

`explainRunError` (TypeScript) and `compiled.explain_error` / `explain_run_error` (Rust) map word `pc` through `compiled.sourceMap` to the exact step path and label. They also decode fixed/row inputs (`InvalidRunInputs`), runtime accounts (`AccountConstraintFailed`), CPI totals (`CpiAccountLimitExceeded`), Lighthouse trailer indices (`InvalidPostCondition` / `PostConditionFailed`), and missing vault capabilities (`VaultPolicyNotEligible`). Both TypeScript decoders accept `number` or `bigint`.

## Which program (and stack height) failed {#which-program-failed}

Called programs pass their custom errors through unchanged, and Anchor programs also start at `6000`. In a nested Ballista CPI (`height > 1`), the inner template also has its own `sourceMap`.

`failedInvocation(logs)` tracks the invoke stack and returns `{ program, height, invocation }`. Passing `{ logs, expectedHeight }` (default `1`) to `explainRunError` ensures:

1. A non-Ballista error returns `undefined` instead of misdecoding an Anchor error.
2. A deeper nested Ballista failure (`height > expectedHeight`) is reported as a nested failure instead of being mapped through the outer template's `sourceMap`.

<<< @/../clients/js/examples/sdk/simulate-run.ts#simulate [TypeScript]

## Run events (`BEV2`) and attributed `OP_EMIT` {#run-events}

Indexers and clients have three ways to read run outputs:

1. **`BEV2` run event (48 bytes, single slice):** Enabled with `emitEvent: true`. Logs `BEV2`, version `2`, `origin` (`0` = stored template, `1` = `RunInline`, `2` = `RunAsGrant`), batch `iterations`, `expanded` invokes reached, `executed` 64-bit bitmask, and 32-byte `origin_id` (`template` address if `0`, zeros if `1`, or `grant_pda` if `2`, letting indexers correlate grants even after `AUTO_CLOSE_ON_EXHAUST`).
2. **Attributed `OP_EMIT` (2 slices: `[origin, payload]`):** `step.emit` calls `sol_log_data(&[origin, bytes])`. Slice 0 is the 32-byte template address (`Run`/`RunChecked`), 6-byte ASCII `"INLINE"` (`RunInline`), or 64-byte `template[32] || grant_pda[32]` (`RunAsGrant`). Slice 1 is your tagged payload (starting with a 4+ byte literal tag outside `"BEV"`). Because every `OP_EMIT` carries its own origin slice, indexers attribute events accurately even if Solana's 10 KiB log cap truncates the trailing `BEV2` line.
3. **Return data (`step.setReturnData`):** Sets up to `1,024 B` of program return data at the end of a run (at most once per path, outside loops, with no later CPI).

::: code-group

<<< @/../clients/js/examples/sdk/report-outputs.ts#template [Template]

<<< @/../clients/js/examples/sdk/simulate-run.ts#events [Read the logs]

<<< @/../clients/js/examples/sdk/simulate-run.ts#return-data [Read the return data]

:::

In TypeScript, `decodeBallistaProgramData(line.fields)` dispatches 1-slice `BEV2` events (`decodeRunEvent`) and 2-slice `OP_EMIT` records (`decodeEmitEvent`). In Rust, `line.ballista_output(&ballista_sdk::ID)` returns `BallistaOutput::RunEvent(RunEvent)` or `BallistaOutput::Emit(EmitEvent)`.

See [Output](/reference/language#output) and [Wire format](/reference/wire-format#run-event) for exact byte layouts.
