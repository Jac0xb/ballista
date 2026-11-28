# Protocol composition

Templates that call multiple programs in sequence with runtime checks between calls, inline reusable sub-workflows at compile time, or invoke another template over CPI. Ballista works with any Solana program. Your client still finds routes, quotes, and accounts; the template fixes the call order and invariants.

Each external call is a [CPI](/reference/glossary#cpi) issued with `step.invoke`. Every recipe shows the template and run code in TypeScript and Rust. So that the snippets compile and execute as written, protocol calls use marked stand-ins (the System program and its Transfer data); replace them with your target protocols.

## Swap then deposit

Swap, check how many tokens actually arrived, then deposit. Your client builds the instruction data for both calls. Between them, the template requires `receivedTokens` to grow by at least `minimumOut`; if not, the deposit never runs and the entire transaction reverts. Here the deposit amount is fixed by the client's input. To forward the exact runtime swap output into the deposit call, see [Deposit what a swap produced](/examples/protocols/jupiter-deposit).

::: code-group

<<< @/../clients/js/examples/docs/swap-then-deposit.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/swap-then-deposit.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#swap-then-deposit [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#swap-then-deposit [Rust · Run]

:::

## Claim then distribute

Claim rewards into a treasury token account, then transfer the same amount to every recipient in a batch. The claim runs once before the loop; the transfer runs once per row.

::: code-group

<<< @/../clients/js/examples/docs/claim-then-distribute.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/claim-then-distribute.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#claim-then-distribute [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#claim-then-distribute [Rust · Run]

:::

## Primary or fallback route

Include two routes behind opposite conditions so each run invokes exactly one route, selected by `usePrimary`. You can also write multi-step branches with [`step.if(cond, thenSteps, elseSteps)`](/guide/expressions#structured-if-else-branching) so skipped branches execute zero instructions.

::: code-group

<<< @/../clients/js/examples/docs/primary-or-fallback-route.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/primary-or-fallback-route.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#primary-or-fallback-route [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#primary-or-fallback-route [Rust · Run]

:::

## Time-gated governance execution

Execute a governance instruction only if the proposal account marks it approved and its execution timestamp has passed. The template reads both fields during execution, then forwards the execute instruction your client supplied. Replace `APPROVED_OFFSET` and `TIME_OFFSET` with the offsets from your governance program's proposal layout, and pin the proposal account's owner and Anchor discriminator.

::: code-group

<<< @/../clients/js/examples/docs/time-gated-governance-execution.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/time-gated-governance-execution.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#time-gated-governance-execution [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#time-gated-governance-execution [Rust · Run]

:::

## Bounded keeper crank

Invoke the same maintenance instruction (a crank) once for each `(market, queue)` row in a batch. A keeper signs each call and is declared once outside the batch. Ballista holds no authority over any account.

::: code-group

<<< @/../clients/js/examples/docs/bounded-keeper-crank.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/bounded-keeper-crank.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#bounded-keeper-crank [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#bounded-keeper-crank [Rust · Run]

:::

Ballista does not schedule runs. A user, bot, or keeper network decides when to submit each transaction.

## Compile-time module inlining {#compile-time-module-inlining}

Prefer compile-time composition (`defineModule` + `step.inline`) over nested CPI runs whenever both sub-workflows belong to the same authoring pipeline. The compiler expands each module directly into the caller's `BVM2` bytecode with hygienic variable renaming, account/input rebinding, and output wiring:

- **Zero extra SVM CPI frames.** Inlined modules execute in frame 1 right beside the outer template, leaving the full remaining call-depth budget for deep protocols like Jupiter or Kamino.
- **Zero extra template accounts.** You deploy one self-contained template instead of uploading and coordinating multiple on-chain template accounts.
- **Zero nested CPI overhead.** Inlined data passes directly through typed `BVM2` registers rather than through `set_return_data` and a Ballista CPI boundary.

For example, the split-sell-and-payout scenario in `fixtures/protocol-scenarios.json` compiles as a single flat 1,049-byte template (`inlinedSplitSellPayout`) using `step.inline`, avoiding the extra CPI frame that `nestedSplitSellPayout` consumes. See [Compile-time module composition](/guide/accounts-and-cpis#compile-time-composition) for full TypeScript and Rust module definitions.

## Run another template

When you need to compose with an independently deployed template (or keep separate register, bytecode, and 64-CPI budgets), a template can invoke Ballista's `Run` instruction via CPI and capture what the inner run returns.

Here the inner template swaps, requires a minimum output, and publishes the amount with `step.setReturnData`. The outer template invokes Ballista (`[INSTRUCTION_RUN, 0]` followed by encoded inner inputs), captures the bytes with `step.captureReturnData('innerReturn', { expectedProgram: account.fixed('ballista') })`, parses the `u64` via `expression.readBytes`, and deposits that exact amount.

The inner template:

::: code-group

<<< @/../clients/js/examples/docs/swap-and-return-what-arrived.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/docs_templates.rs#swap-and-return-what-arrived [Rust · Template]

:::

The outer template, and its run:

::: code-group

<<< @/../clients/js/examples/docs/nested-swap-then-deposit.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/nested-swap-then-deposit.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#nested-swap-then-deposit [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#nested-swap-then-deposit [Rust · Run]

:::

- **Pin an `IMMUTABLE` inner template (or use `RunChecked`).** Return data proves only that Ballista set it, not which template ran. Because `BVM2` templates are closable by default, finalize the inner template with `IMMUTABLE` before pinning its address, or call `RunChecked` (`INSTRUCTION_RUN_CHECKED`) with the inner template's expected `content_hash` so a closed-and-recreated template cannot swap out its bytecode.
- **Pass the inner run's accounts in order:** the inner template account first, followed by its declared accounts in declaration order. Any signer the inner template requires must also be declared as a signer on the outer template.
- **Capture return data immediately after the CPI.** `step.captureReturnData` calls `sol_get_return_data`, checks that `expectedProgram` matches the setter, and copies the bytes into a typed bytes register. Later CPIs overwrite the runtime return-data buffer, so capture before making another call. See [output rules](/reference/language#output).
- **Budget the extra call frame.** The inner Ballista run executes at frame 2, so its own CPIs start at frame 3 of Solana's [5-frame call depth](/reference/limits#call-depth), and every call counts toward the transaction's [instruction trace](/reference/limits#instruction-trace). When frame depth matters, prefer [compile-time module inlining](#compile-time-module-inlining).
