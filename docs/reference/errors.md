<script setup>
import { data as facts } from '../.vitepress/theme/facts.data';
</script>

# Error codes

Ballista returns Solana custom program errors (`Custom(u32)`) packed as:

```text
code = kind | (context << 16)
```

- Low 16 bits (`kind`): **{{ facts.runtimeErrorCount }} runtime codes** (`6000..=6057`, `0x1770..=0x17A9`) and **{{ facts.verifierErrorCount }} verifier codes** (`6100..=6138`, `0x17D4..=0x17FA`), **{{ facts.totalErrorCount }} errors total**.
- High 16 bits (`context`): locates the failure.

Example: `0x00081782` (`530306`) decodes to `0x1782` (`6018`, `RequirementFailed`) at word program counter `8`.

Because Anchor programs also number custom errors from `6000` and callee errors pass through unchanged, always check transaction logs (`failedInvocation` / `explainRunError(code, compiled, { logs, expectedHeight })`) before decoding a code as Ballista's; see [Which program failed](/guide/errors-and-events#which-program-failed).

## Context meaning {#context}

For VM execution errors (including `BoundParamsOutOfRange`, `GrantStateOutOfBounds`, `InvalidDutchBounty`, and opcode-level `GrantRequired`), `context` is the **word program counter (`pc`)** in the 4-byte-aligned code stream. Seven errors carry a different context:

| Kind | Name | Context meaning |
| ---: | --- | --- |
| `6010` | `InvalidRunInputs` | `0..fixed_count` = fixed input index; `fixed + row * row_count + j` = row input `j` in `row`; `0xFFFF` = truncated group prefix, unexpected trailing bytes, or `> 1,024` input bytes |
| `6012` | `InvalidAccountRange` | Out-of-range account count (including extra accounts on lifecycle/grant/fee instructions) or batch iteration count |
| `6023` | `AccountConstraintFailed` | Runtime account index (`0..63`, where `0` is the first runtime account after prefix accounts) |
| `6024` | `CpiAccountLimitExceeded` | Total CPI account count that exceeded `64` (never a PC) |
| `6031` | `InvalidPostCondition` | Invalid post-condition index (`0..15`), or `0xFFFF` for framing/length/EOF errors |
| `6032` | `PostConditionFailed` | Failing post-condition index (`0..15`) |
| `6138` | `VaultPolicyNotEligible` | 16-bit missing capability mask `(CAP_VAULT_ELIGIBLE_REQUIREMENTS & !cap_flags) as u16` |

Lifecycle, header, grant-setup, and fee-config errors (`6000`, `6001`, `6003`..`6009`, `6033`..`6044`, `6046`, `6047`, `6051`..`6057`, and manifest-level `6045`) carry `context = 0`. Verifier errors (`6100..=6137`) carry the offending word `pc`, account index, input index, register index, CPI index, or table index where applicable.

## Runtime codes (`6000..=6057`)

All **{{ facts.runtimeErrorCount }}** runtime variants match `fixtures/runtime-error-names.txt` and `RUNTIME_ERROR_NAMES` in exact order:

| Code | Hex | Name | Meaning |
| ---: | --- | --- | --- |
| `6000` | `0x1770` | `InvalidInstructionData` | Unknown discriminator, truncated/trailing bytes, unknown flag bits, or mismatched freeze flag and zero authority |
| `6001` | `0x1771` | `InvalidTemplateAccount` | Wrong PDA address, owner, discriminator, version, or corrupt header |
| `6002` | `0x1772` | `InvalidTemplateProgram` | Stored or inline program failed parsing |
| `6003` | `0x1773` | `TemplateNotUploading` | `WriteTemplateChunk`, `FinalizeTemplate`, or `CancelTemplate` on a finalized template |
| `6004` | `0x1774` | `TemplateNotFinalized` | `Run`, `RunChecked`, `CloseTemplate`, or `CreateGrant` on an uploading template |
| `6005` | `0x1775` | `TemplateImmutable` | `CloseTemplate` called on a template created with `TEMPLATE_FLAG_IMMUTABLE` |
| `6006` | `0x1776` | `InvalidCreator` | Signer does not match `header.creator` |
| `6007` | `0x1777` | `InvalidChunkOffset` | Chunk `offset != written_len`, overflow past `payload_len`, or incomplete payload at finalize |
| `6008` | `0x1778` | `HashMismatch` | `SHA-256(payload)` mismatch at `CreateTemplate`, `FinalizeTemplate`, `RunChecked`, or `RunAsGrant` |
| `6009` | `0x1779` | `CapabilityMismatch` | Template `CapabilityManifest.cap_flags` lacks required bits in `RunChecked` |
| `6010` | `0x177A` | `InvalidRunInputs` | Run input decoding failed (bad bool, truncated value, group prefix, or trailing bytes) |
| `6011` | `0x177B` | `InvalidRuntimeAccount` | Dynamic account read offset/length out of bounds at runtime |
| `6012` | `0x177C` | `InvalidAccountRange` | Account count or batch iteration count invalid |
| `6013` | `0x177D` | `InvalidRegister` | Out-of-range register index at runtime |
| `6014` | `0x177E` | `TypeMismatch` | Runtime type mismatch |
| `6015` | `0x177F` | `InvalidBoolData` | Non-`0`/`1` byte read as `bool` from account, bound params, grant state, bytes slice, or instruction data |
| `6016` | `0x1780` | `ArithmeticOverflow` | Checked arithmetic, shift-left, `pow10`, `signedDelta`, cast, or narrowing encode / grant state write overflow |
| `6017` | `0x1781` | `DivisionByZero` | Division, remainder, or `mulDiv` divisor is zero |
| `6018` | `0x1782` | `RequirementFailed` | `OP_REQUIRE` evaluated to `false` |
| `6019` | `0x1783` | `CpiDataTooLarge` | Encoded CPI instruction data exceeded `max_data_len` |
| `6020` | `0x1784` | `InvalidPdaDerivation` | Seed > 32 B, bump > 255, or derived hash lies on the Ed25519 curve |
| `6021` | `0x1785` | `MissingReturnData` | `OP_CAPTURE_RETURN_DATA` saw empty return data or no prior CPI |
| `6022` | `0x1786` | `ReturnDataMismatch` | Return data was set by a different program than expected |
| `6023` | `0x1787` | `AccountConstraintFailed` | Runtime account failed its `AccountConstraint` v2 (at run start or `OP_REVALIDATE_ACCOUNT`, including `ACCOUNT_VAULT_SIGNER != active_vault_pda`) |
| `6024` | `0x1788` | `CpiAccountLimitExceeded` | CPI declared accounts plus forwarded group exceeded 64 |
| `6025` | `0x1789` | `LoopCountExceeded` | `OP_REPEAT` runtime count exceeded `max_passes` |
| `6026` | `0x178A` | `InstructionOutOfRange` | Introspection instruction index, account position, or byte range out of bounds |
| `6027` | `0x178B` | `BytesOutOfRange` | `OP_READ_BYTES` or `OP_SLICE_BYTES` offset/length exceeded slice bounds |
| `6028` | `0x178C` | `WritableAccountBytesRead` | Zero-copy `OP_READ_ACCOUNT(BYTES)` attempted on a writable account |
| `6029` | `0x178D` | `StrictReadonlyViolation` | Writable CPI meta aliased `template_pda`, `grant_pda` (in `RunAsGrant`), or a `STRICT_READONLY` runtime slot |
| `6030` | `0x178E` | `SignerGroupViolation` | `OP_GUARD_SIGNER_GROUP` rejected an unauthorized writable member or unsorted/duplicate group |
| `6031` | `0x178F` | `InvalidPostCondition` | Caller-attached post-condition trailer is malformed |
| `6032` | `0x1790` | `PostConditionFailed` | Caller-attached Lighthouse post-condition assertion failed |
| `6033` | `0x1791` | `AccountNotWritable` | Required writable account (`creator`, `template`, `payer`, `grant_pda`, `rent_recipient`, `fee_config` on init/update, active `treasury`, or explicit `VaultOwnerInvoke` mask) is not writable |
| `6034` | `0x1792` | `InvalidGrantAccount` | Wrong owner, invalid PDA derivation, corrupt `GrantAccountHeader`, or already initialized at `CreateGrant` |
| `6035` | `0x1793` | `InvalidGrantOwner` | Signer does not match `grant.owner` on `RevokeGrant` or non-expirable `CloseGrant` |
| `6036` | `0x1794` | `InvalidGrantDelegate` | `RunAsGrant` `caller` does not match `grant.delegate` (private grant) |
| `6037` | `0x1795` | `GrantRevoked` | `RunAsGrant` attempted on a revoked grant |
| `6038` | `0x1796` | `GrantExpired` | `RunAsGrant` attempted after `expiry_ts` (`expiry_ts > 0 && now > expiry_ts`) |
| `6039` | `0x1797` | `GrantNotReady` | `RunAsGrant` attempted before `ready_slot` (`ready_slot > 0 && slot < ready_slot`) |
| `6040` | `0x1798` | `GrantExhausted` | `RunAsGrant` when `max_runs > 0 && runs_used >= max_runs` (or `runs_used == u32::MAX`) |
| `6041` | `0x1799` | `GrantNotExpired` | Permissionless `CloseGrant` attempted while `expiry_ts > 0 && now <= expiry_ts` |
| `6042` | `0x179A` | `InvalidRentRecipient` | `rent_recipient != grant.owner` (permissionless `CloseGrant` / `AUTO_CLOSE_ON_EXHAUST`) or `rent_recipient == grant_pda` |
| `6043` | `0x179B` | `BoundParamsHashMismatch` | `RunAsGrant` `sha256(bound_params) != grant.bound_params_hash` |
| `6044` | `0x179C` | `TemplateNotVaultEligible` | `CreateGrant` or `RunAsGrant` template lacks `CAP_VAULT_ELIGIBLE` |
| `6045` | `0x179D` | `GrantRequired` | Vault/grant-only template (`CAP_USES_VAULT_SIGNING \| CAP_USES_GRANT_STATE`), constraint, or opcode executed outside `RunAsGrant` (`context = 0` or `pc`) |
| `6046` | `0x179E` | `InvalidVaultAccount` | `vault_pda` fails PDA derivation check or is owned by Ballista |
| `6047` | `0x179F` | `SelfReentryForbidden` | `VaultOwnerInvoke` attempted `target_program == BALLISTA_ID` |
| `6048` | `0x17A0` | `BoundParamsOutOfRange` | `OP_READ_BOUND_PARAM` offset/length out of bounds (or dyn len `0` / `> 1,024`) |
| `6049` | `0x17A1` | `GrantStateOutOfBounds` | `OP_READ_GRANT_STATE` / `OP_WRITE_GRANT_STATE` exceeds `grant.state_len` |
| `6050` | `0x17A2` | `InvalidDutchBounty` | `OP_DUTCH_BOUNTY` called with `min_bounty > max_bounty` |
| `6051` | `0x17A3` | `GrantTemplateMismatch` | `RunAsGrant` `accounts[0]` does not match `grant.policy_template` |
| `6052` | `0x17A4` | `InvalidFeeConfig` | Wrong `fee_config` PDA, wrong owner, System-owned with `data_len > 0`, corrupt or wrong-bump `FeeConfigHeader`, or `fee_config == payer` on `InitFeeConfig` |
| `6053` | `0x17A5` | `FeeConfigAlreadyInitialized` | `InitFeeConfig` called when canonical `fee_config` PDA is already owned by Ballista |
| `6054` | `0x17A6` | `InvalidFeeAuthority` | `InitFeeConfig` `program_data` PDA/owner/layout/`Option::None`/upgrade-authority mismatch, `UpdateFeeConfig` signer `!= current.authority`, or `authority == fee_config \|\| program_id` |
| `6055` | `0x17A7` | `FeeConfigFrozen` | `UpdateFeeConfig` called when `current.authority == [0; 32]` (permanently frozen) |
| `6056` | `0x17A8` | `FeeExceedsCap` | `template_fee_lamports > 100,000,000` (`0.1 SOL`) or `grant_fee_lamports > 20,000,000` (`0.02 SOL`) |
| `6057` | `0x17A9` | `InvalidFeeTreasury` | `treasury == [0; 32]`, `fee_config`, or `program_id`; or on charged creation (`fee > 0`): missing treasury, address `!= config.treasury`, Ballista-owned, or aliases `template`/`grant_pda`/`vault_pda`/`fee_config` |

Missing signatures return Solana's built-in `MissingRequiredSignature`, insufficient accounts return `NotEnoughAccountKeys`, and wrong System Program or non-executable target program returns `IncorrectProgramId`.

## Verifier codes (`6100..=6138`)

Raised by `CreateTemplate`, `FinalizeTemplate`, and `RunInline`. All **{{ facts.verifierErrorCount }}** variants match `fixtures/verifier-error-names.txt` and `VERIFIER_ERROR_NAMES` in exact order:

| Code | Hex | Name | Meaning |
| ---: | --- | --- | --- |
| `6100` | `0x17D4` | `Truncated` | Payload shorter than header or section offsets require |
| `6101` | `0x17D5` | `PayloadTooLarge` | Payload exceeds `10,240` B (stored) or `4,096` B (`RunInline`) |
| `6102` | `0x17D6` | `InvalidMagic` | Payload does not start with `BVM2` |
| `6103` | `0x17D7` | `UnsupportedVersion` | Bytecode version is not `2` |
| `6104` | `0x17D8` | `InvalidReservedBytes` | Non-zero reserved byte or unknown header flag |
| `6105` | `0x17D9` | `SectionLengthMismatch` | Precomputed section offsets do not match counts or exact payload length |
| `6106` | `0x17DA` | `CountOverflow` | Arithmetic overflow computing section sizes |
| `6107` | `0x17DB` | `TooManyAccounts` | `fixed + batch_stride * batch_max > 64` or `batch_stride > 16` |
| `6108` | `0x17DC` | `TooManyInputs` | `fixed + row > 32`, `row > 8`, or `fixed + row * max > 256` |
| `6109` | `0x17DD` | `TooManyRegisters` | Bank size exceeds `64`/`32`/`32`/`32` or `carry_limit_* > regs_*` |
| `6110` | `0x17DE` | `TooManyInstructions` | `0` code words, `> 1,024` words, or `> 512` instructions |
| `6111` | `0x17DF` | `InvalidBatch` | Malformed batch metadata or `FOREACH` without batch (or batch without `FOREACH`) |
| `6112` | `0x17E0` | `InvalidAccountConstraint` | Invalid flags (including row/signer/executable conflicts on `ACCOUNT_VAULT_SIGNER`), duplicate/out-of-range owners, or bad discriminator pin |
| `6113` | `0x17E1` | `InvalidInput` | Unknown `input_type`, non-zero reserved byte, or invalid `max_len` |
| `6114` | `0x17E2` | `InvalidInstruction` | Unknown opcode, truncated multi-word instruction, or non-canonical unused field |
| `6115` | `0x17E3` | `InvalidCpi` | Invalid CPI descriptor, privilege escalation, `OP_INVOKE_VAULT_SIGNED` missing `ACCOUNT_VAULT_SIGNER`, or unreferenced CPI descriptor |
| `6116` | `0x17E4` | `InvalidCpiAccount` | Invalid or unreferenced `CpiAccountRecord`, or incompatible mutability/signer flags |
| `6117` | `0x17E5` | `InvalidDataSegment` | Invalid or unreferenced `DataSegment` |
| `6118` | `0x17E6` | `InvalidConst` | Unreferenced `ConstU64` entry or count `> 128` |
| `6119` | `0x17E7` | `InvalidPubkey` | Unreferenced `PubkeyRecord` entry or count `> 128` |
| `6120` | `0x17E8` | `InvalidRegister` | Out-of-range register index in its typed bank |
| `6121` | `0x17E9` | `RegisterNotInitialized` | Register read before definite initialization on all paths |
| `6122` | `0x17EA` | `TypeMismatch` | Instruction operand has the wrong static `RegType` |
| `6123` | `0x17EB` | `InvalidBlobRange` | Constant or literal segment points outside `blob` or exceeds `1,024` B |
| `6124` | `0x17EC` | `ExcessiveCpiExpansion` | Worst-case expanded CPIs exceed `64` |
| `6125` | `0x17ED` | `ExcessiveComputeUnits` | Static `worst_case_vm_cu` exceeds `400,000` |
| `6126` | `0x17EE` | `InvalidFlags` | Invalid opcode sub-flags or reserved flag bits |
| `6127` | `0x17EF` | `InvalidCarry` | Loop writes `r < carry_limit_B` that was unset pre-loop, changed type, or grew `bytes` max length |
| `6128` | `0x17F0` | `ReadOutOfBounds` | Static-offset account read exceeds `min_data_len`, or static `bound_params`/`grant.state` read/write exceeds `1,024`/`128` B |
| `6129` | `0x17F1` | `TooManyCpiAccounts` | CPI descriptor lists `> 64` accounts |
| `6130` | `0x17F2` | `InvalidReturnData` | `OP_CAPTURE_RETURN_DATA` without prior CPI or non-executable `expected_prog` |
| `6131` | `0x17F3` | `InvalidMinIterations` | `batch_min_iterations > batch_max_iterations` or non-zero without a batch |
| `6132` | `0x17F4` | `TooManyAccountGroups` | `account_group_count > 8` |
| `6133` | `0x17F5` | `InvalidLoop` | More than 8 loops, nested loop, `BREAK_IF` outside loop, or row ref in `REPEAT` |
| `6134` | `0x17F6` | `InvalidBranch` | `IF`/`ELSE`/`ENDIF` mismatch, depth `> 4`, `skip < 3`, or branch crossing a loop boundary |
| `6135` | `0x17F7` | `InvalidOutput` | `OP_EMIT` or `OP_SET_RETURN_DATA` breaks tag, size, loop, or post-CPI rules |
| `6136` | `0x17F8` | `InvalidIntrospection` | `OP_IX_META` / `OP_IX_READ` targets an account not pinned to the Instructions sysvar |
| `6137` | `0x17F9` | `InvalidAccountGroup` | Out-of-range group index or invalid `GUARD_SIGNER_GROUP` flags / `allowed_mask` |
| `6138` | `0x17FA` | `VaultPolicyNotEligible` | Template uses vault/grant/Dutch-bounty features (`CAP_VAULT_FEATURE_MASK != 0`) but fails the Strict Vault Gate (`context = missing_mask`) |
