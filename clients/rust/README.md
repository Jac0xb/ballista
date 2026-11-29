# Rust client

`ballista-sdk` derives Ballista's template, `PolicyVault`, `GrantAccount`, and `FeeConfig` PDA
addresses, builds all 16 Ballista instructions (`0..=15`) with optional Lighthouse post-condition
trailers, encodes run inputs and `bound_params`, inspects and disassembles `BVM2` bytecode, and
decodes error codes and logged `BEV2` / `OP_EMIT` output with current Solana Rust types. Its
`template` module mirrors the TypeScript SDK's `defineTemplate` / `defineModule` one to one and
compiles to byte-for-byte identical bytecode, sharing the parser and verifier with the on-chain
program through `ballista-common`.

> [!WARNING]
> **Pre-release, unaudited, not on mainnet.** The devnet and localnet build
> (`BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`) is unaudited and upgradeable. Do not use it with
> real mainnet funds until independent audits finish and an immutable release is deployed. See
> [Security details](https://ballista.sh/guide/security#audit-status).

## Install

The crate is not on crates.io yet. Install it from the repository:

```toml
[dependencies]
ballista-sdk = { git = "https://github.com/Jac0xb/ballista" }
# The SDK's instructions and addresses are solana-program 4.1.0 types; use the same version.
solana-program = "=4.1.0"
```

`cargo add ballista-sdk --git https://github.com/Jac0xb/ballista` writes the same line.

The [Rust SDK reference](https://ballista.sh/reference/rust) covers the full API, and the
[documentation](https://ballista.sh/) walks through templates, `PolicyVault` grants, and protocol
examples.
