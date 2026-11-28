# Assertions and snapshots

Check live invariants with `step.require`, compare pre- and post-CPI state with `step.snapshot` and `expression.signedDelta`, and re-verify account layouts mid-run with `step.revalidateAccount`.

## Why snapshots exist

Account reads (`accountField` and `accountData`) are live: reading a balance before a CPI and again after it returns the before and after values. `step.snapshot(name, value)` (an alias for `step.let`) evaluates once and holds the value in a typed register for the rest of the run—costing zero accounts and zero rent.

- **Scoped:** Visible to steps after the binding; bindings inside a loop or `if` branch stay local to that block.
- **Reassignment:** Only carried variables inside loops and outer variables updated inside `step.if`/`else` can be updated via `step.assign`.

## Exact lamport delta

Require distinct sender and recipient slots, snapshot `sender`'s balance before transferring, and require the exact debit afterward.

::: code-group

<<< @/../clients/js/examples/docs/exact-lamport-delta.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/exact-lamport-delta.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#exact-lamport-delta [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#exact-lamport-delta [Rust · Run]

:::

## Exact signed deltas (`signedDelta`)

Unsigned subtraction (`before - after`) fails if an account gained balance instead of losing it. When a CPI can either credit or debit an account, use `expression.signedDelta(after, before, 'i64' | 'i128')` (`OP_SIGNED_DELTA`), which computes exact signed `after - before` cleanly:

```ts
step.snapshot('before', expression.accountData(account.fixed('vault'), 64, 'u64'));
// ... CPI that may credit or debit vault ...
step.let('delta', expression.signedDelta(expression.accountData(account.fixed('vault'), 64, 'u64'), expression.snapshot('before'), 'i128'));
step.require(expression.greaterThanOrEqual(expression.variable('delta'), expression.i128(-50_000n)), 'boundedNetLoss');
```

## Mid-run account revalidation (`revalidateAccount`)

If an untrusted CPI might close, resize, or change the owner/discriminator of an account between two steps, call `step.revalidateAccount(account.fixed('position'))` (`OP_REVALIDATE_ACCOUNT`) after the CPI. It re-runs the slot's full `AccountConstraint` v2 check (owner A/B, executable, `minDataLength`, discriminator) and fails with `AccountConstraintFailed` (`6023`) on mismatch.

## Token amount delta

SPL Token and Token-2022 accounts both store their `u64` balance at byte offset 64. See [Exact token debit](/examples/token-accounts#exact-token-debit) for the complete template:

```ts
step.snapshot('sourceBefore', expression.accountData(account.fixed('source'), 64, 'u64'));
tokenTransfer({ /* ... */ });
step.require(
  expression.equal(
    expression.accountData(account.fixed('source'), 64, 'u64'),
    expression.subtract(expression.snapshot('sourceBefore'), expression.input('amount')),
  ),
);
```

## Caller-side assertions (Lighthouse v2 trailers)

Snapshots inside a template are authored by the template creator. To enforce **caller-side** balance, debit, token-authority, owner, or data assertions on *any* template—even one you did not write—attach a [Lighthouse v2 post-condition trailer](/guide/inline-and-trailers) at run time.
