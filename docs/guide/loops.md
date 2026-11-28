# Loops & batching

`BVM2` supports two bounded loop forms, up to **8 non-nested loops** per template:

- **`step.forEach`** iterates over a caller-supplied **batch** of rows (`1..=16` accounts and `0..=8` row inputs per row).
- **`step.repeat`** repeats a block a runtime `u64` count of times up to a static `max` (`1..=255`).

Both loop kinds support **carried variables** with zero per-pass runtime snapshot copies (via static `carry_limit_*` register partitioning) and **`step.breakIf`** for early exit. External protocol calls in the examples below use marked stand-ins so every snippet compiles as written.

## How batch rows work

A template declares at most one `batch`: a row of **1 to 16 accounts** (`MAX_BATCH_STRIDE = 16`) plus up to **8 row inputs** repeated once per item.

The caller passes batch rows after fixed accounts and before any [account group](/guide/accounts-and-cpis#account-groups) members, and row inputs after fixed inputs. Ballista infers the row count from the trailing accounts: it must divide evenly by `stride` and sit between `minIterations` and `maxIterations`, with `fixed + stride * maxIterations <= 64`.

Row-input limits:

- Fixed + row input declarations `<= 32` (at most `8` row inputs).
- Total decoded values `fixed + maxIterations * rowInputs <= 256`.
- Total encoded `run_inputs` `<= 1,024` bytes (excluding any Lighthouse post-condition trailer).

Decoding failures report `InvalidRunInputs` (`6010`) with the exact fixed or row input index. `explainRunError` decodes both the row number and input name.

## Variable payroll {#variable-payroll}

Pay 1 to 30 recipients individual amounts using `batch.rowInputs` and `expression.rowInput('amount')`:

::: code-group

<<< @/../clients/js/examples/docs/row-amounts.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/row-amounts.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#row-amounts [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#row-amounts [Rust · Run]

:::

## Carrying state across rows {#carry-a-total-across-rows}

Loop-local variables reset every pass. To carry state across passes, define the variable before the loop, list it in `carry`, and update it with `step.assign`.

The compiler places carried variables below `carry_limit_*` in each typed bank (`w64`, `w128`, `pk`, `bytes`) and loop-local temporaries above `carry_limit_*`. The verifier enforces that every carried register keeps its pre-loop type (and `bytes` max length does not grow), so loops pay **zero snapshot memory and zero per-pass copy overhead**, even on early exit.

### Budgeted payroll

Track a running total across rows and revert if total payout exceeds `budget`:

::: code-group

<<< @/../clients/js/examples/docs/budgeted-payroll.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/budgeted-payroll.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#budgeted-payroll [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#budgeted-payroll [Rust · Run]

:::

### Waterfall until the money runs out {#waterfall-until-the-money-runs-out}

Pay creditors from a treasury in priority order, capping each payment by what remains above `reserve`:

::: code-group

<<< @/../clients/js/examples/docs/waterfall-until-the-money-runs-out.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/waterfall-until-the-money-runs-out.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#waterfall-until-the-money-runs-out [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#waterfall-until-the-money-runs-out [Rust · Run]

:::

`carry` passes `remaining` from row to row while `pay` starts fresh each pass. Once `remaining` reaches zero, `when` skips the remaining transfers. You can also exit the loop immediately with `step.breakIf`.

## Early exit with `step.breakIf` {#early-exit-with-step-breakif}

`step.breakIf(condition)` exits the enclosing `forEach` or `repeat` loop immediately when `condition` evaluates to `true`, including from inside a nested `step.if` block:

::: code-group

```ts [TypeScript]
step.forEach(
  [
    step.breakIf(expression.equal(expression.variable('remaining'), expression.u64(0))),
    // ... pay creditor and update carried `remaining`
  ],
  { carry: ['remaining'] },
);
```

```rust [Rust]
step::for_each()
    .step(step::break_if(var("remaining").eq(u64(0))))
    // ... pay creditor and update carried `remaining`
    .carry("remaining")
```

:::

Because carried registers stay partitioned below `carry_limit_*`, early exit leaves every carried variable intact with zero restore cost.

## Stride-two rows {#stride-two-rows}

Each row below carries two accounts: a recipient wallet and its [ATA](/reference/glossary#ata).

::: code-group

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#assert-create-then-transfer [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#assert-create-then-transfer [Rust · Run]

:::

## More batch patterns

### Consolidate only the funded accounts {#consolidate-only-the-funded-accounts}

Move the entire balance of each funded token account into one vault, skipping empty ones cleanly.

::: code-group

<<< @/../clients/js/examples/docs/consolidate-only-the-funded-accounts.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/consolidate-only-the-funded-accounts.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#consolidate-only-the-funded-accounts [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#consolidate-only-the-funded-accounts [Rust · Run]

:::

### Crank only the ripe entries {#crank-only-the-ripe-entries}

Settle only queue entries whose deadline has passed against the network clock at execution time.

::: code-group

<<< @/../clients/js/examples/docs/crank-only-the-ripe-entries.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/crank-only-the-ripe-entries.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#crank-only-the-ripe-entries [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#crank-only-the-ripe-entries [Rust · Run]

:::

### Distribute a runtime pot pro rata {#distribute-a-runtime-pot-pro-rata}

Split a vault's live surplus above `reserve` across holders by caller-supplied basis-point weights.

::: code-group

<<< @/../clients/js/examples/docs/distribute-a-runtime-pot-pro-rata.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/distribute-a-runtime-pot-pro-rata.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#distribute-a-runtime-pot-pro-rata [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#distribute-a-runtime-pot-pro-rata [Rust · Run]

:::

## Counted loops (`step.repeat`) {#crank-once-per-waiting-entry}

`step.repeat(count, steps, { max })` runs its body `count` times without batch rows. Here the template reads the live queue length and cranks up to 8 times.

::: code-group

<<< @/../clients/js/examples/docs/crank-once-per-waiting-entry.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/crank-once-per-waiting-entry.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#crank-once-per-waiting-entry [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#crank-once-per-waiting-entry [Rust · Run]

:::

- `count` is a `u64` evaluated once before the first pass (`0` skips the loop).
- `max` (`1..=255`) bounds the loop statically. Exceeding `max` at runtime fails with `LoopCountExceeded` (`6025`), so cap `count` with `min` when appropriate.
- Verification counts `max` passes toward both the 64-CPI ceiling and the `400,000` worst-case VM CU ceiling.
- `carry`, `step.breakIf`, and `expression.loopIndex()` (`0..count`) work identically in `forEach` and `repeat`. `account.iteration` and `expression.rowInput` are forbidden inside `repeat`.

## Rules and limits

- **Verified statically:** Up to 8 non-nested loops (`forEach` + `repeat`), else `InvalidLoop` (`6133`). Worst-case expanded CPIs `<= 64` and static worst-case VM CU `<= 400,000`.
- **Capped by Solana:** Transaction account lock limit (`64` accounts total) and instruction trace (`64` instructions including nested CPIs) often bind before Ballista's limits. See [Limits](/reference/limits#transaction-ceilings).
