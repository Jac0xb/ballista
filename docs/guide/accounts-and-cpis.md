# Accounts and CPIs

Every account a `BVM2` template uses is declared with an `AccountConstraint` v2 (16 bytes):

- **Privileges:** `signer`, `vaultSigner` (fixed slots only; active `PolicyVault` PDA under `RunAsGrant`, mutually exclusive with `signer` and `executable`), `executable`, and at most one mutability mode:
  - `writable: true` — required writable at run start; CPIs may pass it writable or read-only.
  - `dynamicWritable: true` — accepts either read-only or writable at run start; CPIs marked `dynamicWritable: true` forward the account's live writable flag.
  - `strictReadonly: true` — **never** rejected at run start if a sibling instruction marked the account writable, but **blocked** from being passed writable to any CPI (even via aliasing or account groups), failing with `StrictReadonlyViolation` (`6029`).
- **Pins:** exact `address`, one `owner` or two `owners: [ownerA, ownerB]` (e.g., `[TOKEN_PROGRAM, TOKEN_2022_PROGRAM]`), `minDataLength`, and an optional 1–8 byte `discriminator` pin at any `u16` offset.

Plain `step.invoke` (`OP_INVOKE`) never signs CPIs (`invoke_bounded(..., &[])`). Only `step.invokeVaultSigned` (`OP_INVOKE_VAULT_SIGNED`) inside `RunAsGrant` signs with the active `PolicyVault` PDA's seeds; see [Policy vaults](/guide/policy-vaults) and [Signing](/guide/trust-model#signing).

## Protocol helper

`tokenTransfer` compiles to an ordinary SPL Token Transfer CPI (Rust's `token_transfer` emits identical bytes):

::: code-group

<<< @/../clients/js/examples/docs/token-transfer.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/token-transfer.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#token-transfer [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#token-transfer [Rust · Run]

:::

## Generic CPI

`step.invoke` builds any CPI from a pinned executable `program`, an ordered `accounts` list (each `{ account, signer?, writable?, dynamicWritable? }`), instruction `data` parts (`<= 4,096` bytes worst case), an optional `when` guard, and an optional `accountGroup`.

::: code-group

<<< @/../clients/js/examples/docs/generic-cpi.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/generic-cpi.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#generic-cpi [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#generic-cpi [Rust · Run]

:::

## Account groups

When a callee requires variable remaining accounts—such as swap pools along a Jupiter route—declare up to **8 named account groups** (`accountGroups: ['routeAccounts']`). The caller supplies each group's members after fixed accounts and batch rows, prefixed by 1 length byte per group in `run_inputs`.

- An `invoke` with `accountGroup` passes its declared accounts first, then every group member in caller order.
- Each member keeps the transaction's `is_writable` flag and is **never** passed as a signer.
- Declared accounts + group members in one CPI cannot exceed **64**, else `CpiAccountLimitExceeded` (`6024`, context = total count).
- A template cannot read arbitrary fields from group members; it can read `expression.groupLength(group)` and enforce **`step.guardSignerGroup`**.

### Protecting a signer against group drain (`guardSignerGroup`)

When a swap CPI forwards a signer (like `user`) alongside a caller-supplied account group, a rogue route builder could append another writable token account of `user` into the group. `step.guardSignerGroup` blocks that completely:

::: code-group

<<< @/../clients/js/examples/docs/swap-through-a-checked-route.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/swap-through-a-checked-route.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#swap-through-a-checked-route [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#swap-through-a-checked-route [Rust · Run]

:::

- Any writable member of `amm` outside `allowed` (`source`, `destination`) is rejected with `SignerGroupViolation` (`6030`) if its address equals `user`, if it is an SPL/Token-2022 account whose `owner`, `delegate`, or `close_authority` equals `user`, or if it is a Mint whose `mint_authority` or `freeze_authority` equals `user`.
- Optional `requireSortedUnique: true` enforces strict lexicographical uniqueness across group members.
- Dominating every signer-delegating group CPI with `guardSignerGroup` sets `CAP_NO_UNSCANNED_GROUPS` in the template's [`CapabilityManifest`](/guide/capabilities).

### Choosing between swaps at run time

Each leg below has its own route data and account group. When a balance already meets its target, the swap skips cleanly.

::: code-group

<<< @/../clients/js/examples/docs/rebalance-three-swaps.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/rebalance-three-swaps.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#rebalance-three-swaps [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#rebalance-three-swaps [Rust · Run]

:::

### Account budget

Solana locks at most **64 accounts per transaction** (lookup tables included). On a stored `Run`/`RunChecked`, Ballista and the template account take 2 slots, leaving at most **62** runtime accounts (or **63** on `RunInline` if the fee payer is also a runtime account). See [Transaction limits](/reference/limits#accounts-per-transaction).

## Conditional invocation & return data

- **`when`:** Evaluates a `bool` before the CPI; if `false`, skips the call and clears that call's bit in `BEV2.executed`.
- **Reading CPI return data (`step.captureReturnData`):** Captures the exact bytes returned by the last invoked program (or an explicit pinned `expectedProgram`) into a `bytes` variable (`<= 1,024` bytes). Use `expression.readBytes` and `expression.sliceBytes` to extract multiple fields from one capture without losing earlier captures! (`expression.returnData(type, offset)` remains available as a shorthand immediately after an unguarded `invoke`.)
