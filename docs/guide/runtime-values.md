# Amounts read at run time

A plain Solana transaction fixes its instruction data when it is signed, so every amount must be known in advance. Many real workflows depend on amounts that only exist at execution time: a live balance to sweep, a swap's actual output, or a deposit split.

A `BVM2` template reads live account data—or captures CPI return data with `step.captureReturnData`—and passes those computed values directly into the next CPI. [Getting started](/guide/getting-started) sweeps a SOL vault above a reserve; this page forwards a full token balance and splits incoming SOL.

Where examples call external protocols, they use marked stand-ins so every snippet compiles and verifies as written.

## Forward the whole token balance

Move an SPL Token account's entire live balance to another token account.

::: code-group

<<< @/../clients/js/examples/docs/forward-the-whole-token-balance.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/forward-the-whole-token-balance.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#forward-the-whole-token-balance [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#forward-the-whole-token-balance [Rust · Run]

:::

`accountData` reads the `u64` token amount at byte offset 64. To accept **both** SPL Token and Token-2022 accounts in one slot without `unsafeUnpinned`, use a `BVM2` 2-owner pin: `owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES]`. For Anchor accounts, pin the 8-byte struct discriminator via `discriminator: anchorAccountDiscriminator('MyAccount')` so two structs owned by the same program can never be confused. See [Pins](/guide/trust-model#pins).

::: tip Finding a field's offset
Add up the byte widths of the fields before it in the program's struct. An SPL Token / Token-2022 account starts with a 32-byte mint and a 32-byte owner, placing `amount` (`u64`) at offset 64. Anchor accounts place an 8-byte discriminator at offset `0..8`, so the first struct field starts at offset 8.
:::

## Split what arrived

Send a basis-point share of a vault's surplus above `reserve` to a partner and the exact remainder to a treasury.

::: code-group

<<< @/../clients/js/examples/docs/split-what-arrived.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/split-what-arrived.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#split-what-arrived [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#split-what-arrived [Rust · Run]

:::

Integer division rounds the partner's share down, and the treasury receives `distributable - partnerShare` so rounding never strands a lamport.
