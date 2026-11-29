/**
 * Every `BVM2` + Lighthouse v2 wire constant, limit, opcode, sub-op, flag bit and error name.
 * Cross-checked against `common/src/template/{wire,verify,account,trailer}.rs`, `common/src/kernel.rs`
 * and `clients/js/src/{wire,trailer}.ts` (see `/tmp/bvm2-spec.md` §1–§9, §13).
 */

// --- §1 Constants & SVM-aligned limits -------------------------------------------------------

export const BALLISTA_PROGRAM_ID = 'BLSTAmUBA29tcRUvoq5DBYxRhGptrnWPtfQW65RszRWR';
export const TEMPLATE_SEED = 'template';
export const VAULT_SEED = 'vault';
export const GRANT_SEED = 'grant';
export const FEE_CONFIG_SEED = 'fee_config';
export const TEMPLATE_ACCOUNT_DISCRIMINATOR = 1;
export const TEMPLATE_ACCOUNT_VERSION = 3;
export const TEMPLATE_ACCOUNT_HEADER_LEN = 128;
export const TEMPLATE_BASE_HEADER_LEN = 80;
export const CAPABILITY_MANIFEST_LEN = 48;
export const GRANT_ACCOUNT_DISCRIMINATOR = 2;
export const GRANT_ACCOUNT_VERSION = 1;
export const GRANT_ACCOUNT_HEADER_LEN = 200;
export const FEE_CONFIG_ACCOUNT_DISCRIMINATOR = 3;
export const FEE_CONFIG_ACCOUNT_VERSION = 1;
export const FEE_CONFIG_ACCOUNT_LENGTH = 88;
export const FEE_CONFIG_FLAGS_MASK = 0;
export const FEE_UPDATE_FLAG_FREEZE_AUTHORITY = 1 << 0;
export const FEE_UPDATE_FLAGS_MASK = FEE_UPDATE_FLAG_FREEZE_AUTHORITY;
export const DEFAULT_TEMPLATE_FEE_LAMPORTS = 10_000_000n;
export const DEFAULT_GRANT_FEE_LAMPORTS = 2_000_000n;
export const MAX_TEMPLATE_FEE_LAMPORTS = 100_000_000n;
export const MAX_GRANT_FEE_LAMPORTS = 20_000_000n;
export const MAX_GRANT_STATE_LEN = 128;
export const MAX_BOUND_PARAMS_BYTES = 1_024;
export const EMPTY_BOUND_PARAMS_HASH = Uint8Array.of(
  0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
  0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
);
export const GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST = 1 << 0;
export const GRANT_FLAG_PUBLIC_DELEGATE = 1 << 1;
export const GRANT_FLAG_REVOKED = 1 << 2;
export const GRANT_CREATE_FLAGS_MASK = GRANT_FLAG_AUTO_CLOSE_ON_EXHAUST | GRANT_FLAG_PUBLIC_DELEGATE;
export const GRANT_FLAGS_MASK = GRANT_CREATE_FLAGS_MASK | GRANT_FLAG_REVOKED;
export const VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS = 1 << 0;
export const VAULT_OWNER_INVOKE_FLAGS_MASK = VAULT_OWNER_INVOKE_FLAG_EXPLICIT_MASKS;
export const RUN_EVENT_ORIGIN_GRANT = 2;
export const GRANT_EMIT_ORIGIN_LEN = 64;
export const TEMPLATE_STATE_UPLOADING = 0;
export const TEMPLATE_STATE_FINALIZED = 1;
export const TEMPLATE_PROGRAM_MAGIC = Uint8Array.of(0x42, 0x56, 0x4d, 0x32); // "BVM2"
export const TEMPLATE_PROGRAM_VERSION = 2;
export const PROGRAM_HEADER_LEN = 48;
export const ACCOUNT_CONSTRAINT_LEN = 16;
export const INPUT_DESCRIPTOR_LEN = 4;
export const CONST_U64_LEN = 8;
export const CODE_WORD_LEN = 4;
export const CPI_DESCRIPTOR_LEN = 12;
export const CPI_ACCOUNT_RECORD_LEN = 2;
export const DATA_SEGMENT_LEN = 6;
export const PUBKEY_RECORD_LEN = 32;

export const MAX_TEMPLATE_PAYLOAD_LEN = 10_240;
export const MAX_INLINE_PAYLOAD_LEN = 4_096;
export const MAX_RUNTIME_ACCOUNTS = 64;
export const MAX_BATCH_STRIDE = 16;
export const MAX_INPUTS = 32;
export const MAX_ROW_INPUTS = 8;
export const MAX_INPUT_VALUES = 256;
export const MAX_INPUT_BYTES = 1_024;
export const MAX_ACCOUNT_GROUPS = 8;
export const MAX_REGS_W64 = 64;
export const MAX_REGS_W128 = 32;
export const MAX_REGS_PK = 32;
export const MAX_REGS_BYTES = 32;
export const MAX_CONSTS_U64 = 128;
export const MAX_PUBKEYS = 128;
export const MAX_CODE_WORDS = 1_024;
export const MAX_VM_INSTRUCTIONS = 512;
export const MAX_CPI_DESCRIPTORS = 64;
export const MAX_EXPANDED_CPIS = 64;
export const MAX_CPI_ACCOUNTS = 64;
export const MAX_CPI_DATA_LEN = 4_096;
export const MAX_LOOPS = 8;
export const MAX_IF_DEPTH = 4;
export const MAX_WORST_CASE_VM_CU = 400_000;
export const MAX_PDA_SEEDS = 15;
export const MAX_PDA_SEED_LEN = 32;
export const MAX_RETURN_DATA_LEN = 1_024;
export const MAX_MERKLE_DEPTH = 32;
export const MAX_DISC_LEN = 8;
export const MAX_POST_CONDITIONS = 16;
export const MAX_TRAILER_BYTES = 512;
export const MAX_SHA256_SEGMENTS = 32;
export const MAX_OUTPUT_SEGMENTS = 64;
export const NO_INDEX = 0xff;
export const ITERATION_ACCOUNT_BIT = 0x80;
export const ITERATION_INPUT_BIT = ITERATION_ACCOUNT_BIT;
export const MIN_EMIT_TAG_LEN = 4;
export const RUN_EVENT_TAG_FAMILY = Uint8Array.of(0x42, 0x45, 0x56); // "BEV"
export const RUN_EVENT_MAGIC = Uint8Array.of(0x42, 0x45, 0x56, 0x32); // "BEV2"
export const RUN_EVENT_LEN = 48;
export const INLINE_EMIT_ORIGIN = Uint8Array.of(0x49, 0x4e, 0x4c, 0x49, 0x4e, 0x45); // "INLINE"
export const CALLEE_SET_HASH_DOMAIN = 'BVM2_CALLEES';

/** Execution-mode size thresholds used by the Studio byte-size meter. */
export const INLINE_COMFORT_BYTES = 250;
export const SINGLE_TX_CREATE_BYTES = 891;

// --- §2 Instruction discriminators & flags ---------------------------------------------------

export const IX_CREATE_TEMPLATE = 0;
export const IX_BEGIN_TEMPLATE = 1;
export const IX_WRITE_TEMPLATE_CHUNK = 2;
export const IX_FINALIZE_TEMPLATE = 3;
export const IX_CANCEL_TEMPLATE = 4;
export const IX_CLOSE_TEMPLATE = 5;
export const IX_RUN = 6;
export const IX_RUN_CHECKED = 7;
export const IX_RUN_INLINE = 8;
export const IX_CREATE_GRANT = 9;
export const IX_REVOKE_GRANT = 10;
export const IX_CLOSE_GRANT = 11;
export const IX_RUN_AS_GRANT = 12;
export const IX_VAULT_OWNER_INVOKE = 13;
export const IX_INIT_FEE_CONFIG = 14;
export const IX_UPDATE_FEE_CONFIG = 15;

export const TEMPLATE_FLAG_IMMUTABLE = 1 << 0;
export const TEMPLATE_FLAGS_MASK = TEMPLATE_FLAG_IMMUTABLE;
export const RUN_FLAG_HAS_TRAILER = 1 << 0;
export const RUN_FLAGS_MASK = RUN_FLAG_HAS_TRAILER;
export const PROGRAM_FLAG_EMIT_EVENT = 1 << 0;
export const PROGRAM_FLAGS_MASK = PROGRAM_FLAG_EMIT_EVENT;

// --- §4.2 AccountConstraint flags -------------------------------------------------------------

export const ACCOUNT_SIGNER = 1 << 0;
export const ACCOUNT_WRITABLE = 1 << 1;
export const ACCOUNT_EXECUTABLE = 1 << 2;
export const ACCOUNT_DYNAMIC_WRITABLE = 1 << 3;
export const ACCOUNT_STRICT_READONLY = 1 << 4;
export const ACCOUNT_VAULT_SIGNER = 1 << 5;
export const ACCOUNT_FLAGS_MASK = 0x3f;
export const ACCOUNT_WRITABILITY_MASK = ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_STRICT_READONLY;
export const CPI_ACCOUNT_FLAGS_MASK = ACCOUNT_SIGNER | ACCOUNT_WRITABLE | ACCOUNT_DYNAMIC_WRITABLE | ACCOUNT_VAULT_SIGNER;

// --- §4.3 Input descriptors -------------------------------------------------------------------

export const INPUT_BOOL = 1;
export const INPUT_U8 = 2;
export const INPUT_U16 = 3;
export const INPUT_U32 = 4;
export const INPUT_I32 = 5;
export const INPUT_U64 = 6;
export const INPUT_I64 = 7;
export const INPUT_U128 = 8;
export const INPUT_PUBKEY = 9;
export const INPUT_BYTES = 10;

export type InputTypeName = 'bool' | 'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'pubkey' | 'bytes';
export const INPUT_TYPE_CODES: Readonly<Record<InputTypeName, number>> = {
  bool: INPUT_BOOL,
  u8: INPUT_U8,
  u16: INPUT_U16,
  u32: INPUT_U32,
  i32: INPUT_I32,
  u64: INPUT_U64,
  i64: INPUT_I64,
  u128: INPUT_U128,
  pubkey: INPUT_PUBKEY,
  bytes: INPUT_BYTES,
};
export const INPUT_TYPE_NAMES: Readonly<Record<number, InputTypeName>> = Object.fromEntries(
  Object.entries(INPUT_TYPE_CODES).map(([k, v]) => [v, k as InputTypeName]),
);
export const INPUT_WIRE_WIDTH: Readonly<Record<number, number>> = {
  [INPUT_BOOL]: 1,
  [INPUT_U8]: 1,
  [INPUT_U16]: 2,
  [INPUT_U32]: 4,
  [INPUT_I32]: 4,
  [INPUT_U64]: 8,
  [INPUT_I64]: 8,
  [INPUT_U128]: 16,
  [INPUT_PUBKEY]: 32,
};

// --- §4.4 Data segments -----------------------------------------------------------------------

export const DATA_LITERAL = 0;
export const DATA_REG_U8 = 1;
export const DATA_REG_U16 = 2;
export const DATA_REG_U32 = 3;
export const DATA_REG_I32 = 4;
export const DATA_REG_U64 = 5;
export const DATA_REG_I64 = 6;
export const DATA_REG_U128 = 7;
export const DATA_REG_I128 = 8;
export const DATA_REG_PUBKEY = 9;
export const DATA_REG_BOOL = 10;
export const DATA_REG_BYTES = 11;

export type DataEncodingName = 'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bool' | 'bytes';
export const DATA_ENCODING_KINDS: Readonly<Record<DataEncodingName, number>> = {
  u8: DATA_REG_U8,
  u16: DATA_REG_U16,
  u32: DATA_REG_U32,
  i32: DATA_REG_I32,
  u64: DATA_REG_U64,
  i64: DATA_REG_I64,
  u128: DATA_REG_U128,
  i128: DATA_REG_I128,
  pubkey: DATA_REG_PUBKEY,
  bool: DATA_REG_BOOL,
  bytes: DATA_REG_BYTES,
};
export const DATA_KIND_NAMES: Readonly<Record<number, DataEncodingName>> = Object.fromEntries(
  Object.entries(DATA_ENCODING_KINDS).map(([k, v]) => [v, k as DataEncodingName]),
);

// --- §5.2 Register banks ----------------------------------------------------------------------

export const BANK_W64 = 0;
export const BANK_W128 = 1;
export const BANK_PK = 2;
export const BANK_BYTES = 3;
export type Bank = 0 | 1 | 2 | 3;
export const BANK_LIMITS: readonly number[] = [MAX_REGS_W64, MAX_REGS_W128, MAX_REGS_PK, MAX_REGS_BYTES];
export const BANK_PREFIX: readonly string[] = ['w', 'q', 'k', 'b'];
export const BANK_NAMES: readonly string[] = ['w64', 'w128', 'pk', 'bytes'];

/** Static register types tracked by the verifier. */
export type RegType = 'bool' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey' | 'bytes';
export function regTypeBank(t: RegType): Bank {
  switch (t) {
    case 'bool':
    case 'u64':
    case 'i64':
      return BANK_W64;
    case 'u128':
    case 'i128':
      return BANK_W128;
    case 'pubkey':
      return BANK_PK;
    case 'bytes':
      return BANK_BYTES;
  }
}

export function inputTypeRegType(code: number): RegType | undefined {
  switch (code) {
    case INPUT_BOOL:
      return 'bool';
    case INPUT_U8:
    case INPUT_U16:
    case INPUT_U32:
    case INPUT_U64:
      return 'u64';
    case INPUT_I32:
    case INPUT_I64:
      return 'i64';
    case INPUT_U128:
      return 'u128';
    case INPUT_PUBKEY:
      return 'pubkey';
    case INPUT_BYTES:
      return 'bytes';
    default:
      return undefined;
  }
}

/** `(expected reg type, fixed byte width)` per `DATA_REG_*` kind (`0` width for bytes). */
export function dataSegmentRegSpec(kind: number): [RegType, number] | undefined {
  switch (kind) {
    case DATA_REG_U8:
      return ['u64', 1];
    case DATA_REG_U16:
      return ['u64', 2];
    case DATA_REG_U32:
      return ['u64', 4];
    case DATA_REG_I32:
      return ['i64', 4];
    case DATA_REG_U64:
      return ['u64', 8];
    case DATA_REG_I64:
      return ['i64', 8];
    case DATA_REG_U128:
      return ['u128', 16];
    case DATA_REG_I128:
      return ['i128', 16];
    case DATA_REG_PUBKEY:
      return ['pubkey', 32];
    case DATA_REG_BOOL:
      return ['bool', 1];
    case DATA_REG_BYTES:
      return ['bytes', 0];
    default:
      return undefined;
  }
}

// --- §5.3 Opcodes (1..=37) --------------------------------------------------------------------

export const OP_LOAD_INPUT = 1;
export const OP_CONST = 2;
export const OP_MOVE = 3;
export const OP_ALU_64 = 4;
export const OP_ALU_128 = 5;
export const OP_MUL_DIV = 6;
export const OP_POW10 = 7;
export const OP_SIGNED_DELTA = 8;
export const OP_CMP_64 = 9;
export const OP_CMP_128 = 10;
export const OP_EQ_FIXED = 11;
export const OP_SELECT = 12;
export const OP_REQUIRE = 13;
export const OP_IF = 14;
export const OP_ELSE = 15;
export const OP_ENDIF = 16;
export const OP_FOREACH = 17;
export const OP_REPEAT = 18;
export const OP_BREAK_IF = 19;
export const OP_ACCOUNT_META = 20;
export const OP_READ_ACCOUNT = 21;
export const OP_REVALIDATE_ACCOUNT = 22;
export const OP_READ_BYTES = 23;
export const OP_SLICE_BYTES = 24;
export const OP_BYTES_LEN = 25;
export const OP_CAPTURE_RETURN_DATA = 26;
export const OP_SHA256 = 27;
export const OP_VERIFY_MERKLE = 28;
export const OP_DERIVE_PDA = 29;
export const OP_CREATE_PDA = 30;
export const OP_CLOCK = 31;
export const OP_IX_META = 32;
export const OP_IX_READ = 33;
export const OP_INVOKE = 34;
export const OP_GUARD_SIGNER_GROUP = 35;
export const OP_EMIT = 36;
export const OP_SET_RETURN_DATA = 37;
export const OP_INVOKE_VAULT_SIGNED = 38;
export const OP_READ_BOUND_PARAM = 39;
export const OP_READ_GRANT_STATE = 40;
export const OP_WRITE_GRANT_STATE = 41;
export const OP_DUTCH_BOUNTY = 42;

export const OPCODE_NAMES: Readonly<Record<number, string>> = {
  1: 'LOAD_INPUT',
  2: 'CONST',
  3: 'MOVE',
  4: 'ALU_64',
  5: 'ALU_128',
  6: 'MUL_DIV',
  7: 'POW10',
  8: 'SIGNED_DELTA',
  9: 'CMP_64',
  10: 'CMP_128',
  11: 'EQ_FIXED',
  12: 'SELECT',
  13: 'REQUIRE',
  14: 'IF',
  15: 'ELSE',
  16: 'ENDIF',
  17: 'FOREACH',
  18: 'REPEAT',
  19: 'BREAK_IF',
  20: 'ACCOUNT_META',
  21: 'READ_ACCOUNT',
  22: 'REVALIDATE_ACCOUNT',
  23: 'READ_BYTES',
  24: 'SLICE_BYTES',
  25: 'BYTES_LEN',
  26: 'CAPTURE_RETURN_DATA',
  27: 'SHA256',
  28: 'VERIFY_MERKLE',
  29: 'DERIVE_PDA',
  30: 'CREATE_PDA',
  31: 'CLOCK',
  32: 'IX_META',
  33: 'IX_READ',
  34: 'INVOKE',
  35: 'GUARD_SIGNER_GROUP',
  36: 'EMIT',
  37: 'SET_RETURN_DATA',
  38: 'INVOKE_VAULT_SIGNED',
  39: 'READ_BOUND_PARAM',
  40: 'READ_GRANT_STATE',
  41: 'WRITE_GRANT_STATE',
  42: 'DUTCH_BOUNTY',
};

// OP_CONST kinds
export const CONST_BOOL = 0;
export const CONST_U64 = 1;
export const CONST_I64 = 2;
export const CONST_PUBKEY = 3;
export const CONST_U128 = 4;
export const CONST_I128 = 5;
export const CONST_BYTES = 6;

// ALU flags & sub-ops
export const ALU_FLAG_IMM_RHS = 0x20;
export const ALU_SUB_MASK = 0x1f;

export const ALU64_ADD_U64 = 0;
export const ALU64_SUB_U64 = 1;
export const ALU64_MUL_U64 = 2;
export const ALU64_DIV_U64 = 3;
export const ALU64_REM_U64 = 4;
export const ALU64_MIN_U64 = 5;
export const ALU64_MAX_U64 = 6;
export const ALU64_SHL_U64 = 7;
export const ALU64_SHR_U64 = 8;
export const ALU64_BIT_AND_U64 = 9;
export const ALU64_BIT_OR_U64 = 10;
export const ALU64_BIT_XOR_U64 = 11;
export const ALU64_ADD_I64 = 12;
export const ALU64_SUB_I64 = 13;
export const ALU64_MUL_I64 = 14;
export const ALU64_DIV_I64 = 15;
export const ALU64_REM_I64 = 16;
export const ALU64_MIN_I64 = 17;
export const ALU64_MAX_I64 = 18;
export const ALU64_BOOL_AND = 19;
export const ALU64_BOOL_OR = 20;
export const ALU64_BOOL_NOT = 21;
export const ALU64_CAST_U64_TO_I64 = 22;
export const ALU64_CAST_I64_TO_U64 = 23;
export const ALU64_NEG_I64 = 24;
export const ALU64_ABS_I64 = 25;

export const ALU64_NAMES: readonly string[] = [
  'ADD_U64', 'SUB_U64', 'MUL_U64', 'DIV_U64', 'REM_U64', 'MIN_U64', 'MAX_U64', 'SHL_U64', 'SHR_U64',
  'BIT_AND_U64', 'BIT_OR_U64', 'BIT_XOR_U64', 'ADD_I64', 'SUB_I64', 'MUL_I64', 'DIV_I64', 'REM_I64',
  'MIN_I64', 'MAX_I64', 'BOOL_AND', 'BOOL_OR', 'BOOL_NOT', 'CAST_U64_TO_I64', 'CAST_I64_TO_U64',
  'NEG_I64', 'ABS_I64',
];

export const ALU128_ADD_U128 = 0;
export const ALU128_SUB_U128 = 1;
export const ALU128_MUL_U128 = 2;
export const ALU128_DIV_U128 = 3;
export const ALU128_REM_U128 = 4;
export const ALU128_MIN_U128 = 5;
export const ALU128_MAX_U128 = 6;
export const ALU128_SHL_U128 = 7;
export const ALU128_SHR_U128 = 8;
export const ALU128_BIT_AND_U128 = 9;
export const ALU128_BIT_OR_U128 = 10;
export const ALU128_BIT_XOR_U128 = 11;
export const ALU128_ADD_I128 = 12;
export const ALU128_SUB_I128 = 13;
export const ALU128_MUL_I128 = 14;
export const ALU128_DIV_I128 = 15;
export const ALU128_REM_I128 = 16;
export const ALU128_MIN_I128 = 17;
export const ALU128_MAX_I128 = 18;
export const ALU128_CAST_U64_TO_U128 = 19;
export const ALU128_CAST_I64_TO_U128 = 20;
export const ALU128_CAST_U64_TO_I128 = 21;
export const ALU128_CAST_I64_TO_I128 = 22;
export const ALU128_CAST_U128_TO_U64 = 23;
export const ALU128_CAST_U128_TO_I64 = 24;
export const ALU128_CAST_I128_TO_I64 = 25;
export const ALU128_CAST_I128_TO_U64 = 26;
export const ALU128_CAST_U128_TO_I128 = 27;
export const ALU128_CAST_I128_TO_U128 = 28;
export const ALU128_NEG_I128 = 29;
export const ALU128_ABS_I128 = 30;

export const ALU128_NAMES: readonly string[] = [
  'ADD_U128', 'SUB_U128', 'MUL_U128', 'DIV_U128', 'REM_U128', 'MIN_U128', 'MAX_U128', 'SHL_U128',
  'SHR_U128', 'BIT_AND_U128', 'BIT_OR_U128', 'BIT_XOR_U128', 'ADD_I128', 'SUB_I128', 'MUL_I128',
  'DIV_I128', 'REM_I128', 'MIN_I128', 'MAX_I128', 'CAST_U64_TO_U128', 'CAST_I64_TO_U128',
  'CAST_U64_TO_I128', 'CAST_I64_TO_I128', 'CAST_U128_TO_U64', 'CAST_U128_TO_I64', 'CAST_I128_TO_I64',
  'CAST_I128_TO_U64', 'CAST_U128_TO_I128', 'CAST_I128_TO_U128', 'NEG_I128', 'ABS_I128',
];

export const MUL_DIV_FLAG_ROUND_UP = 1 << 0;
export const MUL_DIV_FLAG_IS_U128 = 1 << 1;
export const MUL_DIV_FLAGS_MASK = MUL_DIV_FLAG_ROUND_UP | MUL_DIV_FLAG_IS_U128;

export const POW10_FLAG_U128 = 0;
export const POW10_FLAG_U64 = 1;

export const DELTA_U64_TO_I64 = 0;
export const DELTA_U64_TO_I128 = 1;
export const DELTA_I64_TO_I128 = 2;
export const DELTA_U128_TO_I128 = 3;

export const CMP_EQ = 0;
export const CMP_NE = 1;
export const CMP_LT = 2;
export const CMP_LTE = 3;
export const CMP_GT = 4;
export const CMP_GTE = 5;
export const CMP_CC_MASK = 0x07;
export const CMP_FLAG_SIGNED = 1 << 3;
export const CMP_FLAG_BOOL = 1 << 4;
export const CMP_FLAG_IMM_RHS = 1 << 5;
export const CMP_NAMES: readonly string[] = ['EQ', 'NE', 'LT', 'LTE', 'GT', 'GTE'];

export const EQ_FIXED_FLAG_BYTES = 1 << 0;
export const EQ_FIXED_FLAG_NE = 1 << 1;

// OP_ACCOUNT_META sub-ops
export const META_KEY = 0;
export const META_OWNER = 1;
export const META_LAMPORTS = 2;
export const META_DATA_LEN = 3;
export const META_IS_EMPTY = 4;
export const META_IS_WRITABLE = 5;
export const META_LOOP_INDEX = 6;
export const META_GROUP_LEN = 7;
export const META_GRANT_OWNER = 8;
export const META_GRANT_DELEGATE = 9;
export const META_GRANT_CALLER = 10;
export const META_GRANT_READY_SLOT = 11;
export const META_GRANT_EXPIRY_TS = 12;
export const META_GRANT_RUNS_USED = 13;
export const META_GRANT_MAX_RUNS = 14;
export const META_NAMES: readonly string[] = [
  'KEY', 'OWNER', 'LAMPORTS', 'DATA_LEN', 'IS_EMPTY', 'IS_WRITABLE', 'LOOP_INDEX', 'GROUP_LEN',
  'GRANT_OWNER', 'GRANT_DELEGATE', 'GRANT_CALLER', 'GRANT_READY_SLOT', 'GRANT_EXPIRY_TS', 'GRANT_RUNS_USED', 'GRANT_MAX_RUNS',
];

export const DUTCH_FLAG_EXPLICIT_READY_SLOT = 1 << 0;
export const DUTCH_FLAGS_MASK = DUTCH_FLAG_EXPLICIT_READY_SLOT;

// ReadKind (4-bit selector)
export const READ_BOOL = 0;
export const READ_U8 = 1;
export const READ_U16 = 2;
export const READ_U32 = 3;
export const READ_I32 = 4;
export const READ_U64 = 5;
export const READ_I64 = 6;
export const READ_U128 = 7;
export const READ_I128 = 8;
export const READ_PUBKEY = 9;
export const READ_BYTES = 10;
export const READ_KIND_MASK = 0x0f;
export const READ_FLAG_DYN_LEN = 0x40;
export const READ_FLAG_DYN_OFFSET = 0x80;

export type ReadTypeName = 'bool' | 'u8' | 'u16' | 'u32' | 'i32' | 'u64' | 'i64' | 'u128' | 'i128' | 'pubkey';
export const READ_KIND_NAMES: readonly string[] = ['bool', 'u8', 'u16', 'u32', 'i32', 'u64', 'i64', 'u128', 'i128', 'pubkey', 'bytes'];
export const READ_KIND_CODES: Readonly<Record<ReadTypeName | 'bytes', number>> = {
  bool: READ_BOOL,
  u8: READ_U8,
  u16: READ_U16,
  u32: READ_U32,
  i32: READ_I32,
  u64: READ_U64,
  i64: READ_I64,
  u128: READ_U128,
  i128: READ_I128,
  pubkey: READ_PUBKEY,
  bytes: READ_BYTES,
};

/** `(RegType, byte width)` for scalar read kinds `0..=9`. */
export function readScalarSpec(kind: number): [RegType, number] | undefined {
  switch (kind) {
    case READ_BOOL:
      return ['bool', 1];
    case READ_U8:
      return ['u64', 1];
    case READ_U16:
      return ['u64', 2];
    case READ_U32:
      return ['u64', 4];
    case READ_I32:
      return ['i64', 4];
    case READ_U64:
      return ['u64', 8];
    case READ_I64:
      return ['i64', 8];
    case READ_U128:
      return ['u128', 16];
    case READ_I128:
      return ['i128', 16];
    case READ_PUBKEY:
      return ['pubkey', 32];
    default:
      return undefined;
  }
}

export const SLICE_FLAG_DYN_OFFSET = 1 << 0;
export const SLICE_FLAG_DYN_LEN = 1 << 1;
export const SLICE_FLAGS_MASK = SLICE_FLAG_DYN_OFFSET | SLICE_FLAG_DYN_LEN;

export const MERKLE_FLAG_POSITIONAL = 1 << 0;
export const MERKLE_FLAGS_MASK = MERKLE_FLAG_POSITIONAL;

export const CLOCK_SLOT = 0;
export const CLOCK_UNIX_TIMESTAMP = 1;
export const CLOCK_EPOCH = 2;
export const CLOCK_NAMES: readonly string[] = ['SLOT', 'UNIX_TIMESTAMP', 'EPOCH'];

export const IX_META_COUNT = 0;
export const IX_META_CURRENT_IDX = 1;
export const IX_META_PROGRAM = 2;
export const IX_META_ACCT_COUNT = 3;
export const IX_META_ACCT_KEY = 4;
export const IX_META_ACCT_FLAGS = 5;
export const IX_META_DATA_LEN = 6;
export const IX_META_NAMES: readonly string[] = ['COUNT', 'CURRENT_IDX', 'PROGRAM', 'ACCT_COUNT', 'ACCT_KEY', 'ACCT_FLAGS', 'DATA_LEN'];

export const GUARD_FLAG_REQUIRE_SORTED_UNIQUE = 1 << 0;
export const GUARD_FLAG_ALLOW_SIGNER_WRITABLE = 1 << 1;
export const GUARD_FLAGS_MASK = GUARD_FLAG_REQUIRE_SORTED_UNIQUE | GUARD_FLAG_ALLOW_SIGNER_WRITABLE;

// --- §3.3 CapabilityFlags ----------------------------------------------------------------------

export const CAP_ALL_PROGRAMS_PINNED = 1 << 0;
export const CAP_ALL_READS_PINNED = 1 << 1;
export const CAP_ALL_READS_DISCRIMINATED = 1 << 2;
export const CAP_NO_SELF_REENTRY = 1 << 3;
export const CAP_NO_CLOCK_BRANCH = 1 << 4;
export const CAP_NO_CLOCK = 1 << 5;
export const CAP_NO_UNSCANNED_GROUPS = 1 << 6;
export const CAP_NO_SIGNER_DELEGATION = 1 << 7;
export const CAP_NO_DYNAMIC_WRITABLE = 1 << 8;
export const CAP_STRICT_READONLY_COMPLETE = 1 << 9;
export const CAP_ZERO_CPI = 1 << 10;
export const CAP_IMMUTABLE = 1 << 11;
export const CAP_VAULT_ELIGIBLE = 1 << 12;
export const CAP_VAULT_ELIGIBLE_REQUIREMENTS =
  CAP_IMMUTABLE | CAP_ALL_PROGRAMS_PINNED | CAP_ALL_READS_PINNED | CAP_NO_SELF_REENTRY | CAP_NO_CLOCK_BRANCH | CAP_NO_UNSCANNED_GROUPS;
export const CAP_FORWARDS_UNSCANNED_GROUP = 1 << 16;
export const CAP_DELEGATES_SIGNER_TO_CPI = 1 << 17;
export const CAP_USES_INTROSPECTION = 1 << 18;
export const CAP_USES_CLOCK = 1 << 19;
export const CAP_USES_EMIT = 1 << 20;
export const CAP_USES_RETURN_DATA = 1 << 21;
export const CAP_HAS_BATCH = 1 << 22;
export const CAP_HAS_GROUPS = 1 << 23;
export const CAP_USES_VAULT_SIGNING = 1 << 24;
export const CAP_USES_GRANT_STATE = 1 << 25;
export const CAP_USES_DUTCH_BOUNTY = 1 << 26;
export const CAP_SAFETY_MASK = 0x1fff;
export const CAP_EFFECT_MASK = 0x07ff0000;
export const CAP_FLAGS_MASK = CAP_SAFETY_MASK | CAP_EFFECT_MASK;
export const CAP_VAULT_FEATURE_MASK = CAP_USES_VAULT_SIGNING | CAP_USES_GRANT_STATE | CAP_USES_DUTCH_BOUNTY;

export interface CapabilityBitInfo {
  bit: number;
  mask: number;
  name: string;
  short: string;
  kind: 'guarantee' | 'effect';
  description: string;
}

export const CAPABILITY_BITS: readonly CapabilityBitInfo[] = [
  { bit: 0, mask: CAP_ALL_PROGRAMS_PINNED, name: 'CAP_ALL_PROGRAMS_PINNED', short: 'Programs pinned', kind: 'guarantee', description: 'Every CPI callee and PDA program is address-pinned.' },
  { bit: 1, mask: CAP_ALL_READS_PINNED, name: 'CAP_ALL_READS_PINNED', short: 'Reads pinned', kind: 'guarantee', description: 'Every account read is address- or owner-pinned.' },
  { bit: 2, mask: CAP_ALL_READS_DISCRIMINATED, name: 'CAP_ALL_READS_DISCRIMINATED', short: 'Reads discriminated', kind: 'guarantee', description: 'Every account read is address-pinned or discriminator-checked.' },
  { bit: 3, mask: CAP_NO_SELF_REENTRY, name: 'CAP_NO_SELF_REENTRY', short: 'No self re-entry', kind: 'guarantee', description: 'No CPI can call back into Ballista itself.' },
  { bit: 4, mask: CAP_NO_CLOCK_BRANCH, name: 'CAP_NO_CLOCK_BRANCH', short: 'No clock branch', kind: 'guarantee', description: 'No branch, loop count, break or guarded invoke depends on the clock.' },
  { bit: 5, mask: CAP_NO_CLOCK, name: 'CAP_NO_CLOCK', short: 'No clock', kind: 'guarantee', description: 'Template never reads the clock sysvar.' },
  { bit: 6, mask: CAP_NO_UNSCANNED_GROUPS, name: 'CAP_NO_UNSCANNED_GROUPS', short: 'Groups scanned', kind: 'guarantee', description: 'Every account group forwarded with signer delegation is dominated by GUARD_SIGNER_GROUP.' },
  { bit: 7, mask: CAP_NO_SIGNER_DELEGATION, name: 'CAP_NO_SIGNER_DELEGATION', short: 'No signer delegation', kind: 'guarantee', description: 'No CPI receives a signer privilege.' },
  { bit: 8, mask: CAP_NO_DYNAMIC_WRITABLE, name: 'CAP_NO_DYNAMIC_WRITABLE', short: 'No dynamic writable', kind: 'guarantee', description: 'No dynamic-writable slot and no forwarded account group.' },
  { bit: 9, mask: CAP_STRICT_READONLY_COMPLETE, name: 'CAP_STRICT_READONLY_COMPLETE', short: 'Strict read-only', kind: 'guarantee', description: 'Every non-writable account is strict read-only.' },
  { bit: 10, mask: CAP_ZERO_CPI, name: 'CAP_ZERO_CPI', short: 'Zero CPI', kind: 'guarantee', description: 'Template performs no CPIs at all.' },
  { bit: 11, mask: CAP_IMMUTABLE, name: 'CAP_IMMUTABLE', short: 'Immutable', kind: 'guarantee', description: 'Template account can never be closed or replaced.' },
  { bit: 12, mask: CAP_VAULT_ELIGIBLE, name: 'CAP_VAULT_ELIGIBLE', short: 'Vault eligible', kind: 'guarantee', description: 'Passes the Strict Vault Gate (immutable, pinned programs & reads, no self-reentry, no clock branch, scanned groups).' },
  { bit: 16, mask: CAP_FORWARDS_UNSCANNED_GROUP, name: 'CAP_FORWARDS_UNSCANNED_GROUP', short: 'Unscanned group', kind: 'effect', description: 'Forwards an account group alongside a delegated signer without a dominating guard.' },
  { bit: 17, mask: CAP_DELEGATES_SIGNER_TO_CPI, name: 'CAP_DELEGATES_SIGNER_TO_CPI', short: 'Delegates signer', kind: 'effect', description: 'Passes a signer privilege into at least one CPI.' },
  { bit: 18, mask: CAP_USES_INTROSPECTION, name: 'CAP_USES_INTROSPECTION', short: 'Introspection', kind: 'effect', description: 'Reads sibling instructions from the Instructions sysvar.' },
  { bit: 19, mask: CAP_USES_CLOCK, name: 'CAP_USES_CLOCK', short: 'Uses clock', kind: 'effect', description: 'Reads the clock sysvar.' },
  { bit: 20, mask: CAP_USES_EMIT, name: 'CAP_USES_EMIT', short: 'Emits logs', kind: 'effect', description: 'Emits program data logs (EMIT or BEV2 event).' },
  { bit: 21, mask: CAP_USES_RETURN_DATA, name: 'CAP_USES_RETURN_DATA', short: 'Return data', kind: 'effect', description: 'Captures or sets return data.' },
  { bit: 22, mask: CAP_HAS_BATCH, name: 'CAP_HAS_BATCH', short: 'Batch rows', kind: 'effect', description: 'Iterates caller-supplied batch rows.' },
  { bit: 23, mask: CAP_HAS_GROUPS, name: 'CAP_HAS_GROUPS', short: 'Account groups', kind: 'effect', description: 'Declares caller-sized account groups.' },
  { bit: 24, mask: CAP_USES_VAULT_SIGNING, name: 'CAP_USES_VAULT_SIGNING', short: 'Vault signing', kind: 'effect', description: 'Declares a PolicyVault PDA signer or invokes a CPI signed by the vault PDA.' },
  { bit: 25, mask: CAP_USES_GRANT_STATE, name: 'CAP_USES_GRANT_STATE', short: 'Grant state', kind: 'effect', description: 'Reads bound params, Grant metadata, or inline mutable Grant state (RunAsGrant only).' },
  { bit: 26, mask: CAP_USES_DUTCH_BOUNTY, name: 'CAP_USES_DUTCH_BOUNTY', short: 'Dutch bounty', kind: 'effect', description: 'Computes a linear slot-ramped Dutch-auction solver bounty.' },
];

// --- §7 Post-condition trailer -----------------------------------------------------------------

export const PC_SOL_MIN_DELTA = 1;
export const PC_SOL_MAX_DEBIT = 2;
export const PC_TOKEN_MIN_DELTA = 3;
export const PC_TOKEN_MAX_DEBIT = 4;
export const PC_TOKEN_AUTHORITY_UNCHANGED = 5;
export const PC_ACCOUNT_OWNER_IS = 6;
export const PC_ACCOUNT_DATA_EQ = 7;
export const MAX_POST_CONDITION_DATA_EQ_LEN = 64;
export const PC_KIND_NAMES: Readonly<Record<number, string>> = {
  1: 'PC_SOL_MIN_DELTA',
  2: 'PC_SOL_MAX_DEBIT',
  3: 'PC_TOKEN_MIN_DELTA',
  4: 'PC_TOKEN_MAX_DEBIT',
  5: 'PC_TOKEN_AUTHORITY_UNCHANGED',
  6: 'PC_ACCOUNT_OWNER_IS',
  7: 'PC_ACCOUNT_DATA_EQ',
};

// --- §9 Error codes -------------------------------------------------------------------------------

export const RUNTIME_ERROR_BASE = 6000;
export const VERIFIER_ERROR_BASE = 6100;

export const RUNTIME_ERROR_NAMES = [
  'InvalidInstructionData', 'InvalidTemplateAccount', 'InvalidTemplateProgram', 'TemplateNotUploading',
  'TemplateNotFinalized', 'TemplateImmutable', 'InvalidCreator', 'InvalidChunkOffset', 'HashMismatch',
  'CapabilityMismatch', 'InvalidRunInputs', 'InvalidRuntimeAccount', 'InvalidAccountRange', 'InvalidRegister',
  'TypeMismatch', 'InvalidBoolData', 'ArithmeticOverflow', 'DivisionByZero', 'RequirementFailed',
  'CpiDataTooLarge', 'InvalidPdaDerivation', 'MissingReturnData', 'ReturnDataMismatch',
  'AccountConstraintFailed', 'CpiAccountLimitExceeded', 'LoopCountExceeded', 'InstructionOutOfRange',
  'BytesOutOfRange', 'WritableAccountBytesRead', 'StrictReadonlyViolation', 'SignerGroupViolation',
  'InvalidPostCondition', 'PostConditionFailed', 'AccountNotWritable',
  'InvalidGrantAccount', 'InvalidGrantOwner', 'InvalidGrantDelegate', 'GrantRevoked',
  'GrantExpired', 'GrantNotReady', 'GrantExhausted', 'GrantNotExpired',
  'InvalidRentRecipient', 'BoundParamsHashMismatch', 'TemplateNotVaultEligible', 'GrantRequired',
  'InvalidVaultAccount', 'SelfReentryForbidden', 'BoundParamsOutOfRange', 'GrantStateOutOfBounds',
  'InvalidDutchBounty', 'GrantTemplateMismatch',
  'InvalidFeeConfig', 'FeeConfigAlreadyInitialized', 'InvalidFeeAuthority', 'FeeConfigFrozen',
  'FeeExceedsCap', 'InvalidFeeTreasury',
] as const;

export const VERIFIER_ERROR_NAMES = [
  'Truncated', 'PayloadTooLarge', 'InvalidMagic', 'UnsupportedVersion', 'InvalidReservedBytes',
  'SectionLengthMismatch', 'CountOverflow', 'TooManyAccounts', 'TooManyInputs', 'TooManyRegisters',
  'TooManyInstructions', 'InvalidBatch', 'InvalidAccountConstraint', 'InvalidInput', 'InvalidInstruction',
  'InvalidCpi', 'InvalidCpiAccount', 'InvalidDataSegment', 'InvalidConst', 'InvalidPubkey', 'InvalidRegister',
  'RegisterNotInitialized', 'TypeMismatch', 'InvalidBlobRange', 'ExcessiveCpiExpansion',
  'ExcessiveComputeUnits', 'InvalidFlags', 'InvalidCarry', 'ReadOutOfBounds', 'TooManyCpiAccounts',
  'InvalidReturnData', 'InvalidMinIterations', 'TooManyAccountGroups', 'InvalidLoop', 'InvalidBranch',
  'InvalidOutput', 'InvalidIntrospection', 'InvalidAccountGroup',
  'VaultPolicyNotEligible',
] as const;

export type RuntimeErrorName = (typeof RUNTIME_ERROR_NAMES)[number];
export type VerifierErrorName = (typeof VERIFIER_ERROR_NAMES)[number];

export function verifierErrorCode(name: VerifierErrorName): number {
  return VERIFIER_ERROR_BASE + VERIFIER_ERROR_NAMES.indexOf(name);
}

export function runtimeErrorCode(name: RuntimeErrorName): number {
  return RUNTIME_ERROR_BASE + RUNTIME_ERROR_NAMES.indexOf(name);
}

/** `kind | (context << 16)` custom error encoding (§9). */
export function encodeError(kind: number, context: number): number {
  return (kind | ((context & 0xffff) << 16)) >>> 0;
}

// --- Well-known Solana addresses -------------------------------------------------------------

export const SYSTEM_PROGRAM_ADDRESS = '11111111111111111111111111111111';
export const BPF_LOADER_UPGRADEABLE_ADDRESS = 'BPFLoaderUpgradeab1e11111111111111111111111';
export const TOKEN_PROGRAM_ADDRESS = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA';
export const TOKEN_2022_PROGRAM_ADDRESS = 'TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb';
export const ATA_PROGRAM_ADDRESS = 'ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL';
export const ASSOCIATED_TOKEN_PROGRAM_ADDRESS = 'ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL';
export const INSTRUCTIONS_SYSVAR_ID = 'Sysvar1nstructions1111111111111111111111111';
export const CLOCK_SYSVAR_ID = 'SysvarC1ock11111111111111111111111111111111';
export const RENT_SYSVAR_ID = 'SysvarRent111111111111111111111111111111111';
export const ED25519_PROGRAM_ADDRESS = 'Ed25519SigVerify111111111111111111111111111';
export const SECP256K1_PROGRAM_ADDRESS = 'KeccakSecp256k11111111111111111111111111111';
export const COMPUTE_BUDGET_PROGRAM_ADDRESS = 'ComputeBudget111111111111111111111111111111';
export const MEMO_PROGRAM_ADDRESS = 'MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr';
export const JUPITER_V6_PROGRAM_ADDRESS = 'JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4';
export const PYTH_RECEIVER_PROGRAM_ADDRESS = 'rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ';
export const KAMINO_LENDING_PROGRAM_ADDRESS = 'KLend2g3cP87fffoy8q1mQqGKjrxjC8boSyAYavgmjD';
export const ORCA_WHIRLPOOL_PROGRAM_ADDRESS = 'whirLbMiicVdio4qvUfM5KAg6Ct8VwpYzGff3uctyCc';
export const PUMP_FUN_PROGRAM_ADDRESS = '6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P';
export const SQUADS_V4_PROGRAM_ADDRESS = 'SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf';

/** SPL Token account (165B) and Mint (82B) data lengths. */
export const TOKEN_ACCOUNT_LEN = 165;
export const TOKEN_MINT_LEN = 82;
