# Conditional calls and `if`/`else` branches

Plain Solana transactions fail atomically if any instruction errors, and preflight state can change before landing. `BVM2` gives templates two ways to branch on live chain state:

- **`when` on `step.invoke`:** skip a single CPI cleanly without failing the transaction.
- **`step.if(condition, thenSteps, elseSteps?)`:** structured multi-step `if`/`else` branching (up to depth 4) where non-taken branches never execute—so division, casts, `powerOfTen`, or CPIs inside the skipped branch cannot fail or spend compute.

## Structured `if` / `else` branching

Use `step.if` whenever an entire block of steps—or an expression that would overflow on the opposite case—should run only when a condition holds. For example, [Swap checked against an oracle](/examples/protocols/jupiter-oracle-swap) branches on the sign of `scale` so only one `powerOfTen` executes:

::: code-group

```ts [TypeScript]
step.if(
  expression.greaterThanOrEqual(expression.variable('scale'), expression.i64(0)),
  [
    step.assign(
      'scaled',
      expression.multiply(
        expression.variable('scaled'),
        expression.powerOfTen(expression.cast('u64', expression.variable('scale'))),
      ),
    ),
  ],
  [
    step.assign(
      'scaled',
      expression.divide(
        expression.variable('scaled'),
        expression.powerOfTen(expression.cast('u64', expression.neg(expression.variable('scale')))),
      ),
    ),
  ],
  'scaleByDecimals',
);
```

```rust [Rust]
step::if_else(
    var("scale").gte(i64(0)),
    [step::assign(
        "scaled",
        var("scaled") * power_of_ten(var("scale").cast_u64()),
    )],
    [step::assign(
        "scaled",
        var("scaled") / power_of_ten(neg(var("scale")).cast_u64()),
    )],
)
.label("scaleByDecimals")
```

:::

**Rules for `step.if`:**
- Nest up to **4 levels deep** (`MAX_IF_DEPTH = 4`), including inside `forEach` or `repeat` loops.
- Both `then` and optional `else` bodies must contain at least one step.
- Static worst-case CPIs and worst-case VM CU take `max(then, else)` rather than summing both branches.
- Variables bound inside a branch stay scoped to that branch; use `step.assign` to update an outer variable (keeping the exact same type).
- `step.setReturnData` may run on at most one path, outside loops, with no later `invoke`.
- **Signing transparency:** If a branch condition depends on `OP_CLOCK`, the template clears `CAP_NO_CLOCK_BRANCH` in its [`CapabilityManifest`](/guide/capabilities) so wallets can spot time-dependent execution paths.

## Conditional CPIs (`when`)

When you only need to guard one call, `when` is more compact than a full `step.if` block. It works on `step.invoke` and on helpers like `systemTransfer` and `ensureAssociatedTokenAccount`. The four examples below use marked stand-ins for external protocols.

### Claim only when there is something

Call a protocol's claim instruction only when its rewards account shows a pending amount above zero.

::: code-group

<<< @/../clients/js/examples/docs/claim-only-when-there-is-something.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/claim-only-when-there-is-something.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#claim-only-when-there-is-something [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#claim-only-when-there-is-something [Rust · Run]

:::

With `when`, an empty epoch is a clean no-op instead of reverting the whole transaction.

### Liquidate only when unhealthy

Liquidate a lending position only when its live health sits below `threshold`.

::: code-group

<<< @/../clients/js/examples/docs/liquidate-only-when-unhealthy.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/liquidate-only-when-unhealthy.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#liquidate-only-when-unhealthy [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#liquidate-only-when-unhealthy [Rust · Run]

:::

If another keeper liquidated the position first, the call skips cleanly so any other work in the transaction still lands.

### Top up to a target

Bring a bot's balance up to `target` [lamports](/reference/glossary#lamports) from a funder, skipping the transfer if the bot already holds enough.

::: code-group

<<< @/../clients/js/examples/docs/top-up-to-a-target.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/top-up-to-a-target.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#top-up-to-a-target [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#top-up-to-a-target [Rust · Run]

:::

Note why the amount uses `min`: arguments to `step.invoke` evaluate before `when` is checked. Use `step.if` when you want the argument computation itself skipped on the false path.

### Initialize only if missing

Create an account only when it holds no data yet (`isEmpty`).

::: code-group

<<< @/../clients/js/examples/docs/initialize-only-if-missing.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/initialize-only-if-missing.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#initialize-only-if-missing [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#initialize-only-if-missing [Rust · Run]

:::

## Choosing between `select`, `when`, and `step.if`

| Construct | Evaluates skipped side? | Best for |
| --- | --- | --- |
| `expression.select(cond, a, b)` | **Yes** (eager) | Choosing between two safe, already-valid values |
| `step.invoke({ ..., when })` | Evaluates CPI args, skips CPI | Guarding one optional call (e.g., `ensureAssociatedTokenAccount`) |
| `step.if(cond, then, else?)` | **No** (lazy) | Skipping multi-step blocks, `emit`, `captureReturnData`, or math/casts that would fail on the other path |

After a conditional call, capture its return data inside the same `step.if` branch (`step.captureReturnData`), not after an unguarded `when` where the CPI might have been skipped.
