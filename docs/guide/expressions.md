# Inputs and expressions

Every expression in `BVM2` produces one of **seven register types** across four typed banks:

| Bank | Register types | Width |
| --- | --- | ---: |
| `w64` (up to 64) | `bool`, `u64`, `i64` | 8 B |
| `w128` (up to 32) | `u128`, `i128` | 16 B |
| `pk` (up to 32) | `pubkey` | 32 B |
| `bytes` (up to 32) | `bytes` (`maxLength <= 1,024`) | zero-copy slice |

All arithmetic and casts are checked: overflow, underflow, out-of-range casts, and division by zero fail the transaction immediately.

## Named inputs (including narrow wire types)

Declare up to 32 inputs (fixed plus row). `BVM2` adds compact wire types (`u8`, `u16`, `u32`, `i32`) that save transaction bytes and widen automatically into `u64` or `i64` registers when loaded:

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

## Checked math, signed deltas, and booleans

`expression` provides `add`, `subtract`, `multiply`, `divide`, `remainder`, `min`, `max`, `neg`, `abs`, `signedDelta`, comparisons (`equal`..`greaterThanOrEqual`), `and`/`or`/`not`, and `select`:

```ts
// Exact signed balance delta (`after - before`) without unsigned underflow:
const netChange = expression.signedDelta(balanceAfter, balanceBefore, 'i128');

const acceptable = expression.and(
  expression.greaterThanOrEqual(expression.input('received'), expression.input('minimum')),
  expression.lessThanOrEqual(expression.clockUnixTimestamp(), expression.input('deadline')),
);
```

## Prices, decimals, and exact `multiplyDivide`

Token amounts use integer base units. `expression.multiplyDivide(a, b, divisor, rounding)` computes `a × b ÷ divisor` (`'down'` default, or `'up'`) for three `u64`s or three `u128`s. The intermediate product uses exact double width (128 bits for `u64`, 256 bits for `u128` via native `mul64` with zero `__multi3`), so only the final quotient must fit.

`expression.powerOfTen(exponent, type?)` computes `10^exponent` as `u128` (`exponent <= 38`, default) or `u64` (`exponent <= 19`).

```ts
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

## Shifts, bitwise ops, bytes slicing, and hashing

- **Bit ops (unsigned `u64` / `u128`):** `shiftLeft` (fails if a set bit shifts out), `shiftRight` (floors; shifts `>= width` yield `0`), `bitAnd`, `bitOr`, `bitXor`.
- **Inspecting `bytes` values (`readBytes` / `sliceBytes`):** Read any scalar (`bool`, `u8`..`i128`, `pubkey`) from a `bytes` register at a static or dynamic `u64` offset with `expression.readBytes(buf, offset, type)`, take a zero-copy sub-slice with `expression.sliceBytes(buf, offset, length)`, or measure length with `expression.bytesLength(buf)`. Out-of-bounds access fails with `BytesOutOfRange` (`6027`).
- **Hashing & Merkle proofs:** `expression.sha256(parts)` hashes encoded segments into a 32-byte `pubkey` digest; `expression.verifyMerkle(leaf, root, proof, mode?)` verifies a sorted or positional Merkle proof (`bool`).

## Account data & metadata reads

- **Metadata (`accountField`):** `key`, `owner`, `lamports`, `dataLength`, `isEmpty`, and `isWritable`.
- **Scalar data (`accountData`):** Reads `bool`, `u8`, `u16`, `u32`, `i32`, `u64`, `i64`, `u128`, `i128`, or `pubkey` at a fixed `u16` offset (automatically raising `minDataLength`) or dynamic `u64` offset (checked at runtime).
- **Zero-copy byte slices (`accountDataBytes`):** Reads a static or dynamic byte range from a `strictReadonly` account (or non-writable account in a zero-CPI template).
- **Clock:** `clockSlot()` (`u64`), `clockUnixTimestamp()` (`i64`), and `clockEpoch()` (`u64`).

There are no strings, floats, maps, or dynamic structs. Read fixed-layout fields at their known offsets or slice raw `bytes`.
