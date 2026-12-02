//! `BVM2` wire format constants, zero-copy record types, `ProgramView`, and error tables.

use core::{fmt, mem::size_of};

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

pub const TEMPLATE_SEED: &[u8] = b"template";
pub const TEMPLATE_PROGRAM_MAGIC: [u8; 4] = *b"BVM2";
pub const TEMPLATE_PROGRAM_VERSION: u8 = 2;

pub const MAX_TEMPLATE_PAYLOAD_LEN: usize = 10_240;
pub const MAX_INLINE_PAYLOAD_LEN: usize = 4_096;
pub const MAX_RUNTIME_ACCOUNTS: usize = 64;
pub const MAX_BATCH_STRIDE: usize = 16;
pub const MAX_INPUTS: usize = 32;
pub const MAX_ROW_INPUTS: usize = 8;
pub const MAX_INPUT_VALUES: usize = 256;
pub const MAX_INPUT_BYTES: usize = 1_024;
pub const MAX_ACCOUNT_GROUPS: usize = 8;

pub const MAX_REGS_W64: usize = 64;
pub const MAX_REGS_W128: usize = 32;
pub const MAX_REGS_PK: usize = 32;
pub const MAX_REGS_BYTES: usize = 32;

pub const MAX_CONSTS_U64: usize = 128;
pub const MAX_PUBKEYS: usize = 128;
pub const MAX_CODE_WORDS: usize = 1_024;
pub const MAX_VM_INSTRUCTIONS: usize = 512;
pub const MAX_CPI_DESCRIPTORS: usize = 64;
pub const MAX_EXPANDED_CPIS: usize = 64;
pub const MAX_CPI_ACCOUNTS: usize = 64;
pub const MAX_CPI_DATA_LEN: usize = 4_096;
pub const MAX_LOOPS: usize = 8;
pub const MAX_IF_DEPTH: usize = 4;
pub const MAX_WORST_CASE_VM_CU: u32 = 400_000;
pub const MAX_PDA_SEEDS: usize = 15;
pub const MAX_PDA_SEED_LEN: usize = 32;
pub const MAX_RETURN_DATA_LEN: usize = 1_024;
pub const MAX_MERKLE_DEPTH: usize = 32;
pub const MAX_DISC_LEN: usize = 8;
pub const MAX_POST_CONDITIONS: usize = 16;
pub const MAX_TRAILER_BYTES: usize = 512;
pub const MAX_SHA256_SEGMENTS: usize = 32;
pub const MAX_OUTPUT_SEGMENTS: usize = 64;

pub const NO_INDEX: u8 = 0xFF;
pub const ITERATION_ACCOUNT_BIT: u8 = 0x80;
pub const ITERATION_INPUT_BIT: u8 = ITERATION_ACCOUNT_BIT;

/// Program header flag: emit a 48-byte `BEV2` `sol_log_data` event after a successful run.
pub const PROGRAM_FLAG_EMIT_EVENT: u8 = 1 << 0;
pub const PROGRAM_FLAGS_MASK: u8 = PROGRAM_FLAG_EMIT_EVENT;

/// Shortest literal tag an `OP_EMIT` may start with.
pub const MIN_EMIT_TAG_LEN: usize = 4;
/// Forbidden prefix for `OP_EMIT` literal tags.
pub const RUN_EVENT_TAG_FAMILY: [u8; 3] = *b"BEV";
/// 48-byte run event magic.
pub const RUN_EVENT_MAGIC: [u8; 4] = *b"BEV2";
pub const RUN_EVENT_VERSION: u8 = 2;
pub const RUN_EVENT_LEN: usize = 48;
/// Slice 0 of `OP_EMIT` under `RunInline`.
pub const INLINE_EMIT_ORIGIN: [u8; 6] = *b"INLINE";

/// `BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR`.
pub const BALLISTA_PROGRAM_ADDRESS: [u8; 32] = [
    0x99, 0x8f, 0xae, 0xb0, 0x31, 0x14, 0x66, 0x3e, 0x24, 0x08, 0x58, 0x32, 0x69, 0x84, 0x5f, 0x2c,
    0xfa, 0xb6, 0x0d, 0xd9, 0x1f, 0xd8, 0xc1, 0x3b, 0x17, 0x8f, 0x86, 0x0f, 0xf5, 0x23, 0x79, 0x92,
];
/// `11111111111111111111111111111111`.
pub const SYSTEM_PROGRAM_ADDRESS: [u8; 32] = [0u8; 32];
/// `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`.
pub const TOKEN_PROGRAM_ADDRESS: [u8; 32] = [
    0x06, 0xdd, 0xf6, 0xe1, 0xd7, 0x65, 0xa1, 0x93, 0xd9, 0xcb, 0xe1, 0x46, 0xce, 0xeb, 0x79, 0xac,
    0x1c, 0xb4, 0x85, 0xed, 0x5f, 0x5b, 0x37, 0x91, 0x3a, 0x8c, 0xf5, 0x85, 0x7e, 0xff, 0x00, 0xa9,
];
/// `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb`.
pub const TOKEN_2022_PROGRAM_ADDRESS: [u8; 32] = [
    0x06, 0xdd, 0xf6, 0xe1, 0xee, 0x75, 0x8f, 0xde, 0x18, 0x42, 0x5d, 0xbc, 0xe4, 0x6c, 0xcd, 0xda,
    0xb6, 0x1a, 0xfc, 0x4d, 0x83, 0xb9, 0x0d, 0x27, 0xfe, 0xbd, 0xf9, 0x28, 0xd8, 0xa1, 0x8b, 0xfc,
];
/// `Sysvar1nstructions1111111111111111111111111`.
pub const INSTRUCTIONS_SYSVAR_ID: [u8; 32] = [
    0x06, 0xa7, 0xd5, 0x17, 0x18, 0x7b, 0xd1, 0x66, 0x35, 0xda, 0xd4, 0x04, 0x55, 0xfd, 0xc2, 0xc0,
    0xc1, 0x24, 0xc6, 0x8f, 0x21, 0x56, 0x75, 0xa5, 0xdb, 0xba, 0xcb, 0x5f, 0x08, 0x00, 0x00, 0x00,
];
/// `BPFLoaderUpgradeab1e11111111111111111111111` (BPF Loader Upgradeable v3).
pub const BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS: [u8; 32] = [
    0x02, 0xa8, 0xf6, 0x91, 0x4e, 0x88, 0xa1, 0xb0, 0xe2, 0x10, 0x15, 0x3e, 0xf7, 0x63, 0xae, 0x2b,
    0x00, 0xc2, 0xb9, 0x3d, 0x16, 0xc1, 0x24, 0xd2, 0xc0, 0x53, 0x7a, 0x10, 0x04, 0x80, 0x00, 0x00,
];

// Account constraint & CPI account flags.
pub const ACCOUNT_SIGNER: u8 = 1 << 0;
pub const ACCOUNT_WRITABLE: u8 = 1 << 1;
pub const ACCOUNT_EXECUTABLE: u8 = 1 << 2;
pub const ACCOUNT_DYNAMIC_WRITABLE: u8 = 1 << 3;
pub const ACCOUNT_STRICT_READONLY: u8 = 1 << 4;
pub const ACCOUNT_VAULT_SIGNER: u8 = 1 << 5;
pub const ACCOUNT_FLAGS_MASK: u8 = ACCOUNT_SIGNER
    | ACCOUNT_WRITABLE
    | ACCOUNT_EXECUTABLE
    | ACCOUNT_DYNAMIC_WRITABLE
    | ACCOUNT_STRICT_READONLY
    | ACCOUNT_VAULT_SIGNER;
pub const ACCOUNT_WRITABILITY_MASK: u8 =
    ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_STRICT_READONLY;
pub const CPI_ACCOUNT_FLAGS_MASK: u8 =
    ACCOUNT_SIGNER | ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_VAULT_SIGNER;

// Typed register bank tags.
pub const BANK_W64: u8 = 0;
pub const BANK_W128: u8 = 1;
pub const BANK_PK: u8 = 2;
pub const BANK_BYTES: u8 = 3;

/// Static register type tracked by the `BVM2` verifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegType {
    Bool,
    U64,
    I64,
    U128,
    I128,
    Pubkey,
    Bytes,
}

impl RegType {
    pub const fn bank(self) -> u8 {
        match self {
            Self::Bool | Self::U64 | Self::I64 => BANK_W64,
            Self::U128 | Self::I128 => BANK_W128,
            Self::Pubkey => BANK_PK,
            Self::Bytes => BANK_BYTES,
        }
    }
}

// InputDescriptor wire types (`1..=10`).
pub const INPUT_BOOL: u8 = 1;
pub const INPUT_U8: u8 = 2;
pub const INPUT_U16: u8 = 3;
pub const INPUT_U32: u8 = 4;
pub const INPUT_I32: u8 = 5;
pub const INPUT_U64: u8 = 6;
pub const INPUT_I64: u8 = 7;
pub const INPUT_U128: u8 = 8;
pub const INPUT_PUBKEY: u8 = 9;
pub const INPUT_BYTES: u8 = 10;

pub const fn input_type_reg_type(input_type: u8) -> Option<RegType> {
    match input_type {
        INPUT_BOOL => Some(RegType::Bool),
        INPUT_U8 | INPUT_U16 | INPUT_U32 | INPUT_U64 => Some(RegType::U64),
        INPUT_I32 | INPUT_I64 => Some(RegType::I64),
        INPUT_U128 => Some(RegType::U128),
        INPUT_PUBKEY => Some(RegType::Pubkey),
        INPUT_BYTES => Some(RegType::Bytes),
        _ => None,
    }
}

/// Fixed wire width in bytes for non-`INPUT_BYTES` input types; `None` for `INPUT_BYTES` or invalid.
pub const fn input_fixed_wire_width(input_type: u8) -> Option<usize> {
    match input_type {
        INPUT_BOOL | INPUT_U8 => Some(1),
        INPUT_U16 => Some(2),
        INPUT_U32 | INPUT_I32 => Some(4),
        INPUT_U64 | INPUT_I64 => Some(8),
        INPUT_U128 => Some(16),
        INPUT_PUBKEY => Some(32),
        _ => None,
    }
}

// DataSegment kinds (`0..=11`).
pub const DATA_LITERAL: u8 = 0;
pub const DATA_REG_U8: u8 = 1;
pub const DATA_REG_U16: u8 = 2;
pub const DATA_REG_U32: u8 = 3;
pub const DATA_REG_I32: u8 = 4;
pub const DATA_REG_U64: u8 = 5;
pub const DATA_REG_I64: u8 = 6;
pub const DATA_REG_U128: u8 = 7;
pub const DATA_REG_I128: u8 = 8;
pub const DATA_REG_PUBKEY: u8 = 9;
pub const DATA_REG_BOOL: u8 = 10;
pub const DATA_REG_BYTES: u8 = 11;

/// Returns `(expected_reg_type, fixed_byte_width)` for `DATA_REG_*` kinds (`fixed_byte_width == 0`
/// for `DATA_REG_BYTES`).
pub const fn data_segment_reg_spec(kind: u8) -> Option<(RegType, usize)> {
    match kind {
        DATA_REG_U8 => Some((RegType::U64, 1)),
        DATA_REG_U16 => Some((RegType::U64, 2)),
        DATA_REG_U32 => Some((RegType::U64, 4)),
        DATA_REG_I32 => Some((RegType::I64, 4)),
        DATA_REG_U64 => Some((RegType::U64, 8)),
        DATA_REG_I64 => Some((RegType::I64, 8)),
        DATA_REG_U128 => Some((RegType::U128, 16)),
        DATA_REG_I128 => Some((RegType::I128, 16)),
        DATA_REG_PUBKEY => Some((RegType::Pubkey, 32)),
        DATA_REG_BOOL => Some((RegType::Bool, 1)),
        DATA_REG_BYTES => Some((RegType::Bytes, 0)),
        _ => None,
    }
}

// 42 orthogonal BVM2 opcodes (`1..=42`).
pub const OP_LOAD_INPUT: u8 = 1;
pub const OP_CONST: u8 = 2;
pub const OP_MOVE: u8 = 3;
pub const OP_ALU_64: u8 = 4;
pub const OP_ALU_128: u8 = 5;
pub const OP_MUL_DIV: u8 = 6;
pub const OP_POW10: u8 = 7;
pub const OP_SIGNED_DELTA: u8 = 8;
pub const OP_CMP_64: u8 = 9;
pub const OP_CMP_128: u8 = 10;
pub const OP_EQ_FIXED: u8 = 11;
pub const OP_SELECT: u8 = 12;
pub const OP_REQUIRE: u8 = 13;
pub const OP_IF: u8 = 14;
pub const OP_ELSE: u8 = 15;
pub const OP_ENDIF: u8 = 16;
pub const OP_FOREACH: u8 = 17;
pub const OP_REPEAT: u8 = 18;
pub const OP_BREAK_IF: u8 = 19;
pub const OP_ACCOUNT_META: u8 = 20;
pub const OP_READ_ACCOUNT: u8 = 21;
pub const OP_REVALIDATE_ACCOUNT: u8 = 22;
pub const OP_READ_BYTES: u8 = 23;
pub const OP_SLICE_BYTES: u8 = 24;
pub const OP_BYTES_LEN: u8 = 25;
pub const OP_CAPTURE_RETURN_DATA: u8 = 26;
pub const OP_SHA256: u8 = 27;
pub const OP_VERIFY_MERKLE: u8 = 28;
pub const OP_DERIVE_PDA: u8 = 29;
pub const OP_CREATE_PDA: u8 = 30;
pub const OP_CLOCK: u8 = 31;
pub const OP_IX_META: u8 = 32;
pub const OP_IX_READ: u8 = 33;
pub const OP_INVOKE: u8 = 34;
pub const OP_GUARD_SIGNER_GROUP: u8 = 35;
pub const OP_EMIT: u8 = 36;
pub const OP_SET_RETURN_DATA: u8 = 37;
pub const OP_INVOKE_VAULT_SIGNED: u8 = 38;
pub const OP_READ_BOUND_PARAM: u8 = 39;
pub const OP_READ_GRANT_STATE: u8 = 40;
pub const OP_WRITE_GRANT_STATE: u8 = 41;
pub const OP_DUTCH_BOUNTY: u8 = 42;

// OP_CONST kinds (`0..=6`).
pub const CONST_BOOL: u8 = 0;
pub const CONST_U64: u8 = 1;
pub const CONST_I64: u8 = 2;
pub const CONST_PUBKEY: u8 = 3;
pub const CONST_U128: u8 = 4;
pub const CONST_I128: u8 = 5;
pub const CONST_BYTES: u8 = 6;

// R3 immediate RHS flag (bit 5 of 6-bit `sub`).
pub const ALU_FLAG_IMM_RHS: u8 = 0x20;
pub const ALU_SUB_MASK: u8 = 0x1F;

// OP_ALU_64 sub-ops (`0..=25`).
pub const ALU64_ADD_U64: u8 = 0;
pub const ALU64_SUB_U64: u8 = 1;
pub const ALU64_MUL_U64: u8 = 2;
pub const ALU64_DIV_U64: u8 = 3;
pub const ALU64_REM_U64: u8 = 4;
pub const ALU64_MIN_U64: u8 = 5;
pub const ALU64_MAX_U64: u8 = 6;
pub const ALU64_SHL_U64: u8 = 7;
pub const ALU64_SHR_U64: u8 = 8;
pub const ALU64_BIT_AND_U64: u8 = 9;
pub const ALU64_BIT_OR_U64: u8 = 10;
pub const ALU64_BIT_XOR_U64: u8 = 11;
pub const ALU64_ADD_I64: u8 = 12;
pub const ALU64_SUB_I64: u8 = 13;
pub const ALU64_MUL_I64: u8 = 14;
pub const ALU64_DIV_I64: u8 = 15;
pub const ALU64_REM_I64: u8 = 16;
pub const ALU64_MIN_I64: u8 = 17;
pub const ALU64_MAX_I64: u8 = 18;
pub const ALU64_BOOL_AND: u8 = 19;
pub const ALU64_BOOL_OR: u8 = 20;
pub const ALU64_BOOL_NOT: u8 = 21;
pub const ALU64_CAST_U64_TO_I64: u8 = 22;
pub const ALU64_CAST_I64_TO_U64: u8 = 23;
pub const ALU64_NEG_I64: u8 = 24;
pub const ALU64_ABS_I64: u8 = 25;

// OP_ALU_128 sub-ops (`0..=30`).
pub const ALU128_ADD_U128: u8 = 0;
pub const ALU128_SUB_U128: u8 = 1;
pub const ALU128_MUL_U128: u8 = 2;
pub const ALU128_DIV_U128: u8 = 3;
pub const ALU128_REM_U128: u8 = 4;
pub const ALU128_MIN_U128: u8 = 5;
pub const ALU128_MAX_U128: u8 = 6;
pub const ALU128_SHL_U128: u8 = 7;
pub const ALU128_SHR_U128: u8 = 8;
pub const ALU128_BIT_AND_U128: u8 = 9;
pub const ALU128_BIT_OR_U128: u8 = 10;
pub const ALU128_BIT_XOR_U128: u8 = 11;
pub const ALU128_ADD_I128: u8 = 12;
pub const ALU128_SUB_I128: u8 = 13;
pub const ALU128_MUL_I128: u8 = 14;
pub const ALU128_DIV_I128: u8 = 15;
pub const ALU128_REM_I128: u8 = 16;
pub const ALU128_MIN_I128: u8 = 17;
pub const ALU128_MAX_I128: u8 = 18;
pub const ALU128_CAST_U64_TO_U128: u8 = 19;
pub const ALU128_CAST_I64_TO_U128: u8 = 20;
pub const ALU128_CAST_U64_TO_I128: u8 = 21;
pub const ALU128_CAST_I64_TO_I128: u8 = 22;
pub const ALU128_CAST_U128_TO_U64: u8 = 23;
pub const ALU128_CAST_U128_TO_I64: u8 = 24;
pub const ALU128_CAST_I128_TO_I64: u8 = 25;
pub const ALU128_CAST_I128_TO_U64: u8 = 26;
pub const ALU128_CAST_U128_TO_I128: u8 = 27;
pub const ALU128_CAST_I128_TO_U128: u8 = 28;
pub const ALU128_NEG_I128: u8 = 29;
pub const ALU128_ABS_I128: u8 = 30;

// OP_MUL_DIV flags.
pub const MUL_DIV_FLAG_ROUND_UP: u8 = 1 << 0;
pub const MUL_DIV_FLAG_IS_U128: u8 = 1 << 1;
pub const MUL_DIV_FLAGS_MASK: u8 = MUL_DIV_FLAG_ROUND_UP | MUL_DIV_FLAG_IS_U128;

// OP_POW10 flags.
pub const POW10_FLAG_U128: u8 = 0;
pub const POW10_FLAG_U64: u8 = 1;

// OP_SIGNED_DELTA modes (`0..=3`).
pub const DELTA_U64_TO_I64: u8 = 0;
pub const DELTA_U64_TO_I128: u8 = 1;
pub const DELTA_I64_TO_I128: u8 = 2;
pub const DELTA_U128_TO_I128: u8 = 3;

// OP_CMP_64 / OP_CMP_128 condition codes & flags.
pub const CMP_EQ: u8 = 0;
pub const CMP_NE: u8 = 1;
pub const CMP_LT: u8 = 2;
pub const CMP_LTE: u8 = 3;
pub const CMP_GT: u8 = 4;
pub const CMP_GTE: u8 = 5;
pub const CMP_CC_MASK: u8 = 0x07;
pub const CMP_FLAG_SIGNED: u8 = 0x08;
pub const CMP_FLAG_BOOL: u8 = 0x10;
pub const CMP_FLAG_IMM_RHS: u8 = 0x20;

// OP_EQ_FIXED sub bits.
pub const EQ_FIXED_FLAG_BYTES: u8 = 0x01;
pub const EQ_FIXED_FLAG_NE: u8 = 0x02;

// OP_ACCOUNT_META sub-ops (`0..=14`).
pub const META_KEY: u8 = 0;
pub const META_OWNER: u8 = 1;
pub const META_LAMPORTS: u8 = 2;
pub const META_DATA_LEN: u8 = 3;
pub const META_IS_EMPTY: u8 = 4;
pub const META_IS_WRITABLE: u8 = 5;
pub const META_LOOP_INDEX: u8 = 6;
pub const META_GROUP_LEN: u8 = 7;
pub const META_GRANT_OWNER: u8 = 8;
pub const META_GRANT_DELEGATE: u8 = 9;
pub const META_GRANT_CALLER: u8 = 10;
pub const META_GRANT_READY_SLOT: u8 = 11;
pub const META_GRANT_EXPIRY_TS: u8 = 12;
pub const META_GRANT_RUNS_USED: u8 = 13;
pub const META_GRANT_MAX_RUNS: u8 = 14;

// Unified ReadKind (`0..=10`) and read sub_flags bits.
pub const READ_BOOL: u8 = 0;
pub const READ_U8: u8 = 1;
pub const READ_U16: u8 = 2;
pub const READ_U32: u8 = 3;
pub const READ_I32: u8 = 4;
pub const READ_U64: u8 = 5;
pub const READ_I64: u8 = 6;
pub const READ_U128: u8 = 7;
pub const READ_I128: u8 = 8;
pub const READ_PUBKEY: u8 = 9;
pub const READ_BYTES: u8 = 10;

pub const READ_KIND_MASK: u8 = 0x0F;
pub const READ_FLAG_DYN_LEN: u8 = 0x40;
pub const READ_FLAG_DYN_OFFSET: u8 = 0x80;

/// Returns `(RegType, scalar_byte_width)` for `ReadKind` `0..=9` (`None` for `READ_BYTES` or invalid).
pub const fn read_scalar_spec(kind: u8) -> Option<(RegType, usize)> {
    match kind {
        READ_BOOL => Some((RegType::Bool, 1)),
        READ_U8 => Some((RegType::U64, 1)),
        READ_U16 => Some((RegType::U64, 2)),
        READ_U32 => Some((RegType::U64, 4)),
        READ_I32 => Some((RegType::I64, 4)),
        READ_U64 => Some((RegType::U64, 8)),
        READ_I64 => Some((RegType::I64, 8)),
        READ_U128 => Some((RegType::U128, 16)),
        READ_I128 => Some((RegType::I128, 16)),
        READ_PUBKEY => Some((RegType::Pubkey, 32)),
        _ => None,
    }
}

// OP_SLICE_BYTES flags.
pub const SLICE_FLAG_DYN_OFFSET: u8 = 1 << 0;
pub const SLICE_FLAG_DYN_LEN: u8 = 1 << 1;
pub const SLICE_FLAGS_MASK: u8 = SLICE_FLAG_DYN_OFFSET | SLICE_FLAG_DYN_LEN;

// OP_VERIFY_MERKLE flags.
pub const MERKLE_FLAG_POSITIONAL: u8 = 1 << 0;
pub const MERKLE_FLAGS_MASK: u8 = MERKLE_FLAG_POSITIONAL;

// OP_CLOCK sub-ops (`0..=2`).
pub const CLOCK_SLOT: u8 = 0;
pub const CLOCK_UNIX_TIMESTAMP: u8 = 1;
pub const CLOCK_EPOCH: u8 = 2;

// OP_IX_META sub-ops (`0..=6`).
pub const IX_META_COUNT: u8 = 0;
pub const IX_META_CURRENT_IDX: u8 = 1;
pub const IX_META_PROGRAM: u8 = 2;
pub const IX_META_ACCT_COUNT: u8 = 3;
pub const IX_META_ACCT_KEY: u8 = 4;
pub const IX_META_ACCT_FLAGS: u8 = 5;
pub const IX_META_DATA_LEN: u8 = 6;

// OP_GUARD_SIGNER_GROUP flags.
pub const GUARD_FLAG_REQUIRE_SORTED_UNIQUE: u8 = 1 << 0;
pub const GUARD_FLAG_ALLOW_SIGNER_WRITABLE: u8 = 1 << 1;
pub const GUARD_FLAGS_MASK: u8 =
    GUARD_FLAG_REQUIRE_SORTED_UNIQUE | GUARD_FLAG_ALLOW_SIGNER_WRITABLE;

// OP_DUTCH_BOUNTY flags.
pub const DUTCH_FLAG_EXPLICIT_READY_SLOT: u8 = 1 << 0;
pub const DUTCH_FLAGS_MASK: u8 = DUTCH_FLAG_EXPLICIT_READY_SLOT;

// Word packing / unpacking helpers (`B4` and `R3`).
#[inline(always)]
pub const fn pack_b4(op: u8, f1: u8, f2: u8, f3: u8) -> u32 {
    u32::from_le_bytes([op, f1, f2, f3])
}

#[inline(always)]
pub const fn unpack_b4(w: u32) -> (u8, u8, u8, u8) {
    let [b0, b1, b2, b3] = w.to_le_bytes();
    (b0, b1, b2, b3)
}

#[inline(always)]
pub const fn pack_r3(op: u8, dst: u8, a: u8, b: u8, sub: u8) -> u32 {
    (op as u32)
        | (((dst & 0x3F) as u32) << 8)
        | (((a & 0x3F) as u32) << 14)
        | (((b & 0x3F) as u32) << 20)
        | (((sub & 0x3F) as u32) << 26)
}

#[inline(always)]
pub const fn unpack_r3(w: u32) -> (u8, u8, u8, u8, u8) {
    (
        (w & 0xFF) as u8,
        ((w >> 8) & 0x3F) as u8,
        ((w >> 14) & 0x3F) as u8,
        ((w >> 20) & 0x3F) as u8,
        ((w >> 26) & 0x3F) as u8,
    )
}

/// Base of the on-chain custom error codes for runtime failures (`6000..=6057`).
pub const RUNTIME_ERROR_BASE: u32 = 6_000;
/// Base of the on-chain custom error codes reserved for verifier failures (`6100..=6138`).
pub const VERIFIER_ERROR_BASE: u32 = 6_100;

/// Runtime error names in exact code order (`6000..=6057`), matching `fixtures/runtime-error-names.txt`.
pub const RUNTIME_ERROR_NAMES: [&str; 58] = [
    "InvalidInstructionData",
    "InvalidTemplateAccount",
    "InvalidTemplateProgram",
    "TemplateNotUploading",
    "TemplateNotFinalized",
    "TemplateImmutable",
    "InvalidCreator",
    "InvalidChunkOffset",
    "HashMismatch",
    "CapabilityMismatch",
    "InvalidRunInputs",
    "InvalidRuntimeAccount",
    "InvalidAccountRange",
    "InvalidRegister",
    "TypeMismatch",
    "InvalidBoolData",
    "ArithmeticOverflow",
    "DivisionByZero",
    "RequirementFailed",
    "CpiDataTooLarge",
    "InvalidPdaDerivation",
    "MissingReturnData",
    "ReturnDataMismatch",
    "AccountConstraintFailed",
    "CpiAccountLimitExceeded",
    "LoopCountExceeded",
    "InstructionOutOfRange",
    "BytesOutOfRange",
    "WritableAccountBytesRead",
    "StrictReadonlyViolation",
    "SignerGroupViolation",
    "InvalidPostCondition",
    "PostConditionFailed",
    "AccountNotWritable",
    "InvalidGrantAccount",
    "InvalidGrantOwner",
    "InvalidGrantDelegate",
    "GrantRevoked",
    "GrantExpired",
    "GrantNotReady",
    "GrantExhausted",
    "GrantNotExpired",
    "InvalidRentRecipient",
    "BoundParamsHashMismatch",
    "TemplateNotVaultEligible",
    "GrantRequired",
    "InvalidVaultAccount",
    "SelfReentryForbidden",
    "BoundParamsOutOfRange",
    "GrantStateOutOfBounds",
    "InvalidDutchBounty",
    "GrantTemplateMismatch",
    "InvalidFeeConfig",
    "FeeConfigAlreadyInitialized",
    "InvalidFeeAuthority",
    "FeeConfigFrozen",
    "FeeExceedsCap",
    "InvalidFeeTreasury",
];

/// Verifier error names in exact code order (`6100..=6138`), matching `fixtures/verifier-error-names.txt`.
pub const VERIFIER_ERROR_NAMES: [&str; 39] = [
    "Truncated",
    "PayloadTooLarge",
    "InvalidMagic",
    "UnsupportedVersion",
    "InvalidReservedBytes",
    "SectionLengthMismatch",
    "CountOverflow",
    "TooManyAccounts",
    "TooManyInputs",
    "TooManyRegisters",
    "TooManyInstructions",
    "InvalidBatch",
    "InvalidAccountConstraint",
    "InvalidInput",
    "InvalidInstruction",
    "InvalidCpi",
    "InvalidCpiAccount",
    "InvalidDataSegment",
    "InvalidConst",
    "InvalidPubkey",
    "InvalidRegister",
    "RegisterNotInitialized",
    "TypeMismatch",
    "InvalidBlobRange",
    "ExcessiveCpiExpansion",
    "ExcessiveComputeUnits",
    "InvalidFlags",
    "InvalidCarry",
    "ReadOutOfBounds",
    "TooManyCpiAccounts",
    "InvalidReturnData",
    "InvalidMinIterations",
    "TooManyAccountGroups",
    "InvalidLoop",
    "InvalidBranch",
    "InvalidOutput",
    "InvalidIntrospection",
    "InvalidAccountGroup",
    "VaultPolicyNotEligible",
];

/// 48-byte `BVM2` program header with typed register bank counts, loop carry partitions, and
/// precomputed `u16` section offsets.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct ProgramHeader {
    magic: [u8; 4],
    version: u8,
    flags: u8,
    fixed_account_count: u8,
    batch_stride: u8,
    batch_min_iterations: u8,
    batch_max_iterations: u8,
    fixed_input_count: u8,
    row_input_count: u8,
    account_group_count: u8,
    regs_w64: u8,
    regs_w128: u8,
    regs_pk: u8,
    regs_bytes: u8,
    carry_limit_w64: u8,
    carry_limit_w128: u8,
    carry_limit_pk: u8,
    carry_limit_bytes: u8,
    const_u64_count: u8,
    cpi_count: u8,
    pubkey_count: u8,
    code_word_count_le: [u8; 2],
    cpi_account_count_le: [u8; 2],
    data_segment_count_le: [u8; 2],
    blob_len_le: [u8; 2],
    off_inputs_le: [u8; 2],
    off_consts_le: [u8; 2],
    off_code_le: [u8; 2],
    off_cpis_le: [u8; 2],
    off_cpi_accounts_le: [u8; 2],
    off_segments_le: [u8; 2],
    off_pubkeys_le: [u8; 2],
    off_blob_le: [u8; 2],
}

pub const PROGRAM_HEADER_LEN: usize = size_of::<ProgramHeader>();
const _: () = {
    assert!(PROGRAM_HEADER_LEN == 48);
};

impl ProgramHeader {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        flags: u8,
        fixed_account_count: u8,
        batch_stride: u8,
        batch_min_iterations: u8,
        batch_max_iterations: u8,
        fixed_input_count: u8,
        row_input_count: u8,
        account_group_count: u8,
        regs_w64: u8,
        regs_w128: u8,
        regs_pk: u8,
        regs_bytes: u8,
        carry_limit_w64: u8,
        carry_limit_w128: u8,
        carry_limit_pk: u8,
        carry_limit_bytes: u8,
        const_u64_count: u8,
        cpi_count: u8,
        pubkey_count: u8,
        code_word_count: u16,
        cpi_account_count: u16,
        data_segment_count: u16,
        blob_len: u16,
    ) -> Result<Self, TemplateError> {
        let acct_count = (fixed_account_count as usize) + (batch_stride as usize);
        let input_count = (fixed_input_count as usize) + (row_input_count as usize);

        let off_inputs = PROGRAM_HEADER_LEN
            .checked_add(acct_count * size_of::<AccountConstraint>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_consts = off_inputs
            .checked_add(input_count * size_of::<InputDescriptor>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_code = off_consts
            .checked_add((const_u64_count as usize) * size_of::<ConstU64>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_cpis = off_code
            .checked_add((code_word_count as usize) * 4)
            .ok_or(TemplateError::CountOverflow)?;
        let off_cpi_accounts = off_cpis
            .checked_add((cpi_count as usize) * size_of::<CpiDescriptor>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_segments = off_cpi_accounts
            .checked_add((cpi_account_count as usize) * size_of::<CpiAccountRecord>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_pubkeys = off_segments
            .checked_add((data_segment_count as usize) * size_of::<DataSegment>())
            .ok_or(TemplateError::CountOverflow)?;
        let off_blob = off_pubkeys
            .checked_add((pubkey_count as usize) * size_of::<PubkeyRecord>())
            .ok_or(TemplateError::CountOverflow)?;
        let total = off_blob
            .checked_add(blob_len as usize)
            .ok_or(TemplateError::CountOverflow)?;

        if total > MAX_TEMPLATE_PAYLOAD_LEN {
            return Err(TemplateError::PayloadTooLarge(total));
        }

        let to_u16 = |v: usize| u16::try_from(v).map_err(|_| TemplateError::CountOverflow);
        Ok(Self {
            magic: TEMPLATE_PROGRAM_MAGIC,
            version: TEMPLATE_PROGRAM_VERSION,
            flags,
            fixed_account_count,
            batch_stride,
            batch_min_iterations,
            batch_max_iterations,
            fixed_input_count,
            row_input_count,
            account_group_count,
            regs_w64,
            regs_w128,
            regs_pk,
            regs_bytes,
            carry_limit_w64,
            carry_limit_w128,
            carry_limit_pk,
            carry_limit_bytes,
            const_u64_count,
            cpi_count,
            pubkey_count,
            code_word_count_le: code_word_count.to_le_bytes(),
            cpi_account_count_le: cpi_account_count.to_le_bytes(),
            data_segment_count_le: data_segment_count.to_le_bytes(),
            blob_len_le: blob_len.to_le_bytes(),
            off_inputs_le: to_u16(off_inputs)?.to_le_bytes(),
            off_consts_le: to_u16(off_consts)?.to_le_bytes(),
            off_code_le: to_u16(off_code)?.to_le_bytes(),
            off_cpis_le: to_u16(off_cpis)?.to_le_bytes(),
            off_cpi_accounts_le: to_u16(off_cpi_accounts)?.to_le_bytes(),
            off_segments_le: to_u16(off_segments)?.to_le_bytes(),
            off_pubkeys_le: to_u16(off_pubkeys)?.to_le_bytes(),
            off_blob_le: to_u16(off_blob)?.to_le_bytes(),
        })
    }

    pub const fn magic(&self) -> &[u8; 4] {
        &self.magic
    }
    pub const fn version(&self) -> u8 {
        self.version
    }
    pub const fn flags(&self) -> u8 {
        self.flags
    }
    pub const fn fixed_account_count(&self) -> usize {
        self.fixed_account_count as usize
    }
    pub const fn batch_stride(&self) -> usize {
        self.batch_stride as usize
    }
    pub const fn batch_min_iterations(&self) -> usize {
        self.batch_min_iterations as usize
    }
    pub const fn batch_max_iterations(&self) -> usize {
        self.batch_max_iterations as usize
    }
    pub const fn fixed_input_count(&self) -> usize {
        self.fixed_input_count as usize
    }
    pub const fn row_input_count(&self) -> usize {
        self.row_input_count as usize
    }
    pub const fn total_input_count(&self) -> usize {
        self.fixed_input_count as usize + self.row_input_count as usize
    }
    pub const fn account_group_count(&self) -> usize {
        self.account_group_count as usize
    }
    pub const fn regs_w64(&self) -> usize {
        self.regs_w64 as usize
    }
    pub const fn regs_w128(&self) -> usize {
        self.regs_w128 as usize
    }
    pub const fn regs_pk(&self) -> usize {
        self.regs_pk as usize
    }
    pub const fn regs_bytes(&self) -> usize {
        self.regs_bytes as usize
    }
    pub const fn regs_for_bank(&self, bank: u8) -> usize {
        match bank {
            BANK_W64 => self.regs_w64(),
            BANK_W128 => self.regs_w128(),
            BANK_PK => self.regs_pk(),
            BANK_BYTES => self.regs_bytes(),
            _ => 0,
        }
    }
    pub const fn carry_limit_w64(&self) -> usize {
        self.carry_limit_w64 as usize
    }
    pub const fn carry_limit_w128(&self) -> usize {
        self.carry_limit_w128 as usize
    }
    pub const fn carry_limit_pk(&self) -> usize {
        self.carry_limit_pk as usize
    }
    pub const fn carry_limit_bytes(&self) -> usize {
        self.carry_limit_bytes as usize
    }
    pub const fn carry_limit_for_bank(&self, bank: u8) -> usize {
        match bank {
            BANK_W64 => self.carry_limit_w64(),
            BANK_W128 => self.carry_limit_w128(),
            BANK_PK => self.carry_limit_pk(),
            BANK_BYTES => self.carry_limit_bytes(),
            _ => 0,
        }
    }
    pub const fn const_u64_count(&self) -> usize {
        self.const_u64_count as usize
    }
    pub const fn cpi_count(&self) -> usize {
        self.cpi_count as usize
    }
    pub const fn pubkey_count(&self) -> usize {
        self.pubkey_count as usize
    }
    pub const fn code_word_count(&self) -> usize {
        u16::from_le_bytes(self.code_word_count_le) as usize
    }
    pub const fn cpi_account_count(&self) -> usize {
        u16::from_le_bytes(self.cpi_account_count_le) as usize
    }
    pub const fn data_segment_count(&self) -> usize {
        u16::from_le_bytes(self.data_segment_count_le) as usize
    }
    pub const fn blob_len(&self) -> usize {
        u16::from_le_bytes(self.blob_len_le) as usize
    }
    pub const fn off_inputs(&self) -> usize {
        u16::from_le_bytes(self.off_inputs_le) as usize
    }
    pub const fn off_consts(&self) -> usize {
        u16::from_le_bytes(self.off_consts_le) as usize
    }
    pub const fn off_code(&self) -> usize {
        u16::from_le_bytes(self.off_code_le) as usize
    }
    pub const fn off_cpis(&self) -> usize {
        u16::from_le_bytes(self.off_cpis_le) as usize
    }
    pub const fn off_cpi_accounts(&self) -> usize {
        u16::from_le_bytes(self.off_cpi_accounts_le) as usize
    }
    pub const fn off_segments(&self) -> usize {
        u16::from_le_bytes(self.off_segments_le) as usize
    }
    pub const fn off_pubkeys(&self) -> usize {
        u16::from_le_bytes(self.off_pubkeys_le) as usize
    }
    pub const fn off_blob(&self) -> usize {
        u16::from_le_bytes(self.off_blob_le) as usize
    }
    pub fn as_bytes(&self) -> &[u8] {
        IntoBytes::as_bytes(self)
    }
}

/// 16-byte `AccountConstraint` v2 supporting 2 owner pins, 1..=8B discriminator pin,
/// `DYNAMIC_WRITABLE`, and `STRICT_READONLY`.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct AccountConstraint {
    pub flags: u8,
    pub address_index: u8,
    pub owner_a_index: u8,
    pub owner_b_index: u8,
    pub min_data_len_le: [u8; 4],
    pub disc_offset_le: [u8; 2],
    pub disc_blob_offset_le: [u8; 2],
    pub disc_len: u8,
    pub reserved: [u8; 3],
}

const _: () = {
    assert!(size_of::<AccountConstraint>() == 16);
};

impl AccountConstraint {
    pub const fn min_data_len(&self) -> usize {
        u32::from_le_bytes(self.min_data_len_le) as usize
    }
    pub const fn disc_offset(&self) -> usize {
        u16::from_le_bytes(self.disc_offset_le) as usize
    }
    pub const fn disc_blob_offset(&self) -> usize {
        u16::from_le_bytes(self.disc_blob_offset_le) as usize
    }
    pub const fn disc_len(&self) -> usize {
        self.disc_len as usize
    }
}

/// 4-byte `InputDescriptor` v2.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct InputDescriptor {
    pub input_type: u8,
    pub reserved: u8,
    pub max_len_le: [u8; 2],
}

const _: () = {
    assert!(size_of::<InputDescriptor>() == 4);
};

impl InputDescriptor {
    pub const fn max_len(&self) -> usize {
        u16::from_le_bytes(self.max_len_le) as usize
    }
}

/// 8-byte `ConstU64` pool entry.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct ConstU64 {
    pub bytes_le: [u8; 8],
}

const _: () = {
    assert!(size_of::<ConstU64>() == 8);
};

impl ConstU64 {
    pub const fn new(value: u64) -> Self {
        Self {
            bytes_le: value.to_le_bytes(),
        }
    }
    pub const fn value(&self) -> u64 {
        u64::from_le_bytes(self.bytes_le)
    }
}

/// 12-byte `CpiDescriptor`.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct CpiDescriptor {
    pub program_account: u8,
    pub account_group: u8,
    pub account_start_le: [u8; 2],
    pub account_len: u8,
    pub segment_len: u8,
    pub segment_start_le: [u8; 2],
    pub max_data_len_le: [u8; 2],
    pub reserved: [u8; 2],
}

const _: () = {
    assert!(size_of::<CpiDescriptor>() == 12);
};

impl CpiDescriptor {
    pub const fn account_group(&self) -> Option<usize> {
        if self.account_group == NO_INDEX {
            None
        } else {
            Some(self.account_group as usize)
        }
    }
    pub const fn account_start(&self) -> usize {
        u16::from_le_bytes(self.account_start_le) as usize
    }
    pub const fn segment_start(&self) -> usize {
        u16::from_le_bytes(self.segment_start_le) as usize
    }
    pub const fn max_data_len(&self) -> usize {
        u16::from_le_bytes(self.max_data_len_le) as usize
    }
}

/// 2-byte `CpiAccountRecord`.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct CpiAccountRecord {
    pub account: u8,
    pub flags: u8,
}

const _: () = {
    assert!(size_of::<CpiAccountRecord>() == 2);
};

/// 6-byte `DataSegment`.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct DataSegment {
    pub kind: u8,
    pub register: u8,
    pub offset_le: [u8; 2],
    pub len_le: [u8; 2],
}

const _: () = {
    assert!(size_of::<DataSegment>() == 6);
};

impl DataSegment {
    pub const fn offset(&self) -> usize {
        u16::from_le_bytes(self.offset_le) as usize
    }
    pub const fn len(&self) -> usize {
        u16::from_le_bytes(self.len_le) as usize
    }
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 32-byte `PubkeyRecord`.
#[repr(C)]
#[derive(
    Clone, Copy, Debug, Eq, FromBytes, Immutable, IntoBytes, KnownLayout, PartialEq, Unaligned,
)]
pub struct PubkeyRecord {
    pub bytes: [u8; 32],
}

const _: () = {
    assert!(size_of::<PubkeyRecord>() == 32);
};

/// Zero-copy view over a `BVM2` bytecode payload.
#[derive(Clone, Copy, Debug)]
pub struct ProgramView<'data> {
    pub header: &'data ProgramHeader,
    pub accounts: &'data [AccountConstraint],
    pub inputs: &'data [InputDescriptor],
    pub consts_u64: &'data [ConstU64],
    pub code: &'data [[u8; 4]],
    pub cpis: &'data [CpiDescriptor],
    pub cpi_accounts: &'data [CpiAccountRecord],
    pub data_segments: &'data [DataSegment],
    pub pubkeys: &'data [PubkeyRecord],
    pub blob: &'data [u8],
}

impl<'data> ProgramView<'data> {
    /// Parses a `BVM2` payload strictly, validating header magic, version, flags, exact section
    /// offsets computed from header counts, and total payload length.
    pub fn parse(data: &'data [u8]) -> Result<Self, TemplateError> {
        if data.len() > MAX_TEMPLATE_PAYLOAD_LEN {
            return Err(TemplateError::PayloadTooLarge(data.len()));
        }
        let (header, _) =
            ProgramHeader::ref_from_prefix(data).map_err(|_| TemplateError::Truncated)?;
        if header.magic() != &TEMPLATE_PROGRAM_MAGIC {
            return Err(TemplateError::InvalidMagic);
        }
        if header.version() != TEMPLATE_PROGRAM_VERSION {
            return Err(TemplateError::UnsupportedVersion(header.version()));
        }
        if header.flags() & !PROGRAM_FLAGS_MASK != 0 {
            return Err(TemplateError::InvalidReservedBytes);
        }

        let account_count = header
            .fixed_account_count()
            .checked_add(header.batch_stride())
            .ok_or(TemplateError::CountOverflow)?;
        let input_count = header
            .fixed_input_count()
            .checked_add(header.row_input_count())
            .ok_or(TemplateError::CountOverflow)?;

        let exp_off_inputs = PROGRAM_HEADER_LEN
            .checked_add(
                account_count
                    .checked_mul(size_of::<AccountConstraint>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_consts = exp_off_inputs
            .checked_add(
                input_count
                    .checked_mul(size_of::<InputDescriptor>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_code = exp_off_consts
            .checked_add(
                header
                    .const_u64_count()
                    .checked_mul(size_of::<ConstU64>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_cpis = exp_off_code
            .checked_add(
                header
                    .code_word_count()
                    .checked_mul(4)
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_cpi_accounts = exp_off_cpis
            .checked_add(
                header
                    .cpi_count()
                    .checked_mul(size_of::<CpiDescriptor>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_segments = exp_off_cpi_accounts
            .checked_add(
                header
                    .cpi_account_count()
                    .checked_mul(size_of::<CpiAccountRecord>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_pubkeys = exp_off_segments
            .checked_add(
                header
                    .data_segment_count()
                    .checked_mul(size_of::<DataSegment>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_off_blob = exp_off_pubkeys
            .checked_add(
                header
                    .pubkey_count()
                    .checked_mul(size_of::<PubkeyRecord>())
                    .ok_or(TemplateError::CountOverflow)?,
            )
            .ok_or(TemplateError::CountOverflow)?;
        let exp_total = exp_off_blob
            .checked_add(header.blob_len())
            .ok_or(TemplateError::CountOverflow)?;

        if header.off_inputs() != exp_off_inputs
            || header.off_consts() != exp_off_consts
            || header.off_code() != exp_off_code
            || header.off_cpis() != exp_off_cpis
            || header.off_cpi_accounts() != exp_off_cpi_accounts
            || header.off_segments() != exp_off_segments
            || header.off_pubkeys() != exp_off_pubkeys
            || header.off_blob() != exp_off_blob
        {
            return Err(TemplateError::SectionLengthMismatch);
        }

        if data.len() < exp_total {
            return Err(TemplateError::Truncated);
        }
        if data.len() > exp_total {
            return Err(TemplateError::SectionLengthMismatch);
        }

        let accounts = slice_records::<AccountConstraint>(&data[PROGRAM_HEADER_LEN..exp_off_inputs])?;
        let inputs = slice_records::<InputDescriptor>(&data[exp_off_inputs..exp_off_consts])?;
        let consts_u64 = slice_records::<ConstU64>(&data[exp_off_consts..exp_off_code])?;
        let code = slice_records::<[u8; 4]>(&data[exp_off_code..exp_off_cpis])?;
        let cpis = slice_records::<CpiDescriptor>(&data[exp_off_cpis..exp_off_cpi_accounts])?;
        let cpi_accounts =
            slice_records::<CpiAccountRecord>(&data[exp_off_cpi_accounts..exp_off_segments])?;
        let data_segments =
            slice_records::<DataSegment>(&data[exp_off_segments..exp_off_pubkeys])?;
        let pubkeys = slice_records::<PubkeyRecord>(&data[exp_off_pubkeys..exp_off_blob])?;
        let blob = &data[exp_off_blob..exp_total];

        Ok(Self {
            header,
            accounts,
            inputs,
            consts_u64,
            code,
            cpis,
            cpi_accounts,
            data_segments,
            pubkeys,
            blob,
        })
    }

    /// Fast O(1) offset-based parser for finalized program-owned templates. Checks magic, version,
    /// monotonic section offsets, and exact `off_blob + blob_len == data.len()`, then casts each
    /// section slice directly without re-multiplying counts.
    #[inline(always)]
    pub fn parse_finalized(data: &'data [u8]) -> Option<Self> {
        let (header, _) = ProgramHeader::ref_from_prefix(data).ok()?;
        if header.magic != TEMPLATE_PROGRAM_MAGIC || header.version != TEMPLATE_PROGRAM_VERSION {
            return None;
        }
        let off_inputs = header.off_inputs();
        let off_consts = header.off_consts();
        let off_code = header.off_code();
        let off_cpis = header.off_cpis();
        let off_cpi_accounts = header.off_cpi_accounts();
        let off_segments = header.off_segments();
        let off_pubkeys = header.off_pubkeys();
        let off_blob = header.off_blob();
        let blob_len = header.blob_len();

        if PROGRAM_HEADER_LEN > off_inputs
            || off_inputs > off_consts
            || off_consts > off_code
            || off_code > off_cpis
            || off_cpis > off_cpi_accounts
            || off_cpi_accounts > off_segments
            || off_segments > off_pubkeys
            || off_pubkeys > off_blob
            || off_blob.checked_add(blob_len)? != data.len()
        {
            return None;
        }

        let accounts = <[AccountConstraint]>::ref_from_bytes(&data[PROGRAM_HEADER_LEN..off_inputs]).ok()?;
        let inputs = <[InputDescriptor]>::ref_from_bytes(&data[off_inputs..off_consts]).ok()?;
        let consts_u64 = <[ConstU64]>::ref_from_bytes(&data[off_consts..off_code]).ok()?;
        let code = <[[u8; 4]]>::ref_from_bytes(&data[off_code..off_cpis]).ok()?;
        let cpis = <[CpiDescriptor]>::ref_from_bytes(&data[off_cpis..off_cpi_accounts]).ok()?;
        let cpi_accounts =
            <[CpiAccountRecord]>::ref_from_bytes(&data[off_cpi_accounts..off_segments]).ok()?;
        let data_segments =
            <[DataSegment]>::ref_from_bytes(&data[off_segments..off_pubkeys]).ok()?;
        let pubkeys = <[PubkeyRecord]>::ref_from_bytes(&data[off_pubkeys..off_blob]).ok()?;
        let blob = &data[off_blob..];

        Some(Self {
            header,
            accounts,
            inputs,
            consts_u64,
            code,
            cpis,
            cpi_accounts,
            data_segments,
            pubkeys,
            blob,
        })
    }

    /// Reads the `u32` instruction word at word cursor `pc`.
    #[inline(always)]
    pub fn word(&self, pc: usize) -> Option<u32> {
        match self.code.get(pc) {
            Some(&bytes) => Some(u32::from_le_bytes(bytes)),
            None => None,
        }
    }

    /// Resolves an account reference (fixed or row when `in_row_loop == true`) to its constraint.
    pub fn account_constraint(&self, reference: u8, in_row_loop: bool) -> Option<&AccountConstraint> {
        if reference & ITERATION_ACCOUNT_BIT == 0 {
            let idx = reference as usize;
            if idx < self.header.fixed_account_count() {
                self.accounts.get(idx)
            } else {
                None
            }
        } else if !in_row_loop {
            None
        } else {
            let offset = (reference & !ITERATION_ACCOUNT_BIT) as usize;
            if offset >= self.header.batch_stride() {
                None
            } else {
                self.accounts.get(self.header.fixed_account_count() + offset)
            }
        }
    }

    /// Resolves an `OP_LOAD_INPUT` reference (fixed or row when `in_row_loop == true`) to its
    /// descriptor.
    pub fn input_descriptor(&self, reference: u8, in_row_loop: bool) -> Option<&InputDescriptor> {
        if reference & ITERATION_INPUT_BIT == 0 {
            let idx = reference as usize;
            if idx < self.header.fixed_input_count() {
                self.inputs.get(idx)
            } else {
                None
            }
        } else if !in_row_loop {
            None
        } else {
            let offset = (reference & !ITERATION_INPUT_BIT) as usize;
            if offset >= self.header.row_input_count() {
                None
            } else {
                self.inputs.get(self.header.fixed_input_count() + offset)
            }
        }
    }
}

fn slice_records<T>(bytes: &[u8]) -> Result<&[T], TemplateError>
where
    T: FromBytes + KnownLayout + Immutable,
{
    <[T]>::ref_from_bytes(bytes).map_err(|_| TemplateError::SectionLengthMismatch)
}

/// All 39 verifier error variants (`6100..=6138`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemplateError {
    Truncated,
    PayloadTooLarge(usize),
    InvalidMagic,
    UnsupportedVersion(u8),
    InvalidReservedBytes,
    SectionLengthMismatch,
    CountOverflow,
    TooManyAccounts,
    TooManyInputs,
    TooManyRegisters,
    TooManyInstructions,
    InvalidBatch,
    InvalidAccountConstraint(usize),
    InvalidInput(usize),
    InvalidInstruction(usize),
    InvalidCpi(usize),
    InvalidCpiAccount(usize),
    InvalidDataSegment(usize),
    InvalidConst(usize),
    InvalidPubkey(usize),
    InvalidRegister(u8),
    RegisterNotInitialized(u8),
    TypeMismatch,
    InvalidBlobRange,
    ExcessiveCpiExpansion,
    ExcessiveComputeUnits,
    InvalidFlags(usize),
    InvalidCarry(u8),
    ReadOutOfBounds(usize),
    TooManyCpiAccounts(usize),
    InvalidReturnData(usize),
    InvalidMinIterations,
    TooManyAccountGroups,
    InvalidLoop(usize),
    InvalidBranch(usize),
    InvalidOutput(usize),
    InvalidIntrospection(usize),
    InvalidAccountGroup(usize),
    VaultPolicyNotEligible(u16),
}

impl TemplateError {
    /// Stable on-chain custom error code (`6100..=6138`) and 16-bit context.
    pub fn code(&self) -> (u32, u16) {
        let clamp = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
        let (index, context) = match *self {
            Self::Truncated => (0, 0),
            Self::PayloadTooLarge(len) => (1, clamp(len)),
            Self::InvalidMagic => (2, 0),
            Self::UnsupportedVersion(version) => (3, version as u16),
            Self::InvalidReservedBytes => (4, 0),
            Self::SectionLengthMismatch => (5, 0),
            Self::CountOverflow => (6, 0),
            Self::TooManyAccounts => (7, 0),
            Self::TooManyInputs => (8, 0),
            Self::TooManyRegisters => (9, 0),
            Self::TooManyInstructions => (10, 0),
            Self::InvalidBatch => (11, 0),
            Self::InvalidAccountConstraint(index) => (12, clamp(index)),
            Self::InvalidInput(index) => (13, clamp(index)),
            Self::InvalidInstruction(index) => (14, clamp(index)),
            Self::InvalidCpi(index) => (15, clamp(index)),
            Self::InvalidCpiAccount(index) => (16, clamp(index)),
            Self::InvalidDataSegment(index) => (17, clamp(index)),
            Self::InvalidConst(index) => (18, clamp(index)),
            Self::InvalidPubkey(index) => (19, clamp(index)),
            Self::InvalidRegister(register) => (20, register as u16),
            Self::RegisterNotInitialized(register) => (21, register as u16),
            Self::TypeMismatch => (22, 0),
            Self::InvalidBlobRange => (23, 0),
            Self::ExcessiveCpiExpansion => (24, 0),
            Self::ExcessiveComputeUnits => (25, 0),
            Self::InvalidFlags(index) => (26, clamp(index)),
            Self::InvalidCarry(register) => (27, register as u16),
            Self::ReadOutOfBounds(index) => (28, clamp(index)),
            Self::TooManyCpiAccounts(index) => (29, clamp(index)),
            Self::InvalidReturnData(index) => (30, clamp(index)),
            Self::InvalidMinIterations => (31, 0),
            Self::TooManyAccountGroups => (32, 0),
            Self::InvalidLoop(index) => (33, clamp(index)),
            Self::InvalidBranch(index) => (34, clamp(index)),
            Self::InvalidOutput(index) => (35, clamp(index)),
            Self::InvalidIntrospection(index) => (36, clamp(index)),
            Self::InvalidAccountGroup(index) => (37, clamp(index)),
            Self::VaultPolicyNotEligible(missing_mask) => (38, missing_mask),
        };
        (VERIFIER_ERROR_BASE + index, context)
    }
}

impl fmt::Display for TemplateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl core::error::Error for TemplateError {}

/// Packs an error kind (`6000..=6057` or `6100..=6138`) and 16-bit context into one custom error code.
pub const fn encode_error(kind: u32, context: u16) -> u32 {
    kind | ((context as u32) << 16)
}

/// Splits a code produced by [`encode_error`] back into `(kind, context)`.
pub const fn decode_error(code: u32) -> (u32, u16) {
    (code & 0xffff, (code >> 16) as u16)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorSource {
    Runtime,
    Verifier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodedError {
    pub code: u32,
    pub kind: u32,
    pub name: &'static str,
    pub context: u16,
    pub source: ErrorSource,
}

/// Decodes a Ballista custom program error code, returning `None` for codes outside Ballista's ranges.
pub fn decode_ballista_error(code: u32) -> Option<DecodedError> {
    let (kind, context) = decode_error(code);
    let (names, base, source) = if kind >= VERIFIER_ERROR_BASE {
        (&VERIFIER_ERROR_NAMES[..], VERIFIER_ERROR_BASE, ErrorSource::Verifier)
    } else {
        (&RUNTIME_ERROR_NAMES[..], RUNTIME_ERROR_BASE, ErrorSource::Runtime)
    };
    let name = names.get(kind.checked_sub(base)? as usize)?;
    Some(DecodedError {
        code,
        kind,
        name,
        context,
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::encode_base58;

    #[test]
    fn well_known_addresses_match_base58() {
        assert_eq!(
            encode_base58(&BALLISTA_PROGRAM_ADDRESS),
            "BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR"
        );
        assert_eq!(
            encode_base58(&SYSTEM_PROGRAM_ADDRESS),
            "11111111111111111111111111111111"
        );
        assert_eq!(
            encode_base58(&TOKEN_PROGRAM_ADDRESS),
            "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        );
        assert_eq!(
            encode_base58(&TOKEN_2022_PROGRAM_ADDRESS),
            "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"
        );
        assert_eq!(
            encode_base58(&INSTRUCTIONS_SYSVAR_ID),
            "Sysvar1nstructions1111111111111111111111111"
        );
        assert_eq!(
            encode_base58(&BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS),
            "BPFLoaderUpgradeab1e11111111111111111111111"
        );
    }

    #[test]
    fn bpf_loader_upgradeable_program_address_decodes_official_base58_exact_bytes() {
        const OFFICIAL: &str = "BPFLoaderUpgradeab1e11111111111111111111111";
        assert_eq!(
            encode_base58(&BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS),
            OFFICIAL
        );

        const ALPHABET: &[u8; 58] =
            b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
        let mut decoded = [0u8; 32];
        for &ch in OFFICIAL.as_bytes() {
            let val = ALPHABET
                .iter()
                .position(|&b| b == ch)
                .expect("valid base58 char") as u32;
            let mut carry = val;
            for byte in decoded.iter_mut().rev() {
                carry += (*byte as u32) * 58;
                *byte = (carry & 0xFF) as u8;
                carry >>= 8;
            }
            assert_eq!(carry, 0, "base58 value must fit in 32 bytes");
        }
        assert_eq!(decoded, BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS);
    }

    #[test]
    fn error_name_tables_match_fixtures_and_enum_codes() {
        let runtime_fixture: alloc::vec::Vec<&str> =
            include_str!("../../../fixtures/runtime-error-names.txt")
                .lines()
                .filter(|line| !line.is_empty())
                .collect();
        assert_eq!(RUNTIME_ERROR_NAMES.len(), 58);
        assert_eq!(runtime_fixture, RUNTIME_ERROR_NAMES.to_vec());

        let verifier_fixture: alloc::vec::Vec<&str> =
            include_str!("../../../fixtures/verifier-error-names.txt")
                .lines()
                .filter(|line| !line.is_empty())
                .collect();
        assert_eq!(verifier_fixture, VERIFIER_ERROR_NAMES.to_vec());

        let variants = [
            TemplateError::Truncated,
            TemplateError::PayloadTooLarge(70_000),
            TemplateError::InvalidMagic,
            TemplateError::UnsupportedVersion(1),
            TemplateError::InvalidReservedBytes,
            TemplateError::SectionLengthMismatch,
            TemplateError::CountOverflow,
            TemplateError::TooManyAccounts,
            TemplateError::TooManyInputs,
            TemplateError::TooManyRegisters,
            TemplateError::TooManyInstructions,
            TemplateError::InvalidBatch,
            TemplateError::InvalidAccountConstraint(1),
            TemplateError::InvalidInput(2),
            TemplateError::InvalidInstruction(3),
            TemplateError::InvalidCpi(4),
            TemplateError::InvalidCpiAccount(5),
            TemplateError::InvalidDataSegment(6),
            TemplateError::InvalidConst(7),
            TemplateError::InvalidPubkey(8),
            TemplateError::InvalidRegister(9),
            TemplateError::RegisterNotInitialized(10),
            TemplateError::TypeMismatch,
            TemplateError::InvalidBlobRange,
            TemplateError::ExcessiveCpiExpansion,
            TemplateError::ExcessiveComputeUnits,
            TemplateError::InvalidFlags(11),
            TemplateError::InvalidCarry(12),
            TemplateError::ReadOutOfBounds(13),
            TemplateError::TooManyCpiAccounts(14),
            TemplateError::InvalidReturnData(15),
            TemplateError::InvalidMinIterations,
            TemplateError::TooManyAccountGroups,
            TemplateError::InvalidLoop(16),
            TemplateError::InvalidBranch(17),
            TemplateError::InvalidOutput(18),
            TemplateError::InvalidIntrospection(19),
            TemplateError::InvalidAccountGroup(20),
            TemplateError::VaultPolicyNotEligible(0x0800),
        ];
        assert_eq!(variants.len(), 39);
        for (idx, variant) in variants.iter().enumerate() {
            let (code, _) = variant.code();
            assert_eq!(code, VERIFIER_ERROR_BASE + idx as u32);
            let name = alloc::format!("{variant:?}");
            let bare = name.split('(').next().unwrap();
            assert_eq!(VERIFIER_ERROR_NAMES[idx], bare);
        }
        assert_eq!(
            TemplateError::VaultPolicyNotEligible(0x085B).code(),
            (VERIFIER_ERROR_BASE + 38, 0x085B)
        );
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 33).unwrap().name, "AccountNotWritable");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 34).unwrap().name, "InvalidGrantAccount");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 51).unwrap().name, "GrantTemplateMismatch");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 52).unwrap().name, "InvalidFeeConfig");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 53).unwrap().name, "FeeConfigAlreadyInitialized");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 54).unwrap().name, "InvalidFeeAuthority");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 55).unwrap().name, "FeeConfigFrozen");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 56).unwrap().name, "FeeExceedsCap");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 57).unwrap().name, "InvalidFeeTreasury");
        assert_eq!(decode_ballista_error(RUNTIME_ERROR_BASE + 58), None);
        assert_eq!(decode_ballista_error(VERIFIER_ERROR_BASE + 37).unwrap().name, "InvalidAccountGroup");
        assert_eq!(decode_ballista_error(VERIFIER_ERROR_BASE + 38).unwrap().name, "VaultPolicyNotEligible");
        assert_eq!(decode_ballista_error(VERIFIER_ERROR_BASE + 39), None);
    }

    #[test]
    fn r3_and_b4_word_packers_round_trip() {
        let w = pack_r3(OP_ALU_64, 63, 42, 17, ALU64_ADD_U64 | ALU_FLAG_IMM_RHS);
        assert_eq!(
            unpack_r3(w),
            (OP_ALU_64, 63, 42, 17, ALU64_ADD_U64 | ALU_FLAG_IMM_RHS)
        );
        let b = pack_b4(OP_IF, 12, 0x34, 0x12);
        assert_eq!(unpack_b4(b), (OP_IF, 12, 0x34, 0x12));
    }
}
