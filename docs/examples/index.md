# Examples

Complete `BVM2` templates you can copy, grouped by what they do. Each recipe shows the template and the code that runs it in TypeScript and Rust. Every flagship template compiles below the 959-byte single-transaction upload limit.

New to Ballista? [Getting started](/guide/getting-started) walks through one template from definition to a run. To see what a template can do that a plain transaction can't, read the guide pages on [runtime values](/guide/runtime-values), [conditional execution](/guide/conditional), [loops](/guide/loops), [guardrails](/guide/guardrails), and [inline runs with post-condition trailers](/guide/inline-and-trailers). You can also inspect or modify built-in examples visually in [Ballista Studio](/guide/studio).

The **Plain transaction?** column below says whether you can achieve the same result without Ballista:

- **Yes**: ordinary instructions in one transaction do the same thing. A template adds a single instruction, on-chain static verification, a readable [Capability Manifest](/guide/capabilities), and optional zero-rent [`RunInline`](/guide/inline-and-trailers) execution.
- **Yes, weaker**: you can send the same instructions, but an invariant the template enforces on chain is left to whoever builds the transaction.
- **No**: no plain transaction can express it, because a branch, amount, or guard depends on account state read while the transaction runs.

## Protocol templates {#live-protocols}

[Twelve flagship protocol templates](/examples/protocols/) integrate Jupiter, Kamino, Orca, pump.fun, and Pyth, or settle a trade against an off-chain Ed25519 quote. Every template fits in **526–920 bytes** (one upload transaction), pins Anchor discriminators and dual `[SPL Token, Token-2022]` owners natively, and guards forwarded account groups with `guardSignerGroup`.

They run locally in LiteSVM against protocol programs and accounts copied from mainnet. `BVM2` is a pre-release devnet/localnet build (`BLSTAm...`), unaudited, and not yet deployed to mainnet.

## Composition

Templates that call other programs in sequence, with runtime checks between calls, or compose reusable modules at compile time with zero extra CPI frames. Your client still finds routes, quotes, and accounts; the template locks in the call order and invariants.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Swap then deposit](/examples/composition#swap-then-deposit) | Swap, require a minimum output, then deposit | Yes, weaker |
| [Claim then distribute](/examples/composition#claim-then-distribute) | Claim rewards once, then pay each recipient the same amount | Yes |
| [Fallback route](/examples/composition#primary-or-fallback-route) | Run one of two routes based on a runtime condition | Yes, weaker |
| [Time-gated governance](/examples/composition#time-gated-governance-execution) | Execute only once a proposal is approved and its timelock has passed | No |
| [Keeper crank](/examples/composition#bounded-keeper-crank) | Run the same maintenance instruction across many accounts | Yes |
| [Compile-time module inlining](/examples/composition#compile-time-module-inlining) | Reuse sub-workflows inside one template with zero extra CPI frames | No |
| [Run another template](/examples/composition#run-another-template) | Invoke another template via CPI and read its return data | No |

## Payments

Templates that pay out SOL with enforced split math, deadlines, and reserve floors.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Revenue split](/examples/payments#basis-point-revenue-split) | Split an amount by basis points, losing nothing to rounding | Yes, weaker |
| [Weighted rewards](/examples/payments#index-weighted-rewards) | Pay the first recipient `1 × base`, the second `2 × base`, and so on | Yes, weaker |
| [Deadline refund](/examples/payments#deadline-refund) | Refund only at or before a deadline | Yes, weaker |
| [Reserve-preserving sweep](/examples/payments#reserve-preserving-sweep) | Move SOL up to a cap without dropping below a reserve | Yes, weaker |

## Token accounts

Templates that create, pay into, close, and check SPL Token and Token-2022 accounts. An [ATA](/reference/glossary#ata) (associated token account) is the standard token account for a given wallet and mint.

| Recipe | What it does | Plain transaction? |
| --- | --- | --- |
| [Create then transfer](/examples/token-accounts#assert-create-then-transfer) | Check each recipient's ATA address, create it if missing, then pay | Yes |
| [Token payroll](/examples/token-accounts#existing-account-token-payroll) | Pay many existing token accounts | Yes |
| [Conditional ATA setup](/examples/token-accounts#conditional-ata-setup) | Create an ATA only if it doesn't exist yet | Yes |
| [Close empty accounts](/examples/token-accounts#close-empty-token-accounts) | Close each account whose balance is zero | Yes, weaker |
| [Exact token debit](/examples/token-accounts#exact-token-debit) | Check that the transfer debited exactly the stated amount | Yes, weaker |
