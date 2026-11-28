# Payment patterns

Templates that pay out SOL: a revenue split, weighted rewards, a deadline refund, and a reserve-preserving sweep. Each example shows the template and the code that runs it in TypeScript and Rust.

::: warning Batching alone is not a reason
A plain transaction can already send multiple transfers. Templates earn their place when an amount, guard, or branch depends on state read while the transaction runs—see [runtime values](/guide/runtime-values) and [loops](/guide/loops)—or when a wallet or multisig policy pins a reviewed workflow via [`RunChecked`](/guide/capabilities).
:::

## Basis-point revenue split

Split `total` [lamports](/reference/glossary#lamports) between a partner and a treasury. `partnerBps` is the partner's share in basis points (hundredths of a percent, so 10,000 is 100%). The template rejects any share above 10,000, pays the partner `total × partnerBps / 10,000` rounded down, and pays the treasury `total` minus that share. Subtracting guarantees rounding cannot create or drop lamports.

::: code-group

<<< @/../clients/js/examples/docs/basis-point-revenue-split.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/basis-point-revenue-split.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#basis-point-revenue-split [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#basis-point-revenue-split [Rust · Run]

:::

## Index-weighted rewards

Pay each recipient a multiple of `base` determined by its row position: the first gets `1 × base`, the second `2 × base`, and so on. `expression.loopIndex()` returns the current zero-based row index.

::: code-group

<<< @/../clients/js/examples/docs/index-weighted-rewards.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/index-weighted-rewards.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#index-weighted-rewards [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#index-weighted-rewards [Rust · Run]

:::

## Deadline refund

Refund `refundAmount` lamports to the customer only if the run executes at or before `deadline` (a Unix timestamp). After the deadline, the `when` guard skips the transfer and the run still succeeds.

::: code-group

<<< @/../clients/js/examples/docs/deadline-refund.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/deadline-refund.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#deadline-refund [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#deadline-refund [Rust · Run]

:::

::: warning Authorization
Ballista holds no custody or authority over an escrow. `escrowAuthority` must sign the transaction itself. If funds sit inside an escrow program, that program must authorize the release under its own rules.
:::

## Reserve-preserving sweep

Move up to `cap` lamports from `payer` to `vault` without letting `payer` fall below `reserve`. The template snapshots the starting balance, fails if it is already below `reserve`, transfers the smaller of `cap` and `balance − reserve`, and verifies that the final balance remains at least `reserve`.

::: code-group

<<< @/../clients/js/examples/docs/reserve-preserving-sweep.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/reserve-preserving-sweep.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#reserve-preserving-sweep [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#reserve-preserving-sweep [Rust · Run]

:::

::: tip Allowing specific callers or per-caller caps without rent
`BVM2` replaced permanent rent-bearing registries with stateless SHA-256 Merkle allowlists (`OP_SHA256` + `OP_VERIFY_MERKLE`). To gate payments or enforce per-caller spend ceilings with zero on-chain rent, see [Stateless Merkle allowlists](/guide/merkle-allowlists) and [Allowlisted capped swaps](/examples/protocols/daily-cap).
:::
