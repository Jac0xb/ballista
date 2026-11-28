# Ballista orchestration use cases

Ballista is reusable, verifiable glue between existing SVM programs. A `BVM2` template validates accounts (including 2-owner and 8-byte Anchor discriminator pins), reads state, runs checked 64- and 128-bit math, branches with `if`/`else`, guards forwarded account groups, verifies stateless Merkle allowlists, builds CPI data, and repeats bounded loops. Callers can also attach Lighthouse v2 post-condition trailers to bound outcomes on any run.

Ballista stays strictly non-custodial: it never holds resting funds, never signs template CPIs, and adds no protocol behavior that invoked programs do not expose.

The table below lists what `BVM2` templates express. "External capability" means the workflow also relies on a downstream protocol instruction, transaction signer, oracle, delegate, multisig, or external state.

| # | Use case | Ballista `BVM2` capability | External capability required |
| -: | --- | --- | --- |
| 1 | Batch SOL payroll | Bounded `forEach` loop and System Program CPI | Funding-authority signer |
| 2 | Batch SPL / Token-2022 payouts | 2-owner `[TOKEN, TOKEN_2022]` pins and Token Program CPI | Token-authority signer |
| 3 | Create missing ATAs and pay | `isEmpty` guard, stride-2 batch row, ATA and token CPIs | Token-authority signer |
| 4 | Revenue splitting | Checked `mulDiv`, `if`/`else`, and guarded transfers | Funding-authority signer |
| 5 | Allowlisted refunds & payouts | Stateless Merkle allowlist (`SHA256` + `VERIFY_MERKLE`, 0 rent) and bounded transfers | Refund-authority signer and off-chain Merkle proofs |
| 6 | DAO / Squads v4 treasury payouts | `RunChecked` + `CapabilityManifest` + natural-language signing report | Multisig or governance execution authority |
| 7 | Multi-asset treasury distribution | Ordered generic CPIs, `forEach`, and `breakIf` early exit | Treasury signers or delegates |
| 8 | Swap then deposit exact output | Whole `routeArgs` (`readBytes`), `guardSignerGroup`, and post-swap balance delta | Swap route and lending deposit instructions |
| 9 | Withdraw then swap | Account reads, `revalidateAccount`, and ordered CPIs | Withdrawal authority and swap route |
| 10 | Atomic portfolio rebalance | Checked math, `if`/`else`, and multi-group CPIs | Withdrawal, swap, and deposit programs |
| 11 | Oracle-checked limit orders | Pyth `PriceUpdateV2` discriminator pin, `if`/`else` decimal scaling, guarded swap | Fresh Pyth account and swap authority |
| 12 | Stop-loss / fresh-price gate | Pyth verification-level, confidence, age, and band checks | Fresh oracle account and swap authority |
| 13 | Slippage-aware balance sweep | `sliceBytes` + `readBytes` route rewriting and scaled quote check | Off-chain swap route |
| 14 | Claim and compound LP fees | Orca `Position` discriminator pin, 2-owner NFT pin, conditional `when` CPIs | AMM position authority or delegate |
| 15 | Multi-position LP harvest | Batch loop over positions, conditional collect above dust floor | Position authority or delegate |
| 16 | Collateral deleveraging (swap → repay) | Post-swap delta passed as Kamino repay amount + `guardSignerGroup` | Lending refreshes and swap route |
| 17 | Debt refinancing / leverage | Borrow, swap, and deposit CPIs with `signedDelta` & `revalidateAccount` | Lending protocol instructions and route |
| 18 | Collateral liquidation with minimum payout | Pre/post token snapshots, `guardSignerGroup`, and minimum bounty floor | Lending refreshes and liquidator signer |
| 19 | Basket buys within a strict budget | `forEach` with carried total, Anchor discriminator pin, `breakIf` / `require` | Bonding-curve / AMM accounts |
| 20 | Wallet cleanup (close empty ATAs) | Zero-balance `when` guard and Token `CloseAccount` CPI | Account close authority |
| 21 | Off-chain signed-quote RFQ settlement | Ed25519 precompile introspection + distinct-account check + `mulDiv` | Maker off-chain quote + transaction signers |
| 22 | Wallet-protected untrusted template runs | Caller-attached Lighthouse v2 post-condition trailers (`PC_TOKEN_MAX_DEBIT`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) | Wallet / router attaching trailer bytes |
| 23 | Zero-rent ephemeral guard workflows | `RunInline` (<= 250 B on v0 txs; up to 4 KiB on v1 txs) with zero template PDA | Transaction signer |
| 24 | Composable multi-protocol workflows | Compile-time `TemplateModule` inlining (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) with 0 extra CPI frames | Downstream protocol accounts |
| 25 | Multi-field CPI return processing | `captureReturnData` + `readBytes` / `sliceBytes` across multiple fields | Callee emitting return data |

## Capability boundary

- **Stored or inline:** Stored templates are uploaded once (closable by default, or opt-in `IMMUTABLE`) and never re-sent on runs. Small workflows can run ephemerally via `RunInline` with zero rent.
- **Account limit:** Every account touched by a CPI must appear in the outer transaction (Solana's 64-account lock limit).
- **Non-custodial authorization:** A finalized template is public and repeatable. Authorization comes from transaction signers and downstream programs—never from Ballista signing a CPI.
- **Bounded compute:** Every template has a static worst-case VM compute bound (`<= 400,000 CU`) and bounded loops (`<= 8` non-nested loops, `<= 64` expanded CPIs).
- **No resting state:** Ballista stores no mutable per-user state between runs. Use stateless Merkle allowlists (`SHA256` + `VERIFY_MERKLE`) for allowlists and caps, or pair Ballista with an external state/policy program (for example, a future post-audit Squads v4 `ApprovalTicket` escrow or policy vault).
