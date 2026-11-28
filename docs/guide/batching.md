# Batch execution

A template can declare one batch: a row of **1 to 16 accounts** (`MAX_BATCH_STRIDE = 16`, raised from 8 to fit multi-account DeFi calls like `pump.fun` `buy_v2`) plus up to **8 row inputs** repeated once per item. `step.forEach` runs its body once per row.

The caller passes batch rows after fixed accounts and before any [account group](/guide/accounts-and-cpis#account-groups) members, and row inputs after fixed inputs. Ballista infers the row count from the remaining accounts: it must divide evenly by `stride` and sit between `minIterations` and `maxIterations`, with `fixed + stride * maxIterations <= 64`.

## Variable payroll

Pay 1 to 30 recipients individual amounts using `batch.rowInputs` and `expression.rowInput('amount')`:

::: code-group

<<< @/../clients/js/examples/docs/row-amounts.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/row-amounts.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#row-amounts [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#row-amounts [Rust · Run]

:::

Row-input limits:
- Fixed + row input declarations `<= 32` (at most `8` row inputs).
- Total decoded values `fixed + maxIterations * rowInputs <= 256`.
- Total encoded `run_inputs` `<= 1,024` bytes (excluding any optional Lighthouse post-condition trailer).

Decoding failures report `InvalidRunInputs` (`6010`) with the exact fixed or row input index (`explainRunError` decodes both the row number and input name).

## Carry a total across rows (zero-snapshot partitioning)

Loop-local variables reset every row. To carry state across rows—such as a running total checked against `budget`—define the variable before the loop, list it in `carry`, and update it with `step.assign`:

::: code-group

<<< @/../clients/js/examples/docs/budgeted-payroll.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/budgeted-payroll.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#budgeted-payroll [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#budgeted-payroll [Rust · Run]

:::

In `BVM2`, the compiler places carried variables below `carry_limit_*` in each typed bank (`w64`, `w128`, `pk`, `bytes`) and loop-local temporaries above `carry_limit_*`. The verifier enforces that every carried register keeps its pre-loop type (and `bytes` `max_len <= pre_loop_max_len`), eliminating `BVM1`'s 2.5 KiB loop snapshot and per-pass memcpy completely—even when exiting early with [`step.breakIf`](/guide/loops#early-exit-with-step-breakif).

## Stride-two rows

Each row below carries two accounts: a recipient wallet and its [ATA](/reference/glossary#ata).

::: code-group

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#assert-create-then-transfer [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#assert-create-then-transfer [Rust · Run]

:::

## Rules and limits

- **Verified statically:** Up to 8 non-nested loops (`forEach` + `repeat`), else `InvalidLoop` (`6133`). Worst-case expanded CPIs `<= 64` and static worst-case VM CU `<= 400,000`.
- **Capped by Solana:** Transaction account lock limit (`64` accounts total) and instruction trace (`64` instructions including nested CPIs) often bind before Ballista's limits. See [Limits](/reference/limits#transaction-ceilings).
