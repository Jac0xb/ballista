# Settle at a signed quote

<p class="protocol-line">Ed25519 · Instructions sysvar · SPL Token</p>

**Status:** Pre-release `BVM2` build (devnet/localnet only, unaudited). Compiles to **802 bytes** (down from 1,362 B in `BVM1`—uploads in one transaction!). Tested locally in [LiteSVM](https://github.com/LiteSVM/litesvm) against mainnet Token program/mints with Solana's Ed25519 precompile, and in Mollusk (`tests/ballista/`).

**Reference cost (`BVM1` LiteSVM baseline):** Ballista took 8,733 of 8,892 [compute units](/reference/glossary#compute-units); the two token transfers took the rest. Ballista charges no fee; see [what it costs](/guide/why-ballista#cost).

## What it does

Settles an RFQ trade against a 128-byte quote the maker signed off chain, enforcing price, max size, taker identity, mints, expiry, and distinct payment accounts on chain.

The maker signs the quote off chain and hands it to the taker. Settling transfers the maker's tokens, so the maker's signing service co-signs the transaction. Because this template enforces every quote term on chain, the maker's co-signer only needs to confirm that the transaction invokes this verified template (for example via [`RunChecked`](/guide/capabilities)) and nothing else that spends the maker's accounts.

The 128-byte quote layout (little-endian integers, 32-byte keys):

- `0..8`: domain tag `BLSTQT01`
- `8..16`: `price` (`u64`, 6 decimals—`1_000_000` = 1 quote base unit per base unit)
- `16..24`: `maxAmount` (`u64`)
- `24..32`: `expiry` (`i64` Unix timestamp)
- `32..64`: `taker` pubkey
- `64..96`: `baseMint` pubkey (maker delivers)
- `96..128`: `quoteMint` pubkey (taker pays)

Using Solana's Ed25519 precompile and the Instructions sysvar, the template checks in order:

1. the instruction immediately before the run is the Ed25519 precompile (`quoteInstructionIndex`, `quoteIsEd25519`);
2. it carries one self-contained signature over 128 bytes (`quoteIsOneSelfContainedSignature`) signed by `maker` (`quoteIsBySigner`);
3. the message begins with `BLSTQT01` (`quoteIsTagged`), has not expired (`quoteHasNotExpired`), names the signing `taker` (`quoteIsForThisTaker`), and bounds `amount <= maxAmount` (`withinTheQuotedSize`);
4. `takerQuoteAccount` holds `quoteMint` (`paysInTheQuotedMint`), `makerBaseAccount` holds `baseMint` (`deliversTheQuotedMint`), and `makerQuoteAccount` belongs to `maker` (`paymentReachesTheMaker`);
5. **`takerQuoteAccount != makerQuoteAccount` (`distinctQuoteAccounts`)**—added in `BVM2` to block self-transfer payment bypasses when `taker` is delegated on `makerQuoteAccount` or accounts alias.

It then computes `payment = ceil(amount × price / 1_000_000)` (rounding up in the maker's favor) and runs two SPL Token transfers: `taker` pays `payment` to `maker`, and `maker` delivers `amount` to `taker`.

::: warning Quotes are stateless and can settle more than once before expiry
This template keeps zero on-chain state, so it cannot track filled amounts or spent nonces across transactions. Until `expiry`, a quote can settle again unless the maker's co-signer tracks spent quote IDs and refuses to co-sign duplicates (or you combine settlement with an external replay-protection program).
:::

## Template

::: code-group

<<< @/../clients/js/examples/protocols/signed-quote-settlement.ts#template [TypeScript · Template]

<<< @/../clients/rust/examples/protocol_templates.rs#signed-quote [Rust · Template]

<<< @/../clients/js/examples/protocols/run/signed-quote.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/protocol_templates_run.rs#signed-quote [Rust · Run]

:::

`ed25519Signature` (`ed25519_signature` in Rust) emits the sysvar introspection checks and returns a bounds-checked `field` reader. Always pass an account-pinned signer key (`maker`) rather than a run input so the transaction builder cannot forge a quote with a key of its own. The Rust template uses `token_account()` from the [shared helpers](/examples/protocols/#rust-helpers).

## Run it

Place two instructions in order: the Ed25519 precompile instruction (carrying maker's pubkey, 64-byte signature, and 128-byte quote with all three instruction indices set to `0xffff`) followed immediately by the Ballista run. Both `taker` and `maker` sign the transaction.

The Run tabs pass 8 declared accounts (`instructions`, `tokenProgram`, `taker`, `maker`, `takerQuoteAccount`, `makerQuoteAccount`, `makerBaseAccount`, `takerBaseAccount`) and 1 input (`amount`). All four token accounts accept `[SPL Token, Token-2022]` owners via 2-owner pins, while `tokenProgram` is pinned to SPL Token (change `tokenProgram` to settle Token-2022 mints).

::: warning The Ed25519 instruction must sit directly before the run
The template inspects `currentInstructionIndex − 1`. Putting nothing before the run fails at `quoteInstructionIndex`; putting any instruction in between (even a memo) fails at `quoteIsEd25519`.
:::

## What has been tested

- **Byte size & verification.** Compiles to **802 bytes** identically in TypeScript and Rust (`fixtures/protocol-examples.json`, down 41.1% from `BVM1`'s 1,362 B), uploads in one transaction, and passes `common/src/verify.rs` and `protocol-semantics.test.ts`.
- **In LiteSVM & Mollusk.** `tests/protocols/tests/signed_quote.rs` and `tests/ballista/` verify ceiling-rounded pricing, expiry/maxAmount boundaries, tampered signatures (rejected by Ed25519 precompile), misplaced instructions, wrong tags, wrong taker/mints/owner, and aliased quote accounts (`distinctQuoteAccounts`).
- **Not tested.** Devnet and mainnet execution.

[All protocol templates](/examples/protocols/) · [What has been tested](/examples/protocols/#what-has-been-tested)
