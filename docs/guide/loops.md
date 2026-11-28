# Loops over rows and counts

`BVM2` supports two bounded loop forms—up to **8 non-nested loops** per template:

- **`step.forEach`** iterates over a caller-supplied [batch](/guide/batching) of rows (`account.iteration('name')` and `expression.rowInput('name')`).
- **`step.repeat`** repeats a block a runtime `u64` count of times up to a static `max` (`1..=255`).

Both loop kinds support **carried variables** (with zero per-pass runtime snapshot copies via static `carry_limit_*` register partitioning) and **`step.breakIf`** for early exit. Calls to external protocols in the examples below use marked stand-ins.

## Waterfall until the money runs out

Pay creditors from a treasury in priority order, capping each payment by what remains above `reserve`.

::: code-group

<<< @/../clients/js/examples/docs/waterfall-until-the-money-runs-out.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/waterfall-until-the-money-runs-out.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#waterfall-until-the-money-runs-out [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#waterfall-until-the-money-runs-out [Rust · Run]

:::

`carry` passes `remaining` from row to row while `pay` starts fresh each pass. Once `remaining` reaches zero, `when` skips the remaining transfers. You can also exit the loop immediately once `remaining == 0` with `step.breakIf` (below).

## Early exit with `step.breakIf` {#early-exit-with-step-breakif}

`step.breakIf(condition)` exits the enclosing `forEach` or `repeat` loop immediately when `condition` evaluates to `true`—including from inside a nested `step.if` block:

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

Because `BVM2` partitions carried registers (`0..carry_limit_*`) from loop-local scratch (`carry_limit_*..regs_*`), early exit leaves every carried variable valid with zero restore overhead.

## Consolidate only the funded accounts

Move the entire balance of each funded token account into one vault, skipping empty ones cleanly.

::: code-group

<<< @/../clients/js/examples/docs/consolidate-only-the-funded-accounts.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/consolidate-only-the-funded-accounts.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#consolidate-only-the-funded-accounts [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#consolidate-only-the-funded-accounts [Rust · Run]

:::

## Crank only the ripe entries

Settle only queue entries whose deadline has passed against the network clock at execution time.

::: code-group

<<< @/../clients/js/examples/docs/crank-only-the-ripe-entries.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/crank-only-the-ripe-entries.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#crank-only-the-ripe-entries [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#crank-only-the-ripe-entries [Rust · Run]

:::

## Distribute a runtime pot pro rata

Split a vault's live surplus above `reserve` across holders by caller-supplied basis-point weights.

::: code-group

<<< @/../clients/js/examples/docs/distribute-a-runtime-pot-pro-rata.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/distribute-a-runtime-pot-pro-rata.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#distribute-a-runtime-pot-pro-rata [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#distribute-a-runtime-pot-pro-rata [Rust · Run]

:::

## Crank once per waiting entry (`step.repeat`)

`step.repeat(count, steps, { max })` runs its body `count` times without batch rows. Here the template reads the live queue length and cranks up to 8 times.

::: code-group

<<< @/../clients/js/examples/docs/crank-once-per-waiting-entry.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/crank-once-per-waiting-entry.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#crank-once-per-waiting-entry [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#crank-once-per-waiting-entry [Rust · Run]

:::

- `count` is a `u64` evaluated once before the first pass (`0` skips the loop).
- `max` (`1..=255`) bounds the loop statically. Exceeding `max` at runtime fails with `LoopCountExceeded` (`6025`), so cap `count` with `min` when appropriate.
- Verification counts `max` passes toward both the 64-CPI ceiling and the 400,000 worst-case VM CU ceiling.
- `carry`, `step.breakIf`, and `expression.loopIndex()` (`0..count`) work identically in `forEach` and `repeat`. `account.iteration` and `expression.rowInput` are forbidden inside `repeat`.
