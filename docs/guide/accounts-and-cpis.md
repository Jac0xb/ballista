# Accounts, CPIs & composition

Every account a `BVM2` template uses is declared with an `AccountConstraint` (16 bytes):

- **Privileges:** `signer`, `vaultSigner` (fixed slots only; active `PolicyVault` PDA under `RunAsGrant`, mutually exclusive with `signer` and `executable`), `executable`, and at most one mutability mode:
  - `writable: true` requires the account to be writable at run start; CPIs may pass it writable or read-only.
  - `dynamicWritable: true` accepts read-only or writable at run start; CPIs marked `dynamicWritable: true` forward the account's live writable flag.
  - `strictReadonly: true` never fails at run start if a sibling instruction marked the account writable, but blocks any CPI from passing it writable (even through aliasing or account groups), failing with `StrictReadonlyViolation` (`6029`).
- **Pins:** exact `address`, one `owner` or two `owners: [ownerA, ownerB]` (such as `[TOKEN_PROGRAM, TOKEN_2022_PROGRAM]`), `minDataLength`, and an optional 1–8 byte `discriminator` pin at any `u16` offset.

Plain `step.invoke` (`OP_INVOKE`) never signs CPIs (`invoke_bounded(..., &[])`). Only `step.invokeVaultSigned` (`OP_INVOKE_VAULT_SIGNED`) inside `RunAsGrant` signs with the active `PolicyVault` PDA's seeds. See [Policy vaults & grants](/guide/policy-vaults) and [Signing](/guide/trust-model#signing).

## Protocol helper

`tokenTransfer` compiles to an ordinary SPL Token Transfer CPI (Rust's `token_transfer` emits identical bytes):

::: code-group

<<< @/../clients/js/examples/docs/token-transfer.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/token-transfer.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#token-transfer [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#token-transfer [Rust · Run]

:::

## Generic CPI {#generic-cpi}

`step.invoke` builds any CPI from a pinned executable `program`, an ordered `accounts` list (each `{ account, signer?, writable?, dynamicWritable? }`), instruction `data` parts (`<= 4,096` bytes worst case), an optional `when` guard, and an optional `accountGroup`.

::: code-group

<<< @/../clients/js/examples/docs/generic-cpi.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/generic-cpi.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#generic-cpi [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#generic-cpi [Rust · Run]

:::

## Account groups {#account-groups}

When a callee requires variable remaining accounts—such as swap pools along a Jupiter route—declare up to **8 named account groups** (`accountGroups: ['routeAccounts']`). The caller supplies each group's members after fixed accounts and batch rows, prefixed by 1 length byte per group in `run_inputs`.

- An `invoke` with `accountGroup` passes its declared accounts first, then every group member in caller order.
- Each member keeps the transaction's `is_writable` flag and is never passed as a signer.
- Declared accounts plus group members in one CPI cannot exceed **64**, else `CpiAccountLimitExceeded` (`6024`, context = total count).
- A template cannot read arbitrary fields from group members; it can read `expression.groupLength(group)` and enforce `step.guardSignerGroup`.

### Protecting a signer against group drain (`guardSignerGroup`)

When a swap CPI forwards a signer alongside a caller-supplied account group, a malicious route builder could append another writable token account owned by that signer. `step.guardSignerGroup` blocks that completely:

::: code-group

<<< @/../clients/js/examples/docs/swap-through-a-checked-route.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/swap-through-a-checked-route.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#swap-through-a-checked-route [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#swap-through-a-checked-route [Rust · Run]

:::

- Any writable member of `amm` outside `allowed` (`source`, `destination`) is rejected with `SignerGroupViolation` (`6030`) if its address equals `user`, if it is an SPL/Token-2022 account whose `owner`, `delegate`, or `close_authority` equals `user`, or if it is a Mint whose `mint_authority` or `freeze_authority` equals `user`.
- Optional `requireSortedUnique: true` enforces strict ascending uniqueness across group members.
- Dominating every signer-delegating group CPI with `guardSignerGroup` sets `CAP_NO_UNSCANNED_GROUPS` in the template's [`CapabilityManifest`](/guide/trust-model#capability-manifest).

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
- **Reading CPI return data (`step.captureReturnData`):** Captures the exact bytes returned by the last invoked program (or an explicit pinned `expectedProgram`) into a `bytes` variable (`<= 1,024` bytes). Use `expression.readBytes` and `expression.sliceBytes` to extract multiple fields from one capture without losing earlier captures. (`expression.returnData(type, offset)` stays available as a shorthand immediately after an unguarded `invoke`.)

## Compile-time module composition {#compile-time-composition}

Solana caps call depth at **5 CPI frames**. Nesting one Ballista template inside another via CPI burns an extra frame, leaving deep protocols like Jupiter → Meteora → Token right at frame 5 with no room left.

Compile-time module inlining (`defineModule` / `inlineModule` / `step.inline` in TypeScript; `TemplateModule` / `inline_module` / `step::inline` in Rust) solves this by merging reusable modules into one flat `BVM2` template before bytecode emission—spending **0 extra SVM CPI frames** and **0 nested `Run` overhead**.

A `TemplateModule` declares its own accounts, inputs, account groups, steps, and exported variables. When you inline it into a host template, you can:

- bind module accounts, inputs, or groups to existing host slots (`bindAccounts`, `bindInputs`, `bindGroups`);
- prefix unbound declarations and internal variable names (`prefix`) so two instances never collide;
- consume exported variables from the module in later host steps (`bindExports` or `fragment.var('name')`).

::: code-group

```ts [TypeScript]
import {
  defineTemplate,
  expression,
  jupiterRouteAdapter,
  pythPriceAdapter,
  step,
} from '@jac0xb/ballista';

const pyth = pythPriceAdapter({ maxAgeSeconds: 60 });
const jup = jupiterRouteAdapter({ maxPlatformFeeBps: 0n });

const oracleSwap = defineTemplate({
  accounts: {},
  steps: [
    step.inline(pyth, { prefix: 'oracle', bindExports: { price: 'oraclePrice' } }),
    step.inline(jup, { prefix: 'swap' }),
    step.require(expression.greaterThan(expression.variable('oraclePrice'), expression.i64(0))),
  ],
});
```

```rust [Rust]
use ballista_sdk::template::prelude::*;

let pyth = pyth_price_adapter(None, Some(60), true);
let jup = jupiter_route_adapter(0, 531);

let oracle_swap = Template::new()
    .step(
        step::inline(pyth)
            .prefix("oracle")
            .bind_export("price", "oraclePrice"),
    )
    .step(step::inline(jup).prefix("swap"))
    .step(step::require(var("oraclePrice").gt(i64(0))));
```

:::

### Built-in protocol adapters

Both `@jac0xb/ballista` and `ballista-sdk` ship three adapters enforcing strict pins out of the box:

| Adapter | Enforces | Exports |
| --- | --- | --- |
| `pythPriceAdapter` / `pyth_price_adapter` | Pyth Receiver owner + 8-byte `PriceUpdateV2` discriminator, `Full` verification level, feed ID, freshness, and optional `price > 0` | `price` (`i64`), `confidence` (`u64`), `exponent` (`i64`) |
| `orcaPositionAdapter` / `orca_position_adapter` | Whirlpool owner + 8-byte `Position` discriminator + 2-owner `[TOKEN, TOKEN_2022]` pins, holder ownership of both fee ATAs | `positionHolder` (`pubkey`), `hasLiquidity` (`bool`) |
| `jupiterRouteAdapter` / `jupiter_route_adapter` | Whole `routeArgs` input inspected via `readBytes`, platform fee cap, and `guardSignerGroup` anti-drain check | `inAmount` (`u64`), `platformFeeBps` (`u64`) |

### Compile-time inlining vs nested CPI runs

| Dimension | Compile-time inlining (`step.inline`) | Nested CPI run (`step.invoke` → Ballista `Run`) |
| --- | --- | --- |
| **Extra SVM CPI frame** | **0 frames** (stays in Frame 1) | +1 frame (callee starts at Frame 3 of 5) |
| **Extra VM setup CU** | **0 CU** | Full second `Run` setup + CPI overhead |
| **`CAP_NO_SELF_REENTRY`** | Stays **set** (Squads-ready) | Cleared (calls Ballista itself) |
| **Instruction & CPI budget** | Shares host's 512 instructions, 4 banks, 64 CPIs | Gets fresh banks, 512 instructions, 64 CPIs |
| **When to use** | Default for almost all workflows | Only when exceeding one template's budget or calling an independent published template |

See [Protocol composition examples](/examples/composition) for both patterns side by side.
