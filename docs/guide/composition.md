# Compile-time module composition

Solana caps call depth at **5 CPI frames**. Nesting one Ballista template inside another via CPI burns an extra frame—leaving Jupiter → Meteora → Token right at frame 5 with zero room for a transfer hook or another wrapper.

`BVM2` solves this with **compile-time module inlining** (`defineModule` / `inlineModule` / `step.inline` in TypeScript; `TemplateModule` / `inline_module` / `step::inline` in Rust). Reusable protocol modules merge directly into a single flat `BVM2` template before bytecode emission—spending **0 extra SVM CPI frames** and **0 nested `Run` overhead**.

## Define and inline a reusable module

A `TemplateModule` declares its own accounts, inputs, account groups, steps, and exported variable names. When you inline it into a host template, you can:

- **bind** module accounts, inputs, or groups to existing host slots (`bindAccounts`, `bindInputs`, `bindGroups`);
- **prefix** any unbound declarations and internal variable names (`prefix`) so two instances of the same module never collide;
- **consume exported variables** from the module in later host steps (`bindExports` or `fragment.var('name')`).

::: code-group

```ts [TypeScript]
import {
  account,
  defineModule,
  defineTemplate,
  expression,
  inlineModule,
  pythPriceAdapter,
  jupiterRouteAdapter,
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

When `compileTemplate` (or `Template::compile`) runs, `expandInlineModules` merges all unbound accounts, inputs, and groups into the host template, rewrites references and labels, and compiles one flat `BVM2` binary. For example, in the repo's split-sell scenario, `inlinedSplitSellPayout` compiles to **1,049 bytes** and executes in Frame 1 with zero extra CPI frames.

## Built-in protocol adapters

Both `@jac0xb/ballista` and `ballista-sdk` ship three ready-to-use adapters enforcing `BVM2`'s strongest pinning rules out of the box:

| Adapter | Enforces | Exports |
| --- | --- | --- |
| `pythPriceAdapter` / `pyth_price_adapter` | Pyth Receiver owner + **8-byte `PriceUpdateV2` Anchor discriminator**, `Full` verification level, feed ID, freshness, and optional `price > 0` | `price` (`i64`), `confidence` (`u64`), `exponent` (`i64`) |
| `orcaPositionAdapter` / `orca_position_adapter` | Whirlpool owner + **8-byte `Position` Anchor discriminator** + **2-owner `[TOKEN, TOKEN_2022]`** pins (zero `unsafeUnpinned`), holder ownership of both fee ATAs | `positionHolder` (`pubkey`), `hasLiquidity` (`bool`) |
| `jupiterRouteAdapter` / `jupiter_route_adapter` | Single whole `routeArgs: bytes` input inspected via `readBytes`, platform fee cap, and mandatory **`guardSignerGroup`** anti-drain check | `inAmount` (`u64`), `platformFeeBps` (`u64`) |

## Compile-time inlining vs nested CPI runs

| Dimension | Compile-time inlining (`step.inline`) | Nested CPI run (`step.invoke` → Ballista `Run`) |
| --- | --- | --- |
| **Extra SVM CPI frame** | **0 frames** (stays in Frame 1) | +1 frame (callee starts at Frame 3 of 5) |
| **Extra VM setup CU** | **0 CU** | Full second `Run` setup + CPI overhead |
| **`CAP_NO_SELF_REENTRY`** | Stays **set** (Squads-ready) | Cleared (calls Ballista itself) |
| **Register & instruction budget** | Shares host's 512 instructions, 4 banks, 64 CPIs | Gets fresh banks, 512 instructions, 64 CPIs |
| **When to use** | Default for almost all workflows | Only when exceeding one template's 512-instruction or 64-CPI limit, or delegating to an independent published template |

See [Protocol composition examples](/examples/composition) for both patterns side by side.
