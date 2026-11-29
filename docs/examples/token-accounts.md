# Token-account patterns

Templates that create, pay into, close, and check SPL Token accounts. An [ATA](/reference/glossary#ata) (associated token account) is the standard token account for a wallet and mint. Each recipe shows the template and the code that runs it in TypeScript and Rust.

Most of these can also run as plain instructions in one transaction. Templates earn their place when they read a balance or flag during execution (as in [forward the whole token balance](/guide/expressions#forward-the-whole-token-balance) and [consolidate only the funded accounts](/guide/loops#consolidate-only-the-funded-accounts)), or when a signer wants static verification before signing.

Some recipes read a token account's balance directly from its data. In both SPL Token and Token-2022, `amount` is a little-endian `u64` at byte offset 64 of the 165-byte base layout. Whenever a template reads raw account bytes, pin the token program's address and constrain each token account's owner and minimum data length (`165`). In `BVM2`, `AccountConstraint` v2 accepts up to two owner pins (`owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES]`) when a workflow supports both token programs. A 355-byte SPL Token multisig still passes `minDataLength: 165`; a token transfer rejects it, but if no transfer runs against that account, require the length to be exactly 165. See [what a pin proves](/guide/trust-model#pins).

## Assert, create, then transfer

For each recipient, derive and check their ATA address, create it if missing, then transfer `amount` tokens to it. An ATA is a [PDA](/reference/glossary#pda) of the Associated Token Account program derived from `(owner, tokenProgram, mint)`. `assertAta` derives that address and fails the run if the passed account does not match. Any failure reverts the entire run.

Each recipient forms one row of a batch: two accounts, the recipient's wallet and its ATA. `step.forEach` runs the three steps once per row.

::: code-group

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/assert-create-then-transfer.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#assert-create-then-transfer [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#assert-create-then-transfer [Rust · Run]

:::

## Existing-account token payroll

Send the same token amount to up to 32 existing token accounts. Each destination must be owned by the Token Program and be at least 165 bytes long. A Token multisig passes both checks, but the SPL Token transfer rejects it.

::: code-group

<<< @/../clients/js/examples/docs/existing-account-token-payroll.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/existing-account-token-payroll.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#existing-account-token-payroll [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#existing-account-token-payroll [Rust · Run]

:::

## Conditional ATA setup

Create an ATA only if it does not exist yet. `ensureAssociatedTokenAccount` calls the ATA program's `Create` instruction with a `when` guard that checks whether the account is empty, so repeat runs skip the call instead of failing. It uses `Create` rather than `CreateIdempotent` to demonstrate conditional CPI execution; in a plain transaction, `CreateIdempotent` does the same job without a template.

::: code-group

<<< @/../clients/js/examples/docs/conditional-ata-setup.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/conditional-ata-setup.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#conditional-ata-setup [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#conditional-ata-setup [Rust · Run]

:::

## Close empty token accounts

For each token account in the batch, read its `u64` balance at byte offset 64 and invoke SPL Token's `CloseAccount` only if the balance is zero. Funded accounts are skipped, so a single non-empty account does not revert the batch. Closing an account returns its rent to `rentDestination`.

::: code-group

<<< @/../clients/js/examples/docs/close-empty-token-accounts.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/close-empty-token-accounts.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#close-empty-token-accounts [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#close-empty-token-accounts [Rust · Run]

:::

## Exact token debit

Transfer tokens, then verify that the source balance dropped by exactly `amount`. The template snapshots the balance before the transfer and checks the post-transfer balance; any unexpected fee or mismatch reverts the entire run.

::: code-group

<<< @/../clients/js/examples/docs/exact-token-debit.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/exact-token-debit.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#exact-token-debit [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#exact-token-debit [Rust · Run]

:::
