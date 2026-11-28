# `RunInline` & Lighthouse v2 post-condition trailers

`BVM2` combines two zero-rent primitives that work together or independently:

1. **`RunInline` (`disc = 8`)** runs ephemeral `BVM2` bytecode directly inside the instruction data—**no template PDA, no upload transaction, and zero rent**.
2. **Caller-attached Lighthouse v2 post-condition trailers** append up to 16 outcome assertions to *any* `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` instruction — letting wallets and keepers safely bound outcomes inside Frame 1.

## Ephemeral execution with `RunInline`

`RunInline` accepts `0..=64` runtime accounts (no template account slot) and carries `program_bytes` directly in the instruction:

```text
[8: u8] | [run_flags: u8] | [program_len: u16] | program_bytes[1..=4096] | run_inputs | [trailer]
```

Before executing instruction 0, the program parses and verifies `program_bytes` through the exact same `ProgramView::verify` pipeline used at template finalization (skipping `callee_set_hash` SHA-256 because no account header is stored).

### Transaction size budgets

- **Legacy / v0 transactions (1,232-byte limit):** Templates up to **~250–400 bytes** (such as a 188-byte reserve sweep or a 246-byte Merkle-allowlisted transfer) fit comfortably alongside their account keys and inputs in one v0 transaction with zero rent.
- **Version 1 transactions (4,096-byte limit):** `MAX_INLINE_PAYLOAD_LEN = 4,096` prepares `RunInline` for Solana v1 transactions, where even full DeFi templates (500–920 bytes) run inline without creating a template PDA.

::: code-group

```ts [TypeScript]
import { postConditions } from '@jac0xb/ballista';
import { SYSTEM_PROGRAM_ADDRESS, buildKitRunInlineInstruction } from '@jac0xb/ballista/kit';

const ix = buildKitRunInlineInstruction({
  compiled,
  accounts: {
    systemProgram: { address: SYSTEM_PROGRAM_ADDRESS },
    vault: { address: vault.address, signer: vault },
    destination: { address: destination },
  },
  inputs: { reserve: 2_000_000n },
  postConditions: [postConditions.solMaxDebit('vault', 500_000_000n)],
});
```

```rust [Rust]
use ballista_sdk::{PostConditionBuilder, SYSTEM_PROGRAM_ID};

let ix = compiled
    .run_inline()
    .account("systemProgram", SYSTEM_PROGRAM_ID)
    .account("vault", vault)
    .account("destination", destination)
    .input("reserve", 2_000_000u64)
    .post_condition(PostConditionBuilder::new().sol_max_debit(1u8, 500_000_000))
    .instruction()?;
```

:::

**When to choose `RunInline` vs stored templates:**

- Use **`RunInline`** for one-off workflows, wallet-assembled guards, small templates (`<= 250 B` on v0), or testing without paying/reclaiming rent. Measured cost in Mollusk: **2,205 CU** for an empty inline run and **5,702 CU** for a 1-transfer inline run (vs 642 CU and 2,881 CU stored).
- Use **stored templates (`CreateTemplate` + `RunChecked`)** when many callers repeat the same workflow, when a multisig pins a template hash, or when saving transaction bytes on v0 matters. Stored templates are closable by default (`CloseTemplate` refunds 100% of rent) unless you opt into `immutable: true`.

## Caller-attached Lighthouse v2 post-condition trailers

Traditional transaction guards like Lighthouse v1 require extra instructions before and after your workflow plus a rent-bearing memory account to save pre-execution balances.

In Ballista `BVM2`, setting `RUN_FLAG_HAS_TRAILER` (`run_flags = 0x01`) on `Run`, `RunChecked`, `RunInline`, or `RunAsGrant` lets the caller — a wallet, aggregator, or intent router — append a compact binary trailer right after `run_inputs`. Ballista snapshots pre-state **before instruction 0** and checks post-state **after the template finishes** (and after dirty `grant.state` flushes, before `AUTO_CLOSE_ON_EXHAUST` closes `grant_pda`), all inside Frame 1 with zero extra instructions and zero rent.

When `RUN_FLAG_HAS_TRAILER == 0`, the trailer path is never entered: **0 bytes of stack and 0 CU overhead**. When active, a 1-transfer run with a 2-rule trailer measures **3,399 CU** total vs 2,881 CU without a trailer.

### The 7 post-condition assertions

Every `acct_idx: u8` indexes **`runtime_accounts`** (`0..runtime_accounts.len()`, excluding the template account on `Run`/`RunChecked`—so indices work identically on `Run`, `RunChecked`, and `RunInline`). Up to **16** assertions fit in **512 bytes**.

| Kind | Constant | Wire size | Pre-snapshot (before PC 0) | Post-assertion (after template) |
| ---: | --- | ---: | --- | --- |
| `1` | `PC_SOL_MIN_DELTA` | 10 B | `pre = acct.lamports()` | `(post as i128) - (pre as i128) >= min_delta` |
| `2` | `PC_SOL_MAX_DEBIT` | 10 B | `pre = acct.lamports()` | `pre.saturating_sub(post) <= max_debit` |
| `3` | `PC_TOKEN_MIN_DELTA` | 10 B | `0` if empty System-owned ATA, else SPL/Token-2022 `amount` (`64..72`) | SPL/Token-2022 `len >= 165`, `(post as i128) - (pre as i128) >= min_delta` |
| `4` | `PC_TOKEN_MAX_DEBIT` | 10 B | SPL/Token-2022 `len >= 165`, `amount` (`64..72`) | SPL/Token-2022 `len >= 165`, `pre.saturating_sub(post) <= max_debit` |
| `5` | `PC_TOKEN_AUTHORITY_UNCHANGED` | 2 B | SHA-256 of `owner(32..64) \|\| delegate..state(72..109) \|\| delegated_amount..close_authority(121..165)` | Post-run SHA-256 equals pre-snapshot hash |
| `6` | `PC_ACCOUNT_OWNER_IS` | 34 B | Validates `acct_idx < runtime_accounts.len()` | `acct.owner() == expected_owner` |
| `7` | `PC_ACCOUNT_DATA_EQ` | `5 + len` B | Validates `acct_idx` and `1 <= len <= 64` | `data[offset..offset+len] == expected` |

### Why `PC_TOKEN_AUTHORITY_UNCHANGED` matters

A malicious template or rogue CPI can leave a token account's balance untouched (passing `PC_TOKEN_MAX_DEBIT`) while calling `SPL::Approve` or `SPL::SetAuthority` to steal future control of the account. `PC_TOKEN_AUTHORITY_UNCHANGED` costs only **2 bytes** in the trailer and hashes `owner`, `delegate`, `state`, `delegated_amount`, and `close_authority` before and after the run—reversing any zero-debit authority hijack atomically.

### Safely running untrusted templates

Pair three post-conditions (only **23 bytes** total: `1 + 10 + 10 + 2`) to bound any swap template—even one you did not write:

```ts
import { postConditions } from '@jac0xb/ballista';
import { buildKitRunCheckedInstruction } from '@jac0xb/ballista/kit';

const ix = buildKitRunCheckedInstruction({
  compiled,
  templateAddress,
  accounts,
  inputs,
  postConditions: [
    postConditions.tokenMaxDebit('sourceAta', 1_000_000_000n), // spend at most 1 wSOL
    postConditions.tokenMinDelta('destinationAta', 150_000_000n), // receive at least 150 USDC (works even if ATA starts uncreated!)
    postConditions.tokenAuthorityUnchanged('sourceAta'), // block SPL::Approve / SetAuthority hijacks
  ],
});
```

### Error reporting

- **Malformed trailer** (0 or >16 assertions, unknown kind, truncated or trailing bytes, out-of-range account index, `len == 0` or `len > 64`) fails **before instruction 0** with `InvalidPostCondition` (`6031`). The context is the assertion index (`0..15`) or `0xFFFF` for framing errors.
- **Failed assertion** (including a non-token account on `PC_TOKEN_MAX_DEBIT` or `PC_TOKEN_AUTHORITY_UNCHANGED`) reverts the entire transaction with `PostConditionFailed` (`6032`) and the failing assertion index (`0..15`) in the high 16 bits. `explainRunError` decodes both automatically.
