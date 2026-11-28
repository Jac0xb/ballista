# PDA and ATA assertions

These assertions verify that a caller-supplied account is the [PDA](/reference/glossary#pda) or [ATA](/reference/glossary#ata) your template expects. They prove how an address was derived; they never let Ballista sign for that address (see [Signing](/guide/trust-model#signing)).

## Assert an associated token account

`assertAta` derives the canonical ATA for `[owner, tokenProgram, mint]` and fails the run unless `associatedTokenAccount` matches.

::: code-group

<<< @/../clients/js/examples/docs/assert-recipient-ata.ts#template [TypeScript · Template]

<<< @/../clients/js/examples/docs/assert-recipient-ata.ts#run [TypeScript · Run]

<<< @/../clients/rust/examples/docs_templates.rs#assert-recipient-ata [Rust · Template]

<<< @/../clients/rust/examples/docs_runs.rs#assert-recipient-ata [Rust · Run]

:::

## Assert an arbitrary PDA

`assertPda` fails the run unless `account` matches the canonical PDA of `program` (which must be `executable` and address-pinned) for `seeds`. Pass 1 to 15 seeds, each up to 32 bytes.

```ts
import { account, assertPda, expression } from '@jac0xb/ballista';

assertPda({
  account: account.fixed('position'),
  program: account.fixed('protocolProgram'),
  seeds: [
    expression.bytes(new TextEncoder().encode('position')),
    expression.accountField(account.fixed('owner'), 'key'),
    expression.input('positionId'), // u64, little-endian
  ],
});
```

## Supplying the bump (compute cost)

Ballista derives PDAs via `sol_sha256` and `sol_curve_validate_point` (`utils/pda.rs`) rather than Solana's `find_program_address` / `create_program_address` syscalls. That cuts per-bump cost from Solana's 1,500 CU syscall down to **~300 CU per bump attempt** while producing identical results.

Passing a `bump` (`0..=255`) switches from `OP_DERIVE_PDA` (canonical search `255 -> 1`, ~300 CU per attempt) to `OP_CREATE_PDA` (single derivation, ~300 CU total):

```ts
import { account, assertPda, expression } from '@jac0xb/ballista';

assertPda({
  account: account.fixed('position'),
  program: account.fixed('protocolProgram'),
  seeds: [
    expression.bytes(new TextEncoder().encode('position')),
    expression.accountField(account.fixed('owner'), 'key'),
    expression.input('positionId'),
  ],
  bump: expression.input('positionBump'), // computed off chain, 0..=255
});
```

- **Trade-off:** A caller-supplied bump proves the address derives from `(seeds, bump)`, not that `bump` is the canonical (highest valid) bump. A caller could supply a lower valid bump.
- **When supplying a bump is safe:** For ATAs (the Associated Token Program only initializes canonical ATAs), or when every seed is a template constant and you hard-code the canonical bump. Otherwise omit `bump` so `OP_DERIVE_PDA` proves canonicity—at ~300 CU per attempt, most canonical bumps (typically 255–253) take well under 1,000 CU.
- **Static WC-CU accounting:** In the `CapabilityManifest`, `OP_DERIVE_PDA` is budgeted at `5,000` static WC-CU and `OP_CREATE_PDA` at `600` static WC-CU.
