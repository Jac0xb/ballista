# Ballista orchestration & Policy Vault use cases

Ballista is a programmable execution and outcome firewall for Solana (`BVM2` + Lighthouse v2 + Policy Vaults). A `BVM2` template validates accounts (including 2-owner and 8-byte Anchor discriminator pins), reads state, runs checked 64- and 128-bit math, branches with `if`/`else`, guards forwarded account groups, verifies stateless Merkle allowlists, builds CPI data, and repeats bounded loops. Callers can attach Lighthouse v2 post-condition trailers to bound outcomes on any run.

**Ballista is not a multisig.** Direct runs (`Run`, `RunChecked`, `RunInline`) are strictly non-custodial with zero PDA signing. For bounded delegation, a single `owner` (EOA, hardware wallet, or Squads v4 Vault PDA) pairs an immutable `CAP_VAULT_ELIGIBLE` template with a zero-data System-owned `PolicyVault` PDA, 100%-closable `GrantAccount`s (`0..=128 B` inline policy state), and the unconditional `VaultOwnerInvoke` escape hatch.

The table below lists what `BVM2` + Phase 2 templates express. "External capability" means the workflow also relies on a downstream protocol instruction, transaction signer, oracle, delegate, multisig, keeper, or solver.

| # | Use case | Ballista `BVM2` + Phase 2 capability | External capability required |
| -: | --- | --- | --- |
| 1 | **Tamper-proof AI agent payment / DeFi wallet** | `PolicyVault` + private `GrantAccount`, `bound_params`, branchless `OP_SELECT` 24 h cap in 16 B `grant.state`, `OP_INVOKE_VAULT_SIGNED`, `RevokeGrant`, `VaultOwnerInvoke` (`ai-agent-payment-vault`, `336 B`) | Owner funds vault & issues grant; AI agent delegate signs runs |
| 2 | **Deferred Squads execution ("Sign Monday, Swap Wednesday")** | Squads Vault `owner != payer`, `ready_slot`, `PUBLIC_DELEGATE \| AUTO_CLOSE_ON_EXHAUST`, bound Pyth + Jupiter + `guardSignerGroup`, Lighthouse trailer (`deferred-squads-swap`, `840 B`) | Squads v4 approval on Monday; permissionless keeper + Jupiter route on Wednesday |
| 3 | **Permissionless cross-protocol stop-loss intents** | `PolicyVault` + `PUBLIC_DELEGATE \| AUTO_CLOSE_ON_EXHAUST`, Pyth stop-loss trigger, atomic DvP, native `OP_DUTCH_BOUNTY` solver auction (`pyth-stop-loss-intent`, `702 B`) | Fresh Pyth price and permissionless solver |
| 4 | Batch SOL payroll | Bounded `forEach` loop and System Program CPI | Funding-authority signer |
| 5 | Batch SPL / Token-2022 payouts | 2-owner `[TOKEN, TOKEN_2022]` pins and Token Program CPI | Token-authority signer |
| 6 | Create missing ATAs and pay | `isEmpty` guard, stride-2 batch row, ATA and token CPIs | Token-authority signer |
| 7 | Revenue splitting | Checked `mulDiv`, `if`/`else`, and guarded transfers | Funding-authority signer |
| 8 | Allowlisted refunds & payouts | Stateless Merkle allowlist (`SHA256` + `VERIFY_MERKLE`, 0 rent) and bounded transfers | Refund-authority signer and off-chain Merkle proofs |
| 9 | DAO / Squads v4 treasury payouts | `RunChecked` + `CapabilityManifest` + Action-First Studio signing report | Multisig or governance execution authority |
| 10 | Multi-asset treasury distribution | Ordered generic CPIs, `forEach`, and `breakIf` early exit | Treasury signers or delegates |
| 11 | Swap then deposit exact output | Whole `routeArgs` (`readBytes`), `guardSignerGroup`, and post-swap balance delta | Swap route and lending deposit instructions |
| 12 | Withdraw then swap | Account reads, `revalidateAccount`, and ordered CPIs | Withdrawal authority and swap route |
| 13 | Atomic portfolio rebalance | Checked math, `if`/`else`, and multi-group CPIs | Withdrawal, swap, and deposit programs |
| 14 | Oracle-checked limit orders | Pyth `PriceUpdateV2` discriminator pin, `if`/`else` decimal scaling, guarded swap | Fresh Pyth account and swap authority |
| 15 | Stop-loss / fresh-price gate | Pyth verification-level, confidence, age, and band checks | Fresh oracle account and swap authority |
| 16 | Slippage-aware balance sweep | `sliceBytes` + `readBytes` route rewriting and scaled quote check | Off-chain swap route |
| 17 | Claim and compound LP fees | Orca `Position` discriminator pin, 2-owner NFT pin, conditional `when` CPIs | AMM position authority or delegate |
| 18 | Multi-position LP harvest | Batch loop over positions, conditional collect above dust floor | Position authority or delegate |
| 19 | Collateral deleveraging (swap → repay) | Post-swap delta passed as Kamino repay amount + `guardSignerGroup` | Lending refreshes and swap route |
| 20 | Debt refinancing / leverage | Borrow, swap, and deposit CPIs with `signedDelta` & `revalidateAccount` | Lending protocol instructions and route |
| 21 | Collateral liquidation with minimum payout | Pre/post token snapshots, `guardSignerGroup`, and minimum bounty floor | Lending refreshes and liquidator signer |
| 22 | Basket buys within a strict budget | `forEach` with carried total, Anchor discriminator pin, `breakIf` / `require` | Bonding-curve / AMM accounts |
| 23 | Wallet cleanup (close empty ATAs) | Zero-balance `when` guard and Token `CloseAccount` CPI | Account close authority |
| 24 | Off-chain signed-quote RFQ settlement | Ed25519 precompile introspection + distinct-account check + `mulDiv` | Maker off-chain quote + transaction signers |
| 25 | Wallet-protected untrusted template runs | Caller-attached Lighthouse v2 post-condition trailers (`PC_TOKEN_MAX_DEBIT`, `PC_TOKEN_AUTHORITY_UNCHANGED`, etc.) | Wallet / router attaching trailer bytes |
| 26 | Zero-rent ephemeral guard workflows | `RunInline` (<= 250 B on v0 txs; up to 4 KiB on v1 txs) with zero template PDA | Transaction signer |
| 27 | Composable multi-protocol workflows | Compile-time `TemplateModule` inlining (`pythPriceAdapter`, `orcaPositionAdapter`, `jupiterRouteAdapter`) with 0 extra CPI frames | Downstream protocol accounts |
| 28 | Multi-field CPI return processing | `captureReturnData` + `readBytes` / `sliceBytes` across multiple fields | Callee emitting return data |

## Capability boundary

- **Stored, inline, or Policy Vault:** Stored templates upload once (closable by default, or `IMMUTABLE` — required for Policy Vaults). Small workflows run ephemerally via `RunInline` with zero rent.
- **Scoped single-owner custody:** Every `PolicyVault` PDA (`["vault", owner, policy_template, salt]`) is System-owned with 0 data and 0 rent, isolated per `(owner, policy_template, salt)`, gated by `CAP_VAULT_ELIGIBLE`, and unconditionally escapable by `owner` via `VaultOwnerInvoke`. Ballista is not a multisig; pair Squads v4 as `owner` for threshold governance.
- **Zero permanent rent traps:** Every `GrantAccount` (`200 B` header + `0..=128 B` inline policy state) is 100% closable (`owner` anytime, permissionlessly after `expiry_ts` strictly to `owner`, or via `AUTO_CLOSE_ON_EXHAUST`).
- **Account limit:** Every account touched by a CPI must appear in the outer transaction (Solana's 64-account lock limit).
- **Bounded compute:** Every template has a static worst-case VM compute bound (`<= 400,000 CU`) and bounded loops (`<= 8` non-nested loops, `<= 64` expanded CPIs).
