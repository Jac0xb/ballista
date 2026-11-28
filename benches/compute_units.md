### BVM2 + Lighthouse v2 (`refactor/bvm2`)

`BVM2` replaces `BVM1`'s 16-byte instruction record and tagged `RegisterValue` enum with a 4-byte word ISA, 4 typed register banks (`regs_u64`, `regs_u128`, `regs_key`, `regs_bytes`), zero per-loop register snapshots (`carry_limit_*` partitioning — **0.00 CU/iter**), lazy `Scratch` allocation, zero-borrow `validate_account` (when `disc_len == 0`), fused zero-spill dispatch, split `invoke_cpi_reused` / `invoke_cpi_build` with tiered `invoke_bounded::<8/16/32/64>` monomorphizations, native `mul64` (zero `__multi3` call sites), and a 0-CU trailer fast path when `run_flags == 0`.

- **Stripped SBF binary (`target/deploy/ballista.so`):** `246,288` bytes (`sha256: 683366c7528f74d5c54941a083adc9ae108ffa2c364aa0c911793a88cb4be182`), 0 stack-frame warnings, 0 `__multi3` call sites, 4 `invoke_bounded` monomorphizations.
- **Measured `BVM2` Mollusk CU ceilings (`fixtures/cu-ceilings.json`, Agave 4.1 / platform-tools v1.54):**

| Benchmark case | `BVM1` CU | `BVM2` CU | Delta |
| --- | ---: | ---: | --- |
| `run, empty template` | 581 | **653** | +72 (interpreter: 121 CU) |
| `run, one system transfer` | 2,390 | **2,851** | +461 |
| `run, one system transfer with post-condition` | — | **3,376** | new (2-rule Lighthouse v2 trailer) |
| `run, inline empty template` | — | **2,066** | new (zero-rent `RunInline`) |
| `run, inline one system transfer` | — | **5,443** | new (zero-rent `RunInline`) |
| `run, payroll 8 rows` | 13,357 | **13,472** | +115 |
| `run, payroll 30 rows` | 46,435 | **46,110** | **−325** (interpreter 3,535 vs 5,096, −31%) |
| `run, sum 30 rows, no cpi` | 10,357 | **8,741** | **−1,616 (−15.6%)** (interpreter 6,129 vs 8,849) |
| `run, count loop 30 passes, no cpi` | 8,207 | **5,923** | **−2,284 (−27.8%)** |
| `run, oracle band, no cpi` | 1,037 | **1,375** | +338 |
| `run, guard signer group over 8 token accounts, no cpi` | — | **2,065** | new (`OP_GUARD_SIGNER_GROUP`, 105 CU/member) |
| `run, merkle allowlist 4-level proof, no cpi` | — | **2,563** | new (zero-rent `SHA256` + `VERIFY_MERKLE`) |
| `run, pda derivation, bump search` | 1,991 | **2,227** | +236 |
| `run, pda derivation, bump supplied` | 1,486 | **1,715** | +229 |
| `run, log and return 16 bytes` | 1,476 | **2,069** | +593 (2-slice attributed `OP_EMIT`) |
| `run, math opcodes, no cpi` | 2,500 | **3,544** | +1,044 |
| `run, introspection, no cpi` | 3,104 | **4,622** | +1,518 |
| `create template, payroll 30 rows` | 6,257 | **8,317** | +2,060 (`CapabilityManifest` + `callee_set_hash`) |

*(`run, registry open and update` is retired in `BVM2` because permanent rent-bearing `RegistryEntry` accounts were replaced by stateless `VERIFY_MERKLE` + `SHA256`.)*

- **Measured `BVM2` per-feature CU profile (`fixtures/cu-profile.json`):**

| Group | Feature | `BVM2` CU | Notes |
| --- | --- | ---: | --- |
| Run | Fixed cost of any run | **653** | parse, validate, allocate, one assertion |
| Run | `RunInline`, empty template | **2,066** | zero-rent ephemeral parse, verify, execute |
| Run | Post-condition trailer (1 SOL check) | **357** | pre-snapshot + post-check over 1 account (0 CU when unused) |
| Accounts | Unconstrained account | **59** | declared and supplied, zero borrow |
| Accounts | Account pinned to address / owner | **77** | 32-byte comparison |
| Accounts | Account with minimum length | **62** | length comparison |
| Inputs | `u64` / `pubkey` / 32-byte `bytes` input | **21 / 19 / 29** | decoded before execution (was 25 / 46 / 43) |
| Instructions | `REQUIRE` (Assertion) | **28** | beats `BVM1` (30) |
| Instructions | `MOVE` (copy `w64` register) | **35** | beats `BVM1` (47) |
| Instructions | `CONST` (`u64`) | **41** | pool load |
| Instructions | Structured `IF` / `ELSE` branch | **51** | `IF` + `ELSE` skip + `ENDIF` overhead |
| Instructions | Checked add (`u64 + u64`) | **80** | untagged bank, beats `BVM1` (83) |
| Instructions | Account data read (`u64`, fixed / dynamic) | **96 / 103** | fixed offset / register offset |
| Instructions | `GUARD_SIGNER_GROUP`, per token member | **105** | checks `owner`, `delegate`, `close_authority` |
| Instructions | `SHA256` (32-byte input) | **369** | `sol_sha256` syscall into `pk` bank |
| Instructions | `VERIFY_MERKLE` (depth 4, sorted) | **966** | 4 sorted SHA-256 levels + require |
| Instructions | PDA derivation (bump search / supplied bump) | **1,222 / 671** | beats `BVM1` (1,300 / 769) |
| Invocations | Cross-program invocation (System transfer, 2 accts, 12 B) | **1,699** | 174 CU/account, 0.0 CU/extra data byte |
| Batches | Iteration with one invocation | **1,484** | beats `BVM1` (1,516); fixed account/iter: **47** |
| Batches | Declared register, per iteration | **0.0** | zero-snapshot `carry_limit_*` partitioning |

- **Verified `BVM2` flagship template payload sizes (`fixtures/protocol-examples.json`, all 12/12 fit in 1 `CreateTemplate` tx ≤ 959 B legacy / 957 B v0):**

| Protocol template | `BVM1` bytes | `BVM2` bytes | Delta |
| --- | ---: | ---: | ---: |
| `jupiterOracleCheckedSwap` | 1,592 | 920 | −42.2% |
| `signedQuoteSettlement` | 1,362 | 802 | −41.1% |
| `orcaCompoundFees` | 826 | 724 | −12.3% |
| `kaminoLiquidateWithProof` | 664 | 684 | +3.0% (added `guardSignerGroup` + 2-owner pins) |
| `jupiterDepositExactOutput` | 692 | 668 | −3.5% |
| `pumpFunBuyBasket` | 717 | 661 | −7.8% |
| `kaminoRepaySwapOutput` | 722 | 630 | −12.7% |
| `pumpFunSellAll` | 712 | 626 | −12.1% |
| `jupiterDailyCapSwap` | 1,014 | 566 | −44.2% (zero-rent Merkle allowlist) |
| `tokenSweepIntoSwap` | 932 | 548 | −41.2% |
| `pythFreshPriceGate` | 892 | 528 | −40.8% |
| `orcaHarvestManyPositions` | 590 | 526 | −10.8% |

---

### Historical `BVM1` Mollusk benchmark log (archived)

#### 2026-09-26 22:28:56.668325 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 595 | -419 |
| run, one system transfer | 2403 | -535 |
| run, payroll 8 rows | 13371 | -1,618 |
| run, payroll 30 rows | 46713 | -5,028 |
| run, sum 30 rows, no cpi | 11017 | -7,191 |
| run, oracle band, no cpi | 1082 | -850 |
| run, pda derivation, bump search | 2012 | -4,003 |
| run, pda derivation, bump supplied | 1514 | -1,633 |
| create template, payroll 30 rows | 4443 | -2,374 |

#### 2026-09-21 02:50:02.559900 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | +104 |
| run, one system transfer | 2938 | -32 |
| run, payroll 8 rows | 14989 | -53 |
| run, payroll 30 rows | 51741 | -119 |
| run, sum 30 rows, no cpi | 18208 | +9 |
| run, oracle band, no cpi | 1932 | -33 |
| run, pda derivation, bump search | 6015 | +101 |
| run, pda derivation, bump supplied | 3147 | +100 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:45:41.322171 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 910 | +26 |
| run, one system transfer | 2970 | -4 |
| run, payroll 8 rows | 15042 | -4 |
| run, payroll 30 rows | 51860 | -4 |
| run, sum 30 rows, no cpi | 18199 | +26 |
| run, oracle band, no cpi | 1965 | +26 |
| run, pda derivation, bump search | 5914 | +26 |
| run, pda derivation, bump supplied | 3047 | +26 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:45:23.797628 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 884 | +2 |
| run, one system transfer | 2974 | +6 |
| run, payroll 8 rows | 15046 | +4 |
| run, payroll 30 rows | 51864 | +4 |
| run, sum 30 rows, no cpi | 18173 | +34 |
| run, oracle band, no cpi | 1939 | +7 |
| run, pda derivation, bump search | 5888 | +4 |
| run, pda derivation, bump supplied | 3021 | +5 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:45:05.516425 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 882 | -132 |
| run, one system transfer | 2968 | +30 |
| run, payroll 8 rows | 15042 | +53 |
| run, payroll 30 rows | 51860 | +119 |
| run, sum 30 rows, no cpi | 18139 | -69 |
| run, oracle band, no cpi | 1932 | -- |
| run, pda derivation, bump search | 5884 | -131 |
| run, pda derivation, bump supplied | 3016 | -131 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:39:18.723129 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | -4 |
| run, one system transfer | 2938 | -3 |
| run, payroll 8 rows | 14989 | -29 |
| run, payroll 30 rows | 51741 | -139 |
| run, sum 30 rows, no cpi | 18208 | -49 |
| run, oracle band, no cpi | 1932 | +6 |
| run, pda derivation, bump search | 6015 | -2 |
| run, pda derivation, bump supplied | 3147 | -- |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:33:51.246012 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1018 | +13 |
| run, one system transfer | 2941 | -17 |
| run, payroll 8 rows | 15018 | -21 |
| run, payroll 30 rows | 51880 | -241 |
| run, sum 30 rows, no cpi | 18257 | +88 |
| run, oracle band, no cpi | 1926 | +13 |
| run, pda derivation, bump search | 6017 | +13 |
| run, pda derivation, bump supplied | 3147 | +13 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:32:52.879784 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1005 | -- |
| run, one system transfer | 2958 | +31 |
| run, payroll 8 rows | 15039 | -871 |
| run, payroll 30 rows | 52121 | -3,709 |
| run, sum 30 rows, no cpi | 18169 | -- |
| run, oracle band, no cpi | 1913 | -- |
| run, pda derivation, bump search | 6004 | -- |
| run, pda derivation, bump supplied | 3134 | -- |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:29:27.578370 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1005 | -- |
| run, one system transfer | 2927 | -3 |
| run, payroll 8 rows | 15910 | +13 |
| run, payroll 30 rows | 55830 | +57 |
| run, sum 30 rows, no cpi | 18169 | -- |
| run, oracle band, no cpi | 1913 | -- |
| run, pda derivation, bump search | 6004 | -- |
| run, pda derivation, bump supplied | 3134 | -- |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:28:05.832136 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1005 | -9 |
| run, one system transfer | 2930 | -5 |
| run, payroll 8 rows | 15897 | +88 |
| run, payroll 30 rows | 55773 | +286 |
| run, sum 30 rows, no cpi | 18169 | +49 |
| run, oracle band, no cpi | 1913 | -19 |
| run, pda derivation, bump search | 6004 | -11 |
| run, pda derivation, bump supplied | 3134 | -13 |
| create template, payroll 30 rows | 6817 | -- |

#### 2026-09-21 02:26:28.912842 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | -- |
| run, one system transfer | 2935 | -- |
| run, payroll 8 rows | 15809 | -- |
| run, payroll 30 rows | 55487 | -- |
| run, sum 30 rows, no cpi | 18120 | -- |
| run, oracle band, no cpi | 1932 | -- |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3147 | -- |
| create template, payroll 30 rows | 6817 | -30 |

#### 2026-09-21 02:24:46.903980 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | -- |
| run, one system transfer | 2935 | -1 |
| run, payroll 8 rows | 15809 | -16 |
| run, payroll 30 rows | 55487 | -60 |
| run, sum 30 rows, no cpi | 18120 | -- |
| run, oracle band, no cpi | 1932 | -- |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3147 | -- |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:24:23.800965 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | +2 |
| run, one system transfer | 2936 | -15 |
| run, payroll 8 rows | 15825 | +12 |
| run, payroll 30 rows | 55547 | +122 |
| run, sum 30 rows, no cpi | 18120 | -3,004 |
| run, oracle band, no cpi | 1932 | +2 |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3147 | +1 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:23:40.884523 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1012 | -2 |
| run, one system transfer | 2951 | +8 |
| run, payroll 8 rows | 15813 | -25 |
| run, payroll 30 rows | 55425 | -157 |
| run, sum 30 rows, no cpi | 21124 | +3,004 |
| run, oracle band, no cpi | 1930 | -2 |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3146 | -1 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:21:27.302320 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | +1 |
| run, one system transfer | 2943 | -16 |
| run, payroll 8 rows | 15838 | -51 |
| run, payroll 30 rows | 55582 | -161 |
| run, sum 30 rows, no cpi | 18120 | +1 |
| run, oracle band, no cpi | 1932 | +1 |
| run, pda derivation, bump search | 6015 | +1 |
| run, pda derivation, bump supplied | 3147 | +1 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:20:47.501884 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1013 | -- |
| run, one system transfer | 2959 | +15 |
| run, payroll 8 rows | 15889 | -139 |
| run, payroll 30 rows | 55743 | -623 |
| run, sum 30 rows, no cpi | 18119 | -- |
| run, oracle band, no cpi | 1931 | -- |
| run, pda derivation, bump search | 6014 | -- |
| run, pda derivation, bump supplied | 3146 | -- |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:20:28.019597 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1013 | +1 |
| run, one system transfer | 2944 | -5 |
| run, payroll 8 rows | 16028 | +8 |
| run, payroll 30 rows | 56366 | +30 |
| run, sum 30 rows, no cpi | 18119 | +1 |
| run, oracle band, no cpi | 1931 | +1 |
| run, pda derivation, bump search | 6014 | +1 |
| run, pda derivation, bump supplied | 3146 | +1 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:19:52.403916 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1012 | -2 |
| run, one system transfer | 2949 | +6 |
| run, payroll 8 rows | 16020 | +203 |
| run, payroll 30 rows | 56336 | +841 |
| run, sum 30 rows, no cpi | 18118 | -2 |
| run, oracle band, no cpi | 1930 | -2 |
| run, pda derivation, bump search | 6013 | -2 |
| run, pda derivation, bump supplied | 3145 | -2 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:19:13.175016 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | -- |
| run, one system transfer | 2943 | -- |
| run, payroll 8 rows | 15817 | -1 |
| run, payroll 30 rows | 55495 | -1 |
| run, sum 30 rows, no cpi | 18120 | -- |
| run, oracle band, no cpi | 1932 | -- |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3147 | -- |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:18:43.192406 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | -- |
| run, one system transfer | 2943 | -17 |
| run, payroll 8 rows | 15818 | -119 |
| run, payroll 30 rows | 55496 | -471 |
| run, sum 30 rows, no cpi | 18120 | -- |
| run, oracle band, no cpi | 1932 | -- |
| run, pda derivation, bump search | 6015 | -- |
| run, pda derivation, bump supplied | 3147 | -- |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 02:18:13.785539 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1014 | +2 |
| run, one system transfer | 2960 | +46 |
| run, payroll 8 rows | 15937 | -207 |
| run, payroll 30 rows | 55967 | -999 |
| run, sum 30 rows, no cpi | 18120 | +2 |
| run, oracle band, no cpi | 1932 | +2 |
| run, pda derivation, bump search | 6015 | +2 |
| run, pda derivation, bump supplied | 3147 | +2 |
| create template, payroll 30 rows | 6847 | -- |

#### 2026-09-21 01:59:01.616126 UTC

Solana CLI Version: solana-cli 4.1.0 (src:d3f1f55c; feat:c763ae0a, client:Agave)

| Name | CUs | Delta |
|------|------|-------|
| run, empty template | 1012 | - new - |
| run, one system transfer | 2914 | - new - |
| run, payroll 8 rows | 16144 | - new - |
| run, payroll 30 rows | 56966 | - new - |
| run, sum 30 rows, no cpi | 18118 | - new - |
| run, oracle band, no cpi | 1930 | - new - |
| run, pda derivation, bump search | 6013 | - new - |
| run, pda derivation, bump supplied | 3145 | - new - |
| create template, payroll 30 rows | 6847 | - new - |

