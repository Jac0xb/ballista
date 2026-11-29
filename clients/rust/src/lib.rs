//! Rust client for Ballista `BVM2` + Lighthouse v2: template addresses, lifecycle and run
//! instruction codecs (`CreateTemplate`, `BeginTemplate`, `WriteTemplateChunk`,
//! `FinalizeTemplate`, `CancelTemplate`, `CloseTemplate`, `Run`, `RunChecked`, `RunInline`),
//! caller-attached Lighthouse v2 post-condition trailers, typed run input encoding, bytecode
//! inspection & disassembly, `BEV2` / 2-slice `OP_EMIT` log decoding, and the declarative
//! [`template`] DSL + compiler.
//!
//! Authoring from Rust uses [`template`], a declarative API that mirrors the TypeScript SDK's
//! `defineTemplate` / `defineModule` one to one and compiles to byte-for-byte identical `BVM2`
//! payloads, with typed register banks (`w64`, `w128`, `pk`, `bytes`), structured `if/else`,
//! `break_if`, stateless Merkle allowlists, signer-group guards, and compile-time module inlining.
//! [`template::CompiledTemplate::run`] builds `Run`, `RunChecked`, and `RunInline` instructions by
//! name with optional [`PostConditionBuilder`] assertions. Without the definition, the raw
//! instruction builders take account metas in declaration order and inputs encoded with
//! [`RunInputs`]. [`program_data`], [`decode_run_event`], and [`decode_emit_event`] read `BEV2`
//! run events and template-attributed `OP_EMIT` records back from transaction logs.

use ballista_common::instruction::{
    encode_begin_template, encode_cancel_template, encode_close_template, encode_create_template,
    encode_finalize_template, encode_run, encode_run_checked, encode_run_inline,
    encode_write_template_chunk,
};
use solana_program::{
    instruction::{AccountMeta, Instruction},
    pubkey,
    pubkey::Pubkey,
};

mod fee;
mod grant;
mod inspect;
mod logs;
pub mod template;
mod trailer;

pub use ballista_common;
pub use ballista_common::instruction::{
    encode_init_fee_config, encode_update_fee_config, FeeConfigIxHeader, RunFlags,
    FEE_CONFIG_IX_HEADER_LEN, FEE_UPDATE_FLAGS_MASK, FEE_UPDATE_FLAG_FREEZE_AUTHORITY,
    IX_BEGIN_TEMPLATE, IX_CANCEL_TEMPLATE, IX_CLOSE_GRANT, IX_CLOSE_TEMPLATE, IX_CREATE_GRANT,
    IX_CREATE_TEMPLATE, IX_FINALIZE_TEMPLATE, IX_INIT_FEE_CONFIG, IX_REVOKE_GRANT, IX_RUN,
    IX_RUN_AS_GRANT, IX_RUN_CHECKED, IX_RUN_INLINE, IX_UPDATE_FEE_CONFIG, IX_VAULT_OWNER_INVOKE,
    IX_WRITE_TEMPLATE_CHUNK, RUN_FLAG_HAS_TRAILER, VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS,
};
pub use ballista_common::template::{
    decode_ballista_error, disassemble, encode_base58, encode_post_conditions,
    fee_config_header_mut, format_manifest, CapabilityManifest, DecodedError, ErrorSource,
    FeeConfigAccount, FeeConfigAccountError, FeeConfigHeader, GrantAccount, GrantAccountError,
    GrantAccountHeader, PostCondition, PostConditionError, PostConditionTrailer, ProgramBuilder,
    Segment, TemplateAccount, TemplateAccountError, TemplateAccountHeader, ACCOUNT_VAULT_SIGNER,
    BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS, CAP_ALL_PROGRAMS_PINNED, CAP_ALL_READS_DISCRIMINATED,
    CAP_ALL_READS_PINNED, CAP_DELEGATES_SIGNER_TO_CPI, CAP_EFFECT_MASK, CAP_FLAGS_MASK,
    CAP_FORWARDS_UNSCANNED_GROUP, CAP_HAS_BATCH, CAP_HAS_GROUPS, CAP_IMMUTABLE, CAP_NO_CLOCK,
    CAP_NO_CLOCK_BRANCH, CAP_NO_DYNAMIC_WRITABLE, CAP_NO_SELF_REENTRY, CAP_NO_SIGNER_DELEGATION,
    CAP_NO_UNSCANNED_GROUPS, CAP_SAFETY_MASK, CAP_STRICT_READONLY_COMPLETE, CAP_USES_CLOCK,
    CAP_USES_DUTCH_BOUNTY, CAP_USES_EMIT, CAP_USES_GRANT_STATE, CAP_USES_INTROSPECTION,
    CAP_USES_RETURN_DATA, CAP_USES_VAULT_SIGNING, CAP_VAULT_ELIGIBLE,
    CAP_VAULT_ELIGIBLE_REQUIREMENTS, CAP_VAULT_FEATURE_MASK, CAP_ZERO_CPI,
    DEFAULT_GRANT_FEE_LAMPORTS, DEFAULT_TEMPLATE_FEE_LAMPORTS, EMPTY_BOUND_PARAMS_HASH,
    FEE_CONFIG_ACCOUNT_DISCRIMINATOR, FEE_CONFIG_ACCOUNT_LEN, FEE_CONFIG_ACCOUNT_VERSION,
    FEE_CONFIG_FLAGS_MASK, FEE_CONFIG_SEED, GRANT_ACCOUNT_DISCRIMINATOR, GRANT_ACCOUNT_HEADER_LEN,
    GRANT_ACCOUNT_VERSION, GRANT_CREATE_FLAGS_MASK, GRANT_FLAGS_MASK,
    GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST, GRANT_FLAG_PUBLIC_DELEGATE, GRANT_FLAG_REVOKED, GRANT_SEED,
    MAX_BOUND_PARAMS_BYTES, MAX_GRANT_FEE_LAMPORTS, MAX_GRANT_STATE_LEN, MAX_TEMPLATE_FEE_LAMPORTS,
    PC_ACCOUNT_DATA_EQ, PC_ACCOUNT_OWNER_IS, PC_SOL_MAX_DEBIT, PC_SOL_MIN_DELTA,
    PC_TOKEN_AUTHORITY_UNCHANGED, PC_TOKEN_MAX_DEBIT, PC_TOKEN_MIN_DELTA, PROGRAM_DATA_HEADER_LEN,
    TEMPLATE_FLAG_IMMUTABLE, UPGRADEABLE_LOADER_STATE_PROGRAM_DATA, VAULT_SEED,
};
pub use fee::{
    decode_fee_config_account, find_fee_config_address, find_fee_config_pda,
    find_program_data_address, find_program_data_pda, init_fee_config,
    init_fee_config_for_program, init_fee_config_instruction,
    init_fee_config_instruction_for_program, update_fee_config, update_fee_config_for_program,
    update_fee_config_instruction, update_fee_config_instruction_for_program, FeeError,
    InitFeeConfigParams, UpdateFeeConfigParams, BPF_LOADER_UPGRADEABLE_PROGRAM_ID,
};
pub use grant::{
    check_strict_vault_gate, close_grant, close_grant_for_program, close_grant_instruction,
    close_grant_instruction_for_program, compute_dutch_bounty, create_grant,
    create_grant_for_program, create_grant_instruction, create_grant_instruction_for_program,
    decode_grant_account, decode_missing_vault_capabilities, encode_bound_params,
    find_grant_address, find_grant_pda, find_policy_vault_address, find_policy_vault_pda,
    hash_bound_params, is_vault_eligible, missing_vault_eligibility_caps, revoke_grant,
    revoke_grant_for_program, revoke_grant_instruction, revoke_grant_instruction_for_program,
    run_as_grant, run_as_grant_for_program, run_as_grant_instruction,
    run_as_grant_instruction_for_program, try_hash_bound_params, vault_owner_invoke,
    vault_owner_invoke_for_program, vault_owner_invoke_instruction,
    vault_owner_invoke_instruction_for_program, BoundParamField, BoundParamsBuilder,
    CreateGrantParams, GrantError, RunAsGrantParams, VaultOwnerInvokeParams,
};
pub use inspect::{
    disassemble_template, inspect_template, inspect_template_with_options, BankStats,
    TemplateInspection,
};
pub use logs::{
    decode_ballista_failure, decode_emit_event, decode_run_event, failed_invocation,
    failed_program, program_data, BallistaOutput, EmitEvent, FailedInvocation, LogError,
    ProgramDataLine, RunEvent, RunOrigin, GRANT_EMIT_ORIGIN_LEN, RUN_EVENT_LEN,
    RUN_EVENT_ORIGIN_GRANT, RUN_EVENT_ORIGIN_INLINE, RUN_EVENT_ORIGIN_STORED,
};
pub use trailer::{
    decode_post_condition_trailer, encode_post_condition_specs, PostConditionBuilder,
    PostConditionSpec, PostConditionTarget, TrailerError,
};

/// Default Ballista `BVM2` program address used by helpers without `_for_program`.
/// Pass your own deployment address to the `_for_program` variants when targeting a custom cluster
/// or deployment.
pub const ID: Pubkey = pubkey!("BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR");
pub const BALLISTA_ID: Pubkey = ID;
pub const SYSTEM_PROGRAM_ID: Pubkey = pubkey!("11111111111111111111111111111111");
pub const TOKEN_PROGRAM_ID: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
/// Token-2022. Its token accounts share the SPL Token layout's first 165 bytes.
pub const TOKEN_2022_PROGRAM_ID: Pubkey = pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const ASSOCIATED_TOKEN_PROGRAM_ID: Pubkey =
    pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
/// The Instructions sysvar. Introspecting templates declare it as a fixed account pinned to this
/// address; pass it read-only, as `AccountMeta::new_readonly(INSTRUCTIONS_SYSVAR_ID, false)`.
pub const INSTRUCTIONS_SYSVAR_ID: Pubkey = pubkey!("Sysvar1nstructions1111111111111111111111111");
/// The Ed25519 signature-verification precompile.
pub const ED25519_PROGRAM_ID: Pubkey = pubkey!("Ed25519SigVerify111111111111111111111111111");
pub const TEMPLATE_SEED: &[u8] = b"template";

pub fn find_template_pda(creator: &Pubkey, template_id: u16) -> (Pubkey, u8) {
    find_template_pda_for_program(creator, template_id, &ID)
}

/// Derives a template address under a specific deployment of the program.
pub fn find_template_pda_for_program(
    creator: &Pubkey,
    template_id: u16,
    program_id: &Pubkey,
) -> (Pubkey, u8) {
    Pubkey::find_program_address(
        &[TEMPLATE_SEED, creator.as_ref(), &template_id.to_le_bytes()],
        program_id,
    )
}

pub fn template_hash(payload: &[u8]) -> [u8; 32] {
    solana_sha256_hasher::hash(payload).to_bytes()
}

/// Encodes run inputs in the order the template declares them.
///
/// Run data is: one length byte per declared account group, the fixed input values (including
/// `BVM2` narrow wire types `u8`, `u16`, `u32`, `i32`), then one row of values per batch
/// iteration. Call [`RunInputs::groups`] first when the template declares groups.
///
/// ```
/// use ballista_sdk::RunInputs;
///
/// let inputs = RunInputs::new().bool(true).u8(5).u16(500).u64(55_000).finish();
/// assert_eq!(inputs[0], 1);
/// assert_eq!(inputs[1], 5);
/// assert_eq!(&inputs[2..4], &500u16.to_le_bytes());
/// assert_eq!(&inputs[4..12], &55_000u64.to_le_bytes());
/// ```
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RunInputs {
    bytes: Vec<u8>,
}

impl RunInputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// The account-group length prefix: one byte per declared group, in declaration order. Must
    /// come before any value.
    pub fn groups(mut self, lengths: &[u8]) -> Self {
        assert!(
            self.bytes.is_empty(),
            "group lengths come before the input values"
        );
        self.bytes.extend_from_slice(lengths);
        self
    }

    pub fn bool(mut self, value: bool) -> Self {
        self.bytes.push(u8::from(value));
        self
    }

    pub fn u8(mut self, value: u8) -> Self {
        self.bytes.push(value);
        self
    }

    pub fn u16(mut self, value: u16) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u32(mut self, value: u32) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i32(mut self, value: i32) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u64(mut self, value: u64) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i64(mut self, value: i64) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u128(mut self, value: u128) -> Self {
        self.bytes.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn pubkey(mut self, value: &Pubkey) -> Self {
        self.bytes.extend_from_slice(value.as_ref());
        self
    }

    /// A `bytes` input: a little-endian `u16` length followed by the bytes.
    pub fn bytes(mut self, value: &[u8]) -> Self {
        let len = u16::try_from(value.len()).expect("bytes inputs are at most 1,024 bytes");
        self.bytes.extend_from_slice(&len.to_le_bytes());
        self.bytes.extend_from_slice(value);
        self
    }

    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// An Anchor instruction discriminator: the first eight bytes of `sha256("global:<name>")`.
pub fn anchor_discriminator(name: &str) -> [u8; 8] {
    let hash = solana_sha256_hasher::hashv(&[b"global:", name.as_bytes()]).to_bytes();
    let mut discriminator = [0; 8];
    discriminator.copy_from_slice(&hash[..8]);
    discriminator
}

/// An Anchor account discriminator: the first eight bytes of `sha256("account:<Name>")`, used with
/// `BVM2` `Account::discriminator(...)` pins.
pub fn anchor_account_discriminator(name: &str) -> [u8; 8] {
    let hash = solana_sha256_hasher::hashv(&[b"account:", name.as_bytes()]).to_bytes();
    let mut discriminator = [0; 8];
    discriminator.copy_from_slice(&hash[..8]);
    discriminator
}

fn template_flags(immutable: bool) -> u8 {
    if immutable {
        TEMPLATE_FLAG_IMMUTABLE
    } else {
        0
    }
}

pub(crate) fn combine_run_data(
    input_bytes: &[u8],
    trailer_bytes: Option<&[u8]>,
) -> (RunFlags, Vec<u8>) {
    match trailer_bytes {
        Some(trailer) if !trailer.is_empty() => {
            let mut combined = Vec::with_capacity(input_bytes.len() + trailer.len());
            combined.extend_from_slice(input_bytes);
            combined.extend_from_slice(trailer);
            (RunFlags::HAS_TRAILER, combined)
        }
        _ => (RunFlags::NONE, input_bytes.to_vec()),
    }
}

/// Builds a one-shot `CreateTemplate` (`IX_CREATE_TEMPLATE = 0`) instruction without a trailing
/// fee `treasury` account (valid when `FeeConfig` is uninitialized or `template_fee_lamports == 0`).
/// Automatically derives and appends the read-only singleton `FeeConfig` PDA at index 3.
/// When `immutable` is `true`, sets `TEMPLATE_FLAG_IMMUTABLE` so the template cannot be closed
/// after finalization.
pub fn create_template_instruction(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload: &[u8],
) -> Instruction {
    create_template_instruction_with_fee_for_program(
        creator,
        template_id,
        immutable,
        payload,
        None,
        &ID,
    )
}

/// [`create_template_instruction`] for the deployment at `program_id`.
pub fn create_template_instruction_for_program(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    create_template_instruction_with_fee_for_program(
        creator,
        template_id,
        immutable,
        payload,
        None,
        program_id,
    )
}

/// Builds a one-shot `CreateTemplate` (`IX_CREATE_TEMPLATE = 0`) instruction under [`crate::ID`],
/// appending the read-only `FeeConfig` PDA at index 3 and, when `treasury` is `Some`, a writable
/// `treasury` account at index 4 (required whenever on-chain `template_fee_lamports > 0`).
pub fn create_template_instruction_with_fee(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload: &[u8],
    treasury: Option<Pubkey>,
) -> Instruction {
    create_template_instruction_with_fee_for_program(
        creator,
        template_id,
        immutable,
        payload,
        treasury,
        &ID,
    )
}

/// [`create_template_instruction_with_fee`] for the deployment at `program_id`.
pub fn create_template_instruction_with_fee_for_program(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload: &[u8],
    treasury: Option<Pubkey>,
    program_id: &Pubkey,
) -> Instruction {
    let (template, _) = find_template_pda_for_program(&creator, template_id, program_id);
    let (fee_config, _) = find_fee_config_address(program_id);
    let hash = template_hash(payload);
    let data = encode_create_template(template_id, template_flags(immutable), &hash, payload);
    let mut accounts = Vec::with_capacity(4 + usize::from(treasury.is_some()));
    accounts.push(AccountMeta::new(creator, true));
    accounts.push(AccountMeta::new(template, false));
    accounts.push(AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false));
    accounts.push(AccountMeta::new_readonly(fee_config, false));
    if let Some(treasury) = treasury {
        accounts.push(AccountMeta::new(treasury, false));
    }
    Instruction {
        program_id: *program_id,
        accounts,
        data,
    }
}

/// Builds a `BeginTemplate` (`IX_BEGIN_TEMPLATE = 1`) instruction to open a chunked upload.
pub fn begin_template_instruction(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload_len: u32,
    payload_hash: [u8; 32],
) -> Instruction {
    begin_template_instruction_for_program(
        creator,
        template_id,
        immutable,
        payload_len,
        payload_hash,
        &ID,
    )
}

/// [`begin_template_instruction`] for the deployment at `program_id`.
pub fn begin_template_instruction_for_program(
    creator: Pubkey,
    template_id: u16,
    immutable: bool,
    payload_len: u32,
    payload_hash: [u8; 32],
    program_id: &Pubkey,
) -> Instruction {
    let (template, _) = find_template_pda_for_program(&creator, template_id, program_id);
    let data = encode_begin_template(
        template_id,
        template_flags(immutable),
        payload_len,
        &payload_hash,
    );
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(template, false),
            AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
        ],
        data,
    }
}

/// Builds a `WriteTemplateChunk` (`IX_WRITE_TEMPLATE_CHUNK = 2`) instruction.
pub fn write_template_chunk_instruction(
    creator: Pubkey,
    template: Pubkey,
    offset: u32,
    bytes: &[u8],
) -> Instruction {
    write_template_chunk_instruction_for_program(creator, template, offset, bytes, &ID)
}

/// [`write_template_chunk_instruction`] for the deployment at `program_id`.
pub fn write_template_chunk_instruction_for_program(
    creator: Pubkey,
    template: Pubkey,
    offset: u32,
    bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(template, false),
        ],
        data: encode_write_template_chunk(offset, bytes),
    }
}

/// Builds a `FinalizeTemplate` (`IX_FINALIZE_TEMPLATE = 3`) instruction without a trailing fee
/// `treasury` account (valid when `FeeConfig` is uninitialized or `template_fee_lamports == 0`).
/// Marks `creator` writable and appends `SYSTEM_PROGRAM_ID` (index 2) and read-only `FeeConfig`
/// PDA (index 3).
pub fn finalize_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
    finalize_template_instruction_with_fee_for_program(creator, template, None, &ID)
}

/// [`finalize_template_instruction`] for the deployment at `program_id`.
pub fn finalize_template_instruction_for_program(
    creator: Pubkey,
    template: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    finalize_template_instruction_with_fee_for_program(creator, template, None, program_id)
}

/// Builds a `FinalizeTemplate` (`IX_FINALIZE_TEMPLATE = 3`) instruction under [`crate::ID`],
/// appending `SYSTEM_PROGRAM_ID` (index 2), read-only `FeeConfig` PDA (index 3), and an optional
/// writable `treasury` account at index 4 (required whenever on-chain `template_fee_lamports > 0`).
pub fn finalize_template_instruction_with_fee(
    creator: Pubkey,
    template: Pubkey,
    treasury: Option<Pubkey>,
) -> Instruction {
    finalize_template_instruction_with_fee_for_program(creator, template, treasury, &ID)
}

/// [`finalize_template_instruction_with_fee`] for the deployment at `program_id`.
pub fn finalize_template_instruction_with_fee_for_program(
    creator: Pubkey,
    template: Pubkey,
    treasury: Option<Pubkey>,
    program_id: &Pubkey,
) -> Instruction {
    let (fee_config, _) = find_fee_config_address(program_id);
    let mut accounts = Vec::with_capacity(4 + usize::from(treasury.is_some()));
    accounts.push(AccountMeta::new(creator, true));
    accounts.push(AccountMeta::new(template, false));
    accounts.push(AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false));
    accounts.push(AccountMeta::new_readonly(fee_config, false));
    if let Some(treasury) = treasury {
        accounts.push(AccountMeta::new(treasury, false));
    }
    Instruction {
        program_id: *program_id,
        accounts,
        data: encode_finalize_template(),
    }
}

/// Builds a `CancelTemplate` (`IX_CANCEL_TEMPLATE = 4`) instruction for an in-progress upload.
pub fn cancel_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
    cancel_template_instruction_for_program(creator, template, &ID)
}

/// [`cancel_template_instruction`] for the deployment at `program_id`.
pub fn cancel_template_instruction_for_program(
    creator: Pubkey,
    template: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(template, false),
        ],
        data: encode_cancel_template(),
    }
}

/// Builds a `CloseTemplate` (`IX_CLOSE_TEMPLATE = 5`) instruction to reclaim rent from a finalized
/// non-immutable template account. Fails on-chain with `TemplateImmutable` (`6005`) if the
/// template was created with `immutable = true`.
pub fn close_template_instruction(creator: Pubkey, template: Pubkey) -> Instruction {
    close_template_instruction_for_program(creator, template, &ID)
}

/// [`close_template_instruction`] for the deployment at `program_id`.
pub fn close_template_instruction_for_program(
    creator: Pubkey,
    template: Pubkey,
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: vec![
            AccountMeta::new(creator, true),
            AccountMeta::new(template, false),
        ],
        data: encode_close_template(),
    }
}

/// Builds a `Run` (`IX_RUN = 6`) instruction without a post-condition trailer.
pub fn run_instruction(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    input_bytes: &[u8],
) -> Instruction {
    run_instruction_for_program(template, runtime_accounts, input_bytes, &ID)
}

/// Builds a `Run` (`IX_RUN = 6`) instruction with an attached Lighthouse v2 post-condition trailer.
pub fn run_instruction_with_trailer(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    input_bytes: &[u8],
    trailer_bytes: &[u8],
) -> Instruction {
    run_instruction_with_trailer_for_program(
        template,
        runtime_accounts,
        input_bytes,
        trailer_bytes,
        &ID,
    )
}

/// [`run_instruction`] for the deployment at `program_id`.
pub fn run_instruction_for_program(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    input_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
    accounts.push(AccountMeta::new_readonly(template, false));
    accounts.extend(runtime_accounts);
    Instruction {
        program_id: *program_id,
        accounts,
        data: encode_run(RunFlags::NONE, input_bytes),
    }
}

/// [`run_instruction_with_trailer`] for the deployment at `program_id`.
pub fn run_instruction_with_trailer_for_program(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    input_bytes: &[u8],
    trailer_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    let (flags, run_data) = combine_run_data(input_bytes, Some(trailer_bytes));
    let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
    accounts.push(AccountMeta::new_readonly(template, false));
    accounts.extend(runtime_accounts);
    Instruction {
        program_id: *program_id,
        accounts,
        data: encode_run(flags, &run_data),
    }
}

/// Builds a `RunChecked` (`IX_RUN_CHECKED = 7`) instruction pinning `expected_payload_hash` and
/// `required_cap_flags` on-chain before step 0.
pub fn run_checked_instruction(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    expected_payload_hash: [u8; 32],
    required_cap_flags: u32,
    input_bytes: &[u8],
) -> Instruction {
    run_checked_instruction_for_program(
        template,
        runtime_accounts,
        expected_payload_hash,
        required_cap_flags,
        input_bytes,
        &ID,
    )
}

/// Builds a `RunChecked` (`IX_RUN_CHECKED = 7`) instruction with a post-condition trailer.
pub fn run_checked_instruction_with_trailer(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    expected_payload_hash: [u8; 32],
    required_cap_flags: u32,
    input_bytes: &[u8],
    trailer_bytes: &[u8],
) -> Instruction {
    run_checked_instruction_with_trailer_for_program(
        template,
        runtime_accounts,
        expected_payload_hash,
        required_cap_flags,
        input_bytes,
        trailer_bytes,
        &ID,
    )
}

/// [`run_checked_instruction`] for the deployment at `program_id`.
pub fn run_checked_instruction_for_program(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    expected_payload_hash: [u8; 32],
    required_cap_flags: u32,
    input_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
    accounts.push(AccountMeta::new_readonly(template, false));
    accounts.extend(runtime_accounts);
    Instruction {
        program_id: *program_id,
        accounts,
        data: encode_run_checked(
            RunFlags::NONE,
            &expected_payload_hash,
            required_cap_flags,
            input_bytes,
        ),
    }
}

/// [`run_checked_instruction_with_trailer`] for the deployment at `program_id`.
pub fn run_checked_instruction_with_trailer_for_program(
    template: Pubkey,
    runtime_accounts: Vec<AccountMeta>,
    expected_payload_hash: [u8; 32],
    required_cap_flags: u32,
    input_bytes: &[u8],
    trailer_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    let (flags, run_data) = combine_run_data(input_bytes, Some(trailer_bytes));
    let mut accounts = Vec::with_capacity(1 + runtime_accounts.len());
    accounts.push(AccountMeta::new_readonly(template, false));
    accounts.extend(runtime_accounts);
    Instruction {
        program_id: *program_id,
        accounts,
        data: encode_run_checked(flags, &expected_payload_hash, required_cap_flags, &run_data),
    }
}

/// Builds a `RunInline` (`IX_RUN_INLINE = 8`) instruction executing ephemeral `BVM2` bytecode
/// without an on-chain template PDA (0 rent; `accounts` contains only runtime accounts).
pub fn run_inline_instruction(
    runtime_accounts: Vec<AccountMeta>,
    program_bytes: &[u8],
    input_bytes: &[u8],
) -> Instruction {
    run_inline_instruction_for_program(runtime_accounts, program_bytes, input_bytes, &ID)
}

/// Builds a `RunInline` (`IX_RUN_INLINE = 8`) instruction with a post-condition trailer.
pub fn run_inline_instruction_with_trailer(
    runtime_accounts: Vec<AccountMeta>,
    program_bytes: &[u8],
    input_bytes: &[u8],
    trailer_bytes: &[u8],
) -> Instruction {
    run_inline_instruction_with_trailer_for_program(
        runtime_accounts,
        program_bytes,
        input_bytes,
        trailer_bytes,
        &ID,
    )
}

/// [`run_inline_instruction`] for the deployment at `program_id`.
pub fn run_inline_instruction_for_program(
    runtime_accounts: Vec<AccountMeta>,
    program_bytes: &[u8],
    input_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *program_id,
        accounts: runtime_accounts,
        data: encode_run_inline(RunFlags::NONE, program_bytes, input_bytes),
    }
}

/// [`run_inline_instruction_with_trailer`] for the deployment at `program_id`.
pub fn run_inline_instruction_with_trailer_for_program(
    runtime_accounts: Vec<AccountMeta>,
    program_bytes: &[u8],
    input_bytes: &[u8],
    trailer_bytes: &[u8],
    program_id: &Pubkey,
) -> Instruction {
    let (flags, run_data) = combine_run_data(input_bytes, Some(trailer_bytes));
    Instruction {
        program_id: *program_id,
        accounts: runtime_accounts,
        data: encode_run_inline(flags, program_bytes, &run_data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ballista_common::instruction::BallistaInstruction;
    use ballista_common::template::{
        ProgramView, ACCOUNT_EXECUTABLE, ACCOUNT_SIGNER, ACCOUNT_WRITABLE, DATA_REG_U64, INPUT_U64,
    };

    #[test]
    fn instruction_codecs_round_trip_all_template_run_and_fee_instructions() {
        let creator = Pubkey::new_unique();
        let treasury = Pubkey::new_unique();
        let (template, _) = find_template_pda(&creator, 9);
        let (fee_config, _) = find_fee_config_pda();
        let payload = [0xAA, 0xBB, 0xCC];
        let hash = template_hash(&payload);

        let create = create_template_instruction(creator, 9, true, &payload);
        assert_eq!(
            create.accounts,
            vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
                AccountMeta::new_readonly(fee_config, false),
            ]
        );
        assert_eq!(
            BallistaInstruction::parse(&create.data).unwrap(),
            BallistaInstruction::CreateTemplate {
                template_id: 9,
                flags: TEMPLATE_FLAG_IMMUTABLE,
                payload_hash: &hash,
                payload: &payload,
            }
        );

        let create_fee =
            create_template_instruction_with_fee(creator, 9, true, &payload, Some(treasury));
        assert_eq!(create_fee.data, create.data);
        assert_eq!(
            create_fee.accounts,
            vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
                AccountMeta::new_readonly(fee_config, false),
                AccountMeta::new(treasury, false),
            ]
        );

        let begin = begin_template_instruction(creator, 9, false, 10, [7; 32]);
        assert_eq!(
            BallistaInstruction::parse(&begin.data).unwrap(),
            BallistaInstruction::BeginTemplate {
                template_id: 9,
                flags: 0,
                payload_len: 10,
                payload_hash: &[7; 32],
            }
        );

        let chunk = write_template_chunk_instruction(creator, template, 16, &[4, 5]);
        assert_eq!(
            BallistaInstruction::parse(&chunk.data).unwrap(),
            BallistaInstruction::WriteTemplateChunk {
                offset: 16,
                bytes: &[4, 5],
            }
        );

        let finalize = finalize_template_instruction(creator, template);
        assert_eq!(
            finalize.accounts,
            vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
                AccountMeta::new_readonly(fee_config, false),
            ]
        );
        assert_eq!(
            BallistaInstruction::parse(&finalize.data).unwrap(),
            BallistaInstruction::FinalizeTemplate
        );

        let finalize_fee =
            finalize_template_instruction_with_fee(creator, template, Some(treasury));
        assert_eq!(finalize_fee.data, finalize.data);
        assert_eq!(
            finalize_fee.accounts,
            vec![
                AccountMeta::new(creator, true),
                AccountMeta::new(template, false),
                AccountMeta::new_readonly(SYSTEM_PROGRAM_ID, false),
                AccountMeta::new_readonly(fee_config, false),
                AccountMeta::new(treasury, false),
            ]
        );

        let cancel = cancel_template_instruction(creator, template);
        assert_eq!(
            BallistaInstruction::parse(&cancel.data).unwrap(),
            BallistaInstruction::CancelTemplate
        );

        let close = close_template_instruction(creator, template);
        assert_eq!(
            BallistaInstruction::parse(&close.data).unwrap(),
            BallistaInstruction::CloseTemplate
        );
        assert_eq!(close.accounts.len(), 2);
        assert_eq!(close.accounts[0], AccountMeta::new(creator, true));
        assert_eq!(close.accounts[1], AccountMeta::new(template, false));

        let run = run_instruction(template, vec![], &[1, 2]);
        assert_eq!(run.data, vec![IX_RUN, 0, 1, 2]);
        assert_eq!(run.accounts[0].pubkey, template);

        let trailer = PostConditionBuilder::new()
            .sol_max_debit(0u8, 500)
            .encode(Some(1))
            .unwrap();
        let checked = run_checked_instruction_with_trailer(
            template,
            vec![AccountMeta::new(creator, true)],
            hash,
            CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE,
            &[9],
            &trailer,
        );
        let mut expected_run_data = vec![9];
        expected_run_data.extend_from_slice(&trailer);
        assert_eq!(
            BallistaInstruction::parse(&checked.data).unwrap(),
            BallistaInstruction::RunChecked {
                run_flags: RunFlags::HAS_TRAILER,
                expected_payload_hash: &hash,
                required_cap_flags: CAP_ALL_PROGRAMS_PINNED | CAP_IMMUTABLE,
                run_data: &expected_run_data,
            }
        );

        let inline = run_inline_instruction_with_trailer(
            vec![AccountMeta::new(creator, true)],
            &payload,
            &[9],
            &trailer,
        );
        assert_eq!(inline.accounts.len(), 1);
        assert_eq!(inline.accounts[0].pubkey, creator);
        assert_eq!(
            BallistaInstruction::parse(&inline.data).unwrap(),
            BallistaInstruction::RunInline {
                run_flags: RunFlags::HAS_TRAILER,
                program_bytes: &payload,
                run_data: &expected_run_data,
            }
        );
    }

    #[test]
    fn every_builder_has_a_variant_for_another_deployment() {
        let creator = Pubkey::new_unique();
        let other = Pubkey::new_unique();
        let (template, _) = find_template_pda(&creator, 3);
        let (other_template, _) = find_template_pda_for_program(&creator, 3, &other);
        assert_ne!(template, other_template);
        let metas = vec![AccountMeta::new(Pubkey::new_unique(), true)];
        let hash = [0x11; 32];
        let treasury = Pubkey::new_unique();
        let authority = Pubkey::new_unique();
        let init_fee = InitFeeConfigParams::new(creator, authority, treasury);
        let update_fee = UpdateFeeConfigParams::new(authority, treasury, 1_000_000, 500_000);
        let builders: [(Instruction, Instruction, Instruction); 13] = [
            (
                create_template_instruction(creator, 3, true, &[1, 2]),
                create_template_instruction_for_program(creator, 3, true, &[1, 2], &ID),
                create_template_instruction_for_program(creator, 3, true, &[1, 2], &other),
            ),
            (
                create_template_instruction_with_fee(creator, 3, true, &[1, 2], Some(treasury)),
                create_template_instruction_with_fee_for_program(
                    creator,
                    3,
                    true,
                    &[1, 2],
                    Some(treasury),
                    &ID,
                ),
                create_template_instruction_with_fee_for_program(
                    creator,
                    3,
                    true,
                    &[1, 2],
                    Some(treasury),
                    &other,
                ),
            ),
            (
                begin_template_instruction(creator, 3, false, 9, [4; 32]),
                begin_template_instruction_for_program(creator, 3, false, 9, [4; 32], &ID),
                begin_template_instruction_for_program(creator, 3, false, 9, [4; 32], &other),
            ),
            (
                write_template_chunk_instruction(creator, template, 5, &[6]),
                write_template_chunk_instruction_for_program(creator, template, 5, &[6], &ID),
                write_template_chunk_instruction_for_program(
                    creator,
                    other_template,
                    5,
                    &[6],
                    &other,
                ),
            ),
            (
                finalize_template_instruction(creator, template),
                finalize_template_instruction_for_program(creator, template, &ID),
                finalize_template_instruction_for_program(creator, other_template, &other),
            ),
            (
                finalize_template_instruction_with_fee(creator, template, Some(treasury)),
                finalize_template_instruction_with_fee_for_program(
                    creator,
                    template,
                    Some(treasury),
                    &ID,
                ),
                finalize_template_instruction_with_fee_for_program(
                    creator,
                    other_template,
                    Some(treasury),
                    &other,
                ),
            ),
            (
                cancel_template_instruction(creator, template),
                cancel_template_instruction_for_program(creator, template, &ID),
                cancel_template_instruction_for_program(creator, other_template, &other),
            ),
            (
                close_template_instruction(creator, template),
                close_template_instruction_for_program(creator, template, &ID),
                close_template_instruction_for_program(creator, other_template, &other),
            ),
            (
                run_instruction(template, metas.clone(), &[7]),
                run_instruction_for_program(template, metas.clone(), &[7], &ID),
                run_instruction_for_program(other_template, metas.clone(), &[7], &other),
            ),
            (
                run_checked_instruction(template, metas.clone(), hash, CAP_ALL_PROGRAMS_PINNED, &[7]),
                run_checked_instruction_for_program(
                    template,
                    metas.clone(),
                    hash,
                    CAP_ALL_PROGRAMS_PINNED,
                    &[7],
                    &ID,
                ),
                run_checked_instruction_for_program(
                    other_template,
                    metas.clone(),
                    hash,
                    CAP_ALL_PROGRAMS_PINNED,
                    &[7],
                    &other,
                ),
            ),
            (
                run_inline_instruction(metas.clone(), &[1, 2], &[7]),
                run_inline_instruction_for_program(metas.clone(), &[1, 2], &[7], &ID),
                run_inline_instruction_for_program(metas.clone(), &[1, 2], &[7], &other),
            ),
            (
                init_fee_config(&init_fee).unwrap(),
                init_fee_config_for_program(&init_fee, &ID).unwrap(),
                init_fee_config_for_program(&init_fee, &other).unwrap(),
            ),
            (
                update_fee_config(&update_fee).unwrap(),
                update_fee_config_for_program(&update_fee, &ID).unwrap(),
                update_fee_config_for_program(&update_fee, &other).unwrap(),
            ),
        ];
        for (default, with_id, elsewhere) in builders {
            assert_eq!(default, with_id);
            assert_eq!(default.program_id, ID);
            assert_eq!(elsewhere.program_id, other);
            assert_eq!(elsewhere.data, default.data);
        }
    }

    #[test]
    fn anchor_discriminators_hash_global_and_account_namespaces() {
        assert_eq!(
            anchor_discriminator("initialize"),
            [0xaf, 0xaf, 0x6d, 0x1f, 0x0d, 0x98, 0x9b, 0xed]
        );
        assert_eq!(
            anchor_discriminator("route"),
            [0xe5, 0x17, 0xcb, 0x97, 0x7a, 0xe3, 0xad, 0x2a]
        );
        // sha256("account:PriceUpdateV2")[..8]
        assert_eq!(
            anchor_account_discriminator("PriceUpdateV2"),
            [0x22, 0xf1, 0x23, 0x63, 0x9d, 0x7e, 0xf4, 0xcd]
        );
    }

    #[test]
    fn run_inputs_encode_narrow_and_wide_types_like_typescript_sdk() {
        let key = Pubkey::new_from_array([9; 32]);
        let inputs = RunInputs::new()
            .bool(true)
            .u8(42)
            .u16(0x1234)
            .u32(0xdead_beef)
            .i32(-7)
            .u64(7)
            .i64(-1)
            .u128(1)
            .pubkey(&key)
            .bytes(&[1, 2, 3])
            .finish();
        let mut expected = vec![1, 42];
        expected.extend_from_slice(&0x1234u16.to_le_bytes());
        expected.extend_from_slice(&0xdead_beefu32.to_le_bytes());
        expected.extend_from_slice(&(-7i32).to_le_bytes());
        expected.extend_from_slice(&7u64.to_le_bytes());
        expected.extend_from_slice(&(-1i64).to_le_bytes());
        expected.extend_from_slice(&1u128.to_le_bytes());
        expected.extend_from_slice(&[9; 32]);
        expected.extend_from_slice(&[3, 0, 1, 2, 3]);
        assert_eq!(inputs, expected);
    }

    #[test]
    fn rust_builder_and_declarative_compiler_match_byte_for_byte() {
        let mut builder = ProgramBuilder::new();
        let system = builder.account(
            ACCOUNT_EXECUTABLE,
            Some(SYSTEM_PROGRAM_ID.to_bytes()),
            None,
            0,
        );
        let sender = builder.account(ACCOUNT_SIGNER | ACCOUNT_WRITABLE, None, None, 0);
        let recipient = builder.account(ACCOUNT_WRITABLE, None, None, 0);
        let lamports = builder.input(INPUT_U64, 0);
        let amount = builder.load_input(lamports);
        let transfer_discriminator = builder.blob(&[2, 0, 0, 0]);
        let cpi = builder.cpi(
            system,
            &[
                (sender, ACCOUNT_SIGNER | ACCOUNT_WRITABLE),
                (recipient, ACCOUNT_WRITABLE),
            ],
            &[
                Segment::Literal(transfer_discriminator),
                Segment::Register(DATA_REG_U64, amount),
            ],
        );
        builder.invoke(cpi, None);
        let builder_bytes = builder.build().unwrap();
        let hasher = |slices: &[&[u8]]| solana_sha256_hasher::hashv(slices).to_bytes();
        let manifest = ProgramView::parse(&builder_bytes)
            .unwrap()
            .verify(&ID.to_bytes(), 0, Some(&hasher))
            .unwrap();
        assert_ne!(manifest.cap_flags() & CAP_ALL_PROGRAMS_PINNED, 0);
        assert_ne!(manifest.cap_flags() & CAP_NO_SELF_REENTRY, 0);

        // Compile the same template through the declarative DSL and confirm byte-for-byte parity.
        use crate::template::prelude::*;
        let compiled = Template::new()
            .input("lamports", Type::U64)
            .account("systemProgram", account::program(SYSTEM_PROGRAM_ID))
            .account("sender", account::signer().writable())
            .account("recipient", account::writable())
            .step(system_transfer(
                "systemProgram",
                "sender",
                "recipient",
                input("lamports"),
            ))
            .compile()
            .unwrap();
        assert_eq!(compiled.bytes, builder_bytes);
        assert_eq!(compiled.manifest, manifest);

        // If the shared fixture has already been upgraded to BVM2, verify parity with it too.
        let fixture_hex = include_str!("../../../fixtures/system-transfer.hex").trim();
        if fixture_hex.starts_with("42564d32") {
            let hex: String = builder_bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(hex, fixture_hex);
        }
    }

    #[test]
    fn well_known_addresses_match_the_shared_constants() {
        assert_eq!(
            INSTRUCTIONS_SYSVAR_ID.to_bytes(),
            ballista_common::template::INSTRUCTIONS_SYSVAR_ID
        );
        assert_eq!(
            INSTRUCTIONS_SYSVAR_ID,
            solana_program::sysvar::instructions::ID
        );
        assert_eq!(ED25519_PROGRAM_ID, solana_program::ed25519_program::ID);
        assert_eq!(
            BPF_LOADER_UPGRADEABLE_PROGRAM_ID.to_bytes(),
            BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS
        );
    }

    #[test]
    fn error_codes_decode_full_bvm2_runtime_and_verifier_tables() {
        // Runtime 6000..=6057
        assert_eq!(decode_ballista_error(6000).unwrap().name, "InvalidInstructionData");
        assert_eq!(decode_ballista_error(6005).unwrap().name, "TemplateImmutable");
        assert_eq!(decode_ballista_error(6009).unwrap().name, "CapabilityMismatch");
        let req = decode_ballista_error((7 << 16) | 6018).unwrap();
        assert_eq!(req.name, "RequirementFailed");
        assert_eq!(req.context, 7);
        assert_eq!(req.source, ErrorSource::Runtime);
        assert_eq!(decode_ballista_error(6024).unwrap().name, "CpiAccountLimitExceeded");
        assert_eq!(decode_ballista_error(6025).unwrap().name, "LoopCountExceeded");
        assert_eq!(decode_ballista_error(6029).unwrap().name, "StrictReadonlyViolation");
        assert_eq!(decode_ballista_error(6030).unwrap().name, "SignerGroupViolation");
        assert_eq!(decode_ballista_error(6031).unwrap().name, "InvalidPostCondition");
        assert_eq!(decode_ballista_error(6032).unwrap().name, "PostConditionFailed");
        assert_eq!(decode_ballista_error(6033).unwrap().name, "AccountNotWritable");
        assert_eq!(decode_ballista_error(6034).unwrap().name, "InvalidGrantAccount");
        assert_eq!(decode_ballista_error(6043).unwrap().name, "BoundParamsHashMismatch");
        assert_eq!(decode_ballista_error(6044).unwrap().name, "TemplateNotVaultEligible");
        assert_eq!(decode_ballista_error(6045).unwrap().name, "GrantRequired");
        assert_eq!(decode_ballista_error(6047).unwrap().name, "SelfReentryForbidden");
        assert_eq!(decode_ballista_error(6050).unwrap().name, "InvalidDutchBounty");
        assert_eq!(decode_ballista_error(6051).unwrap().name, "GrantTemplateMismatch");
        assert_eq!(decode_ballista_error(6052).unwrap().name, "InvalidFeeConfig");
        assert_eq!(decode_ballista_error(6053).unwrap().name, "FeeConfigAlreadyInitialized");
        assert_eq!(decode_ballista_error(6054).unwrap().name, "InvalidFeeAuthority");
        assert_eq!(decode_ballista_error(6055).unwrap().name, "FeeConfigFrozen");
        assert_eq!(decode_ballista_error(6056).unwrap().name, "FeeExceedsCap");
        assert_eq!(decode_ballista_error(6057).unwrap().name, "InvalidFeeTreasury");
        assert!(decode_ballista_error(6058).is_none());

        // Verifier 6100..=6138
        assert_eq!(decode_ballista_error(6100).unwrap().name, "Truncated");
        let cpi = decode_ballista_error((3 << 16) | 6115).unwrap();
        assert_eq!(cpi.name, "InvalidCpi");
        assert_eq!(cpi.source, ErrorSource::Verifier);
        assert_eq!(decode_ballista_error(6125).unwrap().name, "ExcessiveComputeUnits");
        assert_eq!(decode_ballista_error(6134).unwrap().name, "InvalidBranch");
        assert_eq!(decode_ballista_error(6137).unwrap().name, "InvalidAccountGroup");
        let vpe = decode_ballista_error(((CAP_IMMUTABLE as u32) << 16) | 6138).unwrap();
        assert_eq!(vpe.name, "VaultPolicyNotEligible");
        assert_eq!(vpe.source, ErrorSource::Verifier);
        assert_eq!(vpe.context, CAP_IMMUTABLE as u16);
        assert!(decode_ballista_error(6139).is_none());
        assert!(decode_ballista_error(1).is_none());
    }
}
