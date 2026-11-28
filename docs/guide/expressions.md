# Expressions, live values & branching

Plain Solana transactions fix every instruction argument before signing. A `BVM2` template reads live account data, computes checked 64- and 128-bit values, branches on chain state, and passes the computed results directly into downstream CPIs.

Where examples below call external protocols, they use marked stand-ins so every snippet compiles and verifies as written.

## Typed register banks

Every expression produces one of **seven register types** across four untagged banks:

| Bank | Register types | Width |
| --- | --- | ---: |
| `w64` (up to 64) | `bool`, `u64`, `i64` | 8 B |
| `w128` (up to 32) | `u128`, `i128` | 16 B |
| `pk` (up to 32) | `pubkey` | 32 B |
| `bytes` (up to 32) | `bytes` (`maxLength <= 1,024`) | zero-copy slice |

All arithmetic and casts are checked. Overflow, underflow, out-of-range casts, and division by zero revert the transaction immediately.

## Named inputs

Declare up to 32 inputs (fixed plus row). Narrow wire types (`u8`, `u16`, `u32`, `i32`) save transaction bytes and widen automatically into `u64` or `i64` registers on load:

```ts
const template = defineTemplate({
  inputs: {
    amount: { type: 'u64' },
    deadline: { type: 'i64' },
    slippageBps: { type: 'u16' }, // 2 wire bytes -> widens to u64
    exponent: { type: 'i32' },    // 4 wire bytes -> sign-extends to i64
    enabled: { type: 'bool' },
    routeData: { type: 'bytes', maxLength: 512 },
  },
  // ...
});
```

Inputs encode contiguously in declaration order (little-endian, zero padding; `bytes` carries a `u16` length prefix):

::: code-group

<<< @/../clients/js/examples/docs/named-inputs.ts#encode [TypeScript]

<<< @/../clients/rust/examples/docs_limits.rs#encode-run-inputs [Rust]

:::

## Reading live account state

Templates read live metadata (`accountField`: `key`, `owner`, `lamports`, `dataLength`, `isEmpty`, `isWritable`), fixed- or dynamic-offset scalars (`accountData`), zero-copy byte slices (`accountDataBytes`, requiring `strictReadonly` or a zero-CPI non-writable slot), CPI return data (`step.captureReturnData`), and network clock (`clockSlot`, `clockUnixTimestamp`, `clockEpoch`).

### Forward the whole token balance {#forward-the-whole-token-balance}

Move an SPL Token account's entire live balance to another token account.

::: code-group

<<< @/../clients/js/examples/docs/forward-the-whole-token-balance.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/forward-the-whole-token-balance.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#forward-the-whole-token-balance [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#forward-the-whole-token-balance [Rust · Run]

:::

`accountData` reads the `u64` token amount at byte offset 64. To accept both SPL Token and Token-2022 accounts in one slot without `unsafeUnpinned`, use a 2-owner pin: `owners: [TOKEN_PROGRAM_ADDRESS_BYTES, TOKEN_2022_PROGRAM_ADDRESS_BYTES]`. For Anchor accounts, pin the 8-byte struct discriminator via `discriminator: anchorAccountDiscriminator('MyAccount')` so two structs owned by the same program can never be confused. See [Pins](/guide/trust-model#pins).

::: tip Finding a field's offset
Add up the byte widths of the preceding fields in the program's struct. An SPL Token or Token-2022 account starts with a 32-byte mint and a 32-byte owner, placing `amount` (`u64`) at offset 64. Anchor accounts place an 8-byte discriminator at bytes `0..8`, so the first struct field starts at offset 8.
:::

### Split what arrived {#split-what-arrived}

Send a basis-point share of a vault's surplus above `reserve` to a partner and the exact remainder to a treasury.

::: code-group

<<< @/../clients/js/examples/docs/split-what-arrived.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/split-what-arrived.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#split-what-arrived [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#split-what-arrived [Rust · Run]

:::

Integer division rounds the partner's share down. The treasury receives `distributable - partnerShare`, so rounding never strands a lamport.

## Checked math, decimals, bytes & hashing

- **Arithmetic & logic:** `add`, `subtract`, `multiply`, `divide`, `remainder`, `min`, `max`, `neg`, `abs`, `signedDelta` (exact `after - before` without unsigned underflow), comparisons (`equal`..`greaterThanOrEqual`), `and`/`or`/`not`, and `select`.
- **Exact `multiplyDivide` and `powerOfTen`:** `expression.multiplyDivide(a, b, divisor, rounding)` computes `a × b ÷ divisor` (`'down'` or `'up'`) for three `u64`s or three `u128`s using an exact double-width intermediate product, so only the final quotient must fit. `expression.powerOfTen(exponent, type?)` computes `10^exponent` as `u128` (`<= 38`, default) or `u64` (`<= 19`).
- **Bitwise ops (unsigned `u64` / `u128`):** `shiftLeft` (fails if a set bit shifts out), `shiftRight` (floors; shifts `>= width` yield `0`), `bitAnd`, `bitOr`, `bitXor`.
- **Inspecting `bytes` values:** Read any scalar from a `bytes` register at a static or dynamic `u64` offset with `expression.readBytes(buf, offset, type)`, take a zero-copy sub-slice with `expression.sliceBytes(buf, offset, length)`, or measure length with `expression.bytesLength(buf)`. Out-of-bounds access fails with `BytesOutOfRange` (`6027`).
- **Hashing & Merkle proofs:** `expression.sha256(parts)` hashes encoded segments into a 32-byte `pubkey` digest; `expression.verifyMerkle(leaf, root, proof, mode?)` verifies a sorted or positional Merkle proof (`bool`).

```ts
// Exact signed balance delta (`after - before`) without unsigned underflow:
const netChange = expression.signedDelta(balanceAfter, balanceBefore, 'i128');

// Decimal-scaled quote rounded up:
const decimals = expression.accountData(account.fixed('mint'), 44, 'u8');
const cost = expression.cast(
  'u64',
  expression.multiplyDivide(
    expression.cast('u128', expression.input('amount')),
    expression.cast('u128', expression.input('price')),
    expression.powerOfTen(decimals),
    'up',
  ),
);
```

There are no strings, floats, maps, or dynamic structs. Read fixed-layout fields at known offsets or slice raw `bytes`.

## Structured `if` / `else` branching

Use `step.if(condition, thenSteps, elseSteps?)` when a whole block of steps (or an expression that would overflow on the opposite branch) should run only when a condition holds. Skipped branches execute zero instructions and spend zero compute.

For example, [Swap checked against an oracle](/examples/protocols/jupiter-oracle-swap) branches on the sign of `scale` so only one `powerOfTen` executes:

::: code-group

```ts [TypeScript]
step.if(
  expression.greaterThanOrEqual(expression.variable('scale'), expression.i64(0)),
  [
    step.assign(
      'scaled',
      expression.multiply(
        expression.variable('scaled'),
        expression.powerOfTen(expression.cast('u64', expression.variable('scale'))),
      ),
    ),
  ],
  [
    step.assign(
      'scaled',
      expression.divide(
        expression.variable('scaled'),
        expression.powerOfTen(expression.cast('u64', expression.neg(expression.variable('scale')))),
      ),
    ),
  ],
  'scaleByDecimals',
);
```

```rust [Rust]
step::if_else(
    var("scale").gte(i64(0)),
    [step::assign(
        "scaled",
        var("scaled") * power_of_ten(var("scale").cast_u64()),
    )],
    [step::assign(
        "scaled",
        var("scaled") / power_of_ten(neg(var("scale")).cast_u64()),
    )],
)
.label("scaleByDecimals")
```

:::

Rules for `step.if`:

- Nest up to **4 levels deep** (`MAX_IF_DEPTH = 4`), including inside `forEach` or `repeat` loops.
- Both `then` and optional `else` bodies must contain at least one step.
- Static worst-case CPIs and VM CU take `max(then, else)` rather than summing both branches.
- Variables bound inside a branch stay scoped to that branch. Use `step.assign` to update an outer variable (keeping the exact same type).
- `step.setReturnData` may run on at most one path, outside loops, with no later CPI.
- If a branch condition depends on `OP_CLOCK` or `OP_DUTCH_BOUNTY`, the verifier clears `CAP_NO_CLOCK_BRANCH` in `CapabilityManifest` so wallets and the Strict Vault Gate detect time-dependent control flow.

## Conditional CPIs (`when`)

When you only need to guard one call, `when` is more compact than `step.if`. It works on `step.invoke`, `step.invokeVaultSigned`, and helpers like `systemTransfer` and `ensureAssociatedTokenAccount`.

### Claim only when there is something {#claim-only-when-there-is-something}

Call a protocol's claim instruction only when its rewards account shows a pending amount above zero.

::: code-group

<<< @/../clients/js/examples/docs/claim-only-when-there-is-something.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/claim-only-when-there-is-something.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#claim-only-when-there-is-something [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#claim-only-when-there-is-something [Rust · Run]

:::

With `when`, an empty epoch is a clean no-op instead of reverting the transaction.

### Liquidate only when unhealthy {#liquidate-only-when-unhealthy}

Liquidate a lending position only when its live health sits below `threshold`.

::: code-group

<<< @/../clients/js/examples/docs/liquidate-only-when-unhealthy.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/liquidate-only-when-unhealthy.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#liquidate-only-when-unhealthy [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#liquidate-only-when-unhealthy [Rust · Run]

:::

If another keeper liquidated the position first, the call skips cleanly so other work in the transaction still lands.

### Top up to a target {#top-up-to-a-target}

Bring a bot's balance up to `target` [lamports](/reference/glossary#lamports) from a funder, skipping the transfer if the bot already holds enough.

::: code-group

<<< @/../clients/js/examples/docs/top-up-to-a-target.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/top-up-to-a-target.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#top-up-to-a-target [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#top-up-to-a-target [Rust · Run]

:::

Notice why the amount uses `min`: arguments to `step.invoke` evaluate before `when` is checked. Use `step.if` when you want the argument computation itself skipped on the false path.

### Initialize only if missing {#initialize-only-if-missing}

Create an account only when it holds no data yet (`isEmpty`).

::: code-group

<<< @/../clients/js/examples/docs/initialize-only-if-missing.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/initialize-only-if-missing.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#initialize-only-if-missing [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#initialize-only-if-missing [Rust · Run]

:::

## Choosing between `select`, `when`, and `step.if`

| Construct | Evaluates skipped side? | Best for |
| --- | --- | --- |
| `expression.select(cond, a, b)` | **Yes** (eager) | Choosing between two safe values, or branchless clock logic under `CAP_NO_CLOCK_BRANCH` |
| `step.invoke({ ..., when })` | Evaluates CPI args, skips CPI | Guarding one optional call (such as `ensureAssociatedTokenAccount`) |
| `step.if(cond, then, else?)` | **No** (lazy) | Skipping multi-step blocks, `emit`, `captureReturnData`, or math that would overflow on the other path |

After a conditional call, capture return data inside the same `step.if` branch (`step.captureReturnData`), not after an unguarded `when` where the CPI might have been skipped.
