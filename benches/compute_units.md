# Compute unit benchmarks

Measured against the current on-chain SBF build covering all 16 instructions (`0..=15`), 42 opcodes, Lighthouse post-condition trailers, `PolicyVault` + `GrantAccount` delegation, `OP_DUTCH_BOUNTY`, and SOL-only protocol creation fees (`FeeConfig`).

Execution hot paths (`Run` and `RunChecked`) bypass the full instruction dispatcher and never touch `FeeConfig`, so direct runs carry zero creation-fee CU overhead. Vault, grant, and fee-management handlers live in isolated `#[inline(never)]` frames to stay inside SBPF's 4 KiB stack limit.

## Current SBF binary

Built with `cargo-build-sbf 4.1.0` (Agave 4.1 / platform-tools `v1.54`):

- **Release binary (`target/deploy/ballista.so`):** `324,488` bytes (`sha256: 1932831ae723071488d8d3ce78e1ab86fa683310246850b6655a1727151579a5`), `0` compiler warnings, `0` LLVM stack-frame overflow warnings, `0` software 128-bit multiply/divide library calls.
- **Profiled binary (`target/deploy/ballista-cu-profile.so`):** `333,872` bytes (`sha256: b3a40f9a256909aa465893d3d296d67dd5e5956081b4b440524b385a0945f700`), `0` compiler or stack warnings.

## Execution & creation benchmarks (`fixtures/cu-ceilings.json`)

Measured in Mollusk against `target/deploy/ballista.so`:

| Benchmark case | Measured CU | Notes |
| --- | ---: | --- |
| `run, empty template` | **642** | Parse, validate, allocate, one assertion |
| `run, one system transfer` | **2,881** | Direct `Run` with one System transfer CPI |
| `run, one system transfer with post-condition` | **3,399** | Includes a 2-rule Lighthouse post-condition trailer |
| `run, inline empty template` | **2,206** | Zero-rent ephemeral `RunInline` parse, verify, execute |
| `run, inline one system transfer` | **5,703** | Zero-rent `RunInline` with one System transfer CPI |
| `run, payroll 8 rows` | **13,520** | 8-row `forEach` SOL batch |
| `run, payroll 30 rows` | **46,158** | 30-row `forEach` SOL batch (`0.00 CU/iter` loop snapshot) |
| `run, sum 30 rows, no cpi` | **8,648** | 30-row `forEach` carry accumulation |
| `run, count loop 30 passes, no cpi` | **5,599** | 30-pass `repeat` loop |
| `run, oracle band, no cpi` | **1,361** | Account read + range require |
| `run, guard signer group over 8 token accounts, no cpi` | **2,079** | `OP_GUARD_SIGNER_GROUP` scan (`105 CU`/member) |
| `run, merkle allowlist 4-level proof, no cpi` | **2,536** | Zero-rent `SHA256` + `VERIFY_MERKLE` |
| `run, pda derivation, bump search` | **2,236** | `OP_DERIVE_PDA` canonical search |
| `run, pda derivation, bump supplied` | **1,720** | `OP_CREATE_PDA` single check |
| `run, log and return 16 bytes` | **2,058** | Attributed 2-slice `OP_EMIT` + `SET_RETURN_DATA` |
| `run, math opcodes, no cpi` | **3,397** | Checked 64/128-bit arithmetic + `mulDiv` + `pow10` |
| `run, introspection, no cpi` | **4,399** | Instructions sysvar metadata and byte reads |
| `create template, payroll 30 rows` | **9,189** | Parse, verify, `CapabilityManifest`, PDA create, `FeeConfig` check |
| `create grant, ai agent vault` | **5,327** | 16 B inline `grant.state`, 216 B PDA creation, `FeeConfig` check |
| `run as grant, ai agent payment vault` | **8,608** | 24 h branchless `OP_SELECT` cap + 16 B state + `OP_INVOKE_VAULT_SIGNED` + `BEV2` |
| `run as grant, dutch bounty, no cpi` | **3,816** | `OP_READ_BOUND_PARAM` x 3 + midpoint `OP_DUTCH_BOUNTY` |
| `vault owner invoke, system transfer` | **2,193** | Unconditional owner escape hatch (`VaultOwnerInvoke`) |
| `revoke grant` | **1,104** | Idempotent `GRANT_FLAG_REVOKED` |
| `close grant, owner` | **1,231** | Zeroes 216 B + full rent refund |
| `deferred-squads-swap` *(live mainnet snapshot, `tests/protocols`)* | **60,528** | `RunAsGrant` + Jupiter v6 (`40,982` CU) + Meteora DLMM + Pyth `PriceUpdateV2` + Lighthouse trailer + auto-close (`868 B` tx; `60,828` CU total tx) |

## Per-feature CU profile (`fixtures/cu-profile.json`)

| Group | Feature | Measured CU | Notes |
| --- | --- | ---: | --- |
| Run | Fixed cost of any run | **642** | Parse, validate, allocate, one assertion |
| Run | `RunInline`, empty template | **2,205** | Zero-rent ephemeral parse, verify, execute |
| Run | `RunAsGrant`, empty vault template | **2,545** | Validates grant + vault PDAs, runs one assertion |
| Run | Post-condition trailer (1 SOL check) | **351** | Pre-snapshot + post-check over 1 runtime account (`0 CU` when unused) |
| Accounts | Unconstrained account | **67** | Declared and supplied, zero borrow |
| Accounts | Account pinned to address / owner | **85 / 87** | 32-byte comparison |
| Accounts | Account with minimum length | **70** | Length comparison |
| Inputs | `u64` / `pubkey` / 32-byte `bytes` input | **21 / 19 / 29** | Decoded before execution |
| Instructions | `REQUIRE` (assertion) | **24** | Reads a `bool` register and continues |
| Instructions | `MOVE` (copy `w64` register) | **33** | Untagged bank copy |
| Instructions | `CONST` (`u64`) | **37** | Pool load |
| Instructions | Structured `IF` / `ELSE` branch | **46** | `IF` + `ELSE` skip + `ENDIF` overhead |
| Instructions | Checked add (`u64 + u64`) | **76** | Untagged bank |
| Instructions | Account data read (`u64`, fixed / dynamic) | **93 / 99** | Fixed offset / register offset |
| Instructions | `GUARD_SIGNER_GROUP`, per token member | **105** | Checks `owner`, `delegate`, `close_authority` |
| Instructions | `OP_READ_GRANT_STATE` (`u64`) | **180** | Inline `grant.state` read |
| Instructions | `OP_READ_BOUND_PARAM` / `OP_WRITE_GRANT_STATE` (`u64`) | **194 / 194** | Authenticated `bound_params` read / inline state write |
| Instructions | `OP_DUTCH_BOUNTY` (linear ramp, midpoint + clock) | **366** | Native 64-bit wide multiply/divide |
| Instructions | `SHA-256` (32-byte input) | **360** | `sol_sha256` syscall into `pk` bank |
| Instructions | `VERIFY_MERKLE` (depth 4, sorted) | **948** | 4 sorted SHA-256 levels + require |
| Instructions | PDA derivation (bump search / supplied bump) | **1,212 / 661** | `sol_sha256` + `sol_curve_validate_point` |
| Invocations | Plain CPI (System transfer, 2 accts, 12 B) | **1,698** | `199 CU`/account, `0.0 CU`/extra data byte |
| Invocations | Vault-signed CPI (`OP_INVOKE_VAULT_SIGNED`) | **1,984** | System transfer signed with `PolicyVault` seeds |
| Batches | Iteration with one invocation | **1,484** | Fixed invocation account per row: `49 CU` |
| Batches | Declared register, per iteration | **0.0** | Zero-snapshot `carry_limit_*` partitioning |

## Flagship template sizes

One-shot `CreateTemplate` legacy transaction limits are **926 bytes** without a fee `treasury` account, and **893 bytes** legacy (**891 bytes** v0) when a fee `treasury` account is attached.

### Policy Vault templates (`fixtures/manifest.json`)

All three satisfy `CAP_VAULT_ELIGIBLE` and upload in one transaction even with `treasury` attached:

| Policy Vault template | Payload bytes | Static WC-CU | Measured CU |
| --- | ---: | ---: | --- |
| `ai-agent-payment-vault` | **336 B** | 3,970 | **8,608 CU** (`RunAsGrant` with 16 B state + `BEV2`) |
| `deferred-squads-swap` | **840 B** | 13,250 | **60,528 CU** Ballista / **40,982 CU** Jupiter (live mainnet snapshot, `868 B` tx) |
| `pyth-stop-loss-intent` | **702 B** | 8,840 | **3,816 CU** (`RunAsGrant` Dutch-bounty kernel) |

### Protocol templates (`fixtures/protocol-examples.json`)

All 12 fit in one transaction without `treasury` (`<= 926 B`). With `treasury` attached (`<= 893 B` legacy / `891 B` v0), 11 of 12 fit one-shot and `jupiterOracleCheckedSwap` (`920 B`) chunks automatically via the upload planner:

| Protocol template | Payload bytes |
| --- | ---: |
| `jupiterOracleCheckedSwap` | 920 B |
| `signedQuoteSettlement` | 802 B |
| `orcaCompoundFees` | 724 B |
| `kaminoLiquidateWithProof` | 684 B |
| `jupiterDepositExactOutput` | 668 B |
| `pumpFunBuyBasket` | 661 B |
| `kaminoRepaySwapOutput` | 630 B |
| `pumpFunSellAll` | 626 B |
| `jupiterDailyCapSwap` | 566 B |
| `tokenSweepIntoSwap` | 548 B |
| `pythFreshPriceGate` | 528 B |
| `orcaHarvestManyPositions` | 526 B |
